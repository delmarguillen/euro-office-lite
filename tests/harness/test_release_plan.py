"""Offline checks for the Harness plan and fetch commands."""
import contextlib
import hashlib
import io
import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest.mock import call, patch

import release_plan as selector

REPO = "delmarguillen/euro-office-lite"
PREVIOUS = "v0.18.15-alpha"
TARGET = "v0.18.16-alpha"
OFFICIAL = {
    "HARNESS_EVENT": "workflow_dispatch",
    "HARNESS_PREVIOUS": PREVIOUS,
    "HARNESS_RELEASE": TARGET,
    "HARNESS_JOBS": "all",
}
SUFFIXES = {
    "linux": ("amd64.deb", "arm64.deb"),
    "windows": ("x64-setup.exe", "arm64-setup.exe"),
    "macos": ("x86_64.dmg", "aarch64.dmg"),
}


def release(repo, tag):
    number = {PREVIOUS: 15, TARGET: 16}[tag]
    assets = []
    for suffixes in SUFFIXES.values():
        for suffix in suffixes:
            name = f"Euro-Office-Lite_0.18.{number}-alpha_{suffix}"
            assets.append({
                "name": name, "id": 10 * number + len(assets),
                "size": len(name), "digest": "sha256:" + hashlib.sha256(name.encode()).hexdigest(),
                "browser_download_url": f"https://github.com/{repo}/releases/download/{tag}/{name}",
            })
    return {"tag_name": tag, "id": number, "draft": False, "published_at": "2026-12-18T00:00:00Z",
            "assets": assets}


class ReleasePlanTest(unittest.TestCase):
    def test_verification_requires_two_ordered_official_inputs(self):
        for env in ({"HARNESS_MODE": "release"}, {"HARNESS_JOBS": "verify"}, {"HARNESS_MANIFEST": "{}"},
                    {"HARNESS_JOURNEYS": "1"}, {"HARNESS_PREVIOUS": PREVIOUS},
                    {"HARNESS_RELEASE": TARGET}, dict(OFFICIAL, HARNESS_RELEASE=PREVIOUS),
                    dict(OFFICIAL, HARNESS_PREVIOUS="v0.19.0-alpha"),
                    dict(OFFICIAL, HARNESS_RELEASE="v0.19.0-rc1")):
            with self.subTest(env=env), self.assertRaises(ValueError):
                selector.verification_tags(env)

    def test_standalone_replay_under_ci(self):
        import subprocess
        import sys
        env = {k: v for k, v in os.environ.items() if not k.startswith("HARNESS_")}
        env.update(CI="true", GITHUB_ACTIONS="true")
        probe = ("import release_matrix as m; "
                 "assert m.TAGS == dict(previous='v0.18.15-alpha', target='v0.18.16-alpha'); "
                 "assert m.font_generation.VERSIONS == ('0.18.15-alpha', '0.18.16-alpha')")
        subprocess.run([sys.executable, '-B', '-c', probe], env=env, cwd=Path(__file__).parent,
                       check=True, timeout=10)

    def test_future_verification_and_f1_share_the_selected_tags(self):
        import subprocess
        import sys
        probe = ("import journey, font_generation; "
                 "assert journey.TAGS == dict(previous='v0.18.16-alpha', target='v0.19.0-alpha'); "
                 "assert font_generation.VERSIONS == ('0.18.16-alpha', '0.19.0-alpha')")
        env = dict(os.environ, HARNESS_PREVIOUS=TARGET, HARNESS_RELEASE='v0.19.0-alpha')
        subprocess.run([sys.executable, '-B', '-c', probe], env=env, cwd=Path(__file__).parent,
                       check=True, timeout=10)

    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        api = patch.object(selector.fetch_release, "read_release", side_effect=release)
        self.read = api.start()
        self.addCleanup(api.stop)
        network = patch("urllib.request.urlopen", side_effect=AssertionError("unexpected download"))
        self.urlopen = network.start()
        self.addCleanup(network.stop)

    def test_builds(self):
        dispatch = {"HARNESS_EVENT": "workflow_dispatch", "HARNESS_RUN_ID": "123"}
        automatic = {"HARNESS_EVENT": "workflow_run", "HARNESS_BUILD_ID": "123", "HARNESS_JOBS": ""}
        for env in (dispatch, automatic, dict(dispatch, HARNESS_JOBS="msix")):
            self.assertEqual(selector.plan("windows", env), {
                "mode": "build", "run_id": "123", "previous": "v0.18.6-alpha", "manifest": {},
            })
        custom = dict(dispatch, HARNESS_PREVIOUS=PREVIOUS, HARNESS_JOBS="upgrade")
        self.assertEqual(selector.plan("macos", custom)["previous"], PREVIOUS)
        self.read.assert_not_called()

    def test_invalid_input_stops_before_lookup(self):
        dispatch = {"HARNESS_EVENT": "workflow_dispatch"}
        for env, reason in [
            (dispatch, "exactly one"),
            (dict(OFFICIAL, HARNESS_RUN_ID="123"), "exactly one"),
            (dict(OFFICIAL, HARNESS_PREVIOUS=""), "require previous_release"),
            (dict(OFFICIAL, HARNESS_PREVIOUS=TARGET), "must precede"),
            (dict(OFFICIAL, HARNESS_RELEASE="v0.18.9-alpha"), "must precede"),
            (dict(OFFICIAL, HARNESS_RELEASE="v0.18.16-rc"), "tag"),
            (dict(OFFICIAL, HARNESS_PREVIOUS=PREVIOUS + "\n"), "tag"),
            (dict(OFFICIAL, HARNESS_JOBS="msix"), "msix"),
            (dict(OFFICIAL, HARNESS_CASES="docx-edit-save"), "complete case inventory"),
            (dict(OFFICIAL, HARNESS_EVENT="workflow_run", HARNESS_BUILD_ID="42"), "triggering"),
            ({"HARNESS_EVENT": "workflow_run"}, "positive"),
            (dict(dispatch, HARNESS_RUN_ID="1", HARNESS_PREVIOUS="main"), "tag"),
        ]:
            with self.subTest(env=env), self.assertRaisesRegex(ValueError, reason):
                selector.plan("windows", env)
        for run in ("0", "-1", "1.2", "12\nmode=release"):
            with self.subTest(run=run), self.assertRaisesRegex(ValueError, "positive"):
                selector.plan("linux", dict(dispatch, HARNESS_RUN_ID=run))
        self.read.assert_not_called()

    def test_release_metadata(self):
        for changes, reason in [
            ({"tag_name": PREVIOUS}, "published"), ({"draft": True}, "published"),
            ({"published_at": None}, "published"), ({"id": 15}, "same release ID"),
        ]:
            with self.subTest(changes=changes), self.assertRaisesRegex(ValueError, reason):
                self.read.side_effect = [release(REPO, PREVIOUS), dict(release(REPO, TARGET), **changes)]
                selector.plan("linux", OFFICIAL)

    def test_wrong_missing_and_duplicate_assets(self):
        for changes, reason in [
            ({"name": "Other_0.18.16-alpha_amd64.deb"}, "exactly one"),
            ({"browser_download_url": "https://github.com/other"}, "URL"),
            ({"digest": None}, "sha256"), ({"digest": "sha256:0123"}, "sha256"),
            ({"size": False}, "size"), ({"id": 0}, "asset_id"), ({"id": 161}, "duplicate"),
            ({}, "found 2"),
        ]:
            data = release(REPO, TARGET)
            asset = data["assets"][0]
            if changes:
                asset.update(changes)
            else:
                data["assets"].append(asset)
            self.read.side_effect = [release(REPO, PREVIOUS), data]
            with self.subTest(changes=changes), self.assertRaisesRegex(ValueError, reason):
                selector.plan("linux", OFFICIAL)

    def test_commands_for_each_package(self):
        for system, suffixes in SUFFIXES.items():
            output = self.root / system
            self.read.reset_mock()
            with patch.dict(os.environ, dict(OFFICIAL, GITHUB_OUTPUT=str(output)), clear=True):
                selector.main(["plan", system])
            lines = output.read_text(encoding="utf-8").splitlines()
            self.assertEqual(len(lines), 4)
            values = dict(line.split("=", 1) for line in lines)
            manifest = values.pop("manifest")
            self.assertEqual(values, {"mode": "release", "previous": PREVIOUS, "run_id": ""})
            env = dict(OFFICIAL, HARNESS_MANIFEST=manifest, GITHUB_TOKEN="unused")
            for arch, suffix in zip(("x86_64", "aarch64"), suffixes):
                for role, tag in (("previous", PREVIOUS), ("target", TARGET)):
                    name = f"Euro-Office-Lite_{tag[1:]}_{suffix}"
                    entry = json.loads(manifest)[arch][role]
                    self.assertEqual(entry["name"], name)
                    self.assertEqual(entry["tag"], tag)
                    self.assertEqual(entry["repo"], REPO)
                    self.urlopen.side_effect = [io.BytesIO(name.encode())]
                    stdout = io.StringIO()
                    with patch.dict(os.environ, env), contextlib.redirect_stdout(stdout):
                        selector.main(["fetch", system, arch, role, str(self.root)])
                    request = self.urlopen.call_args[0][0]
                    self.assertFalse(request.has_header("Authorization"))
                    self.assertEqual(request.full_url, f"https://github.com/{REPO}/releases/download/{tag}/{name}")
                    self.assertEqual(stdout.getvalue(), str(self.root / name) + "\n")
                    self.assertEqual((self.root / name).read_bytes(), name.encode())
            self.assertEqual(self.read.call_args_list, [call(REPO, PREVIOUS), call(REPO, TARGET)])

    def test_mismatched_manifest_stops_before_download(self):
        for key, value in [
            ("repo", "another/repo"), ("tag", PREVIOUS),
            ("name", "Euro-Office-Lite_0.18.16-alpha_arm64.deb"),
            ("release_id", 42), ("asset_id", 161), ("sha256", "bad"), ("size", -1),
        ]:
            manifest = selector.plan("linux", OFFICIAL)["manifest"]
            manifest["x86_64"]["target"][key] = value
            env = dict(OFFICIAL, HARNESS_MANIFEST=json.dumps(manifest))
            with self.subTest(key=key), self.assertRaises(ValueError):
                selector.fetch("linux", "x86_64", "target", self.root, env)
        self.urlopen.assert_not_called()

    def test_bad_download_leaves_no_path_or_package(self):
        manifest = selector.plan("linux", OFFICIAL)["manifest"]
        entry = manifest["x86_64"]["target"]
        package = self.root / entry["name"]
        for result, reason in [
            (OSError("offline"), "offline"),
            (io.BytesIO(manifest["x86_64"]["previous"]["name"].encode()), "sha256"),
            (io.BytesIO(package.name.encode()), "size mismatch"),
        ]:
            if reason == "size mismatch":
                entry["size"] += 1
            package.write_bytes(b"old")
            self.urlopen.side_effect = [result]
            env = dict(OFFICIAL, HARNESS_MANIFEST=json.dumps(manifest))
            stdout, stderr = io.StringIO(), io.StringIO()
            with patch.dict(os.environ, env), contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
                with self.subTest(reason=reason), self.assertRaises(SystemExit) as failure:
                    selector.main(["fetch", "linux", "x86_64", "target", str(self.root)])
                self.assertEqual(failure.exception.code, 2)
                self.assertIn(reason, stderr.getvalue())
                self.assertEqual(stdout.getvalue(), "")
                self.assertEqual(list(self.root.iterdir()), [])


if __name__ == "__main__":
    unittest.main()
