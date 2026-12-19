#!/usr/bin/env python3
"""Resolve both release tags once, then fetch the same pinned packages in each job."""
import argparse
import json
import os
import re
import sys
import tempfile
from pathlib import Path

import fetch_release

REPO = fetch_release.DEFAULT_REPO
SUFFIXES = {
    "linux": {"x86_64": "amd64.deb", "aarch64": "arm64.deb"},
    "windows": {"x86_64": "x64-setup.exe", "aarch64": "arm64-setup.exe"},
    "macos": {"x86_64": "x86_64.dmg", "aarch64": "aarch64.dmg"},
}


def version(tag):
    part = r"(0|[1-9][0-9]*)"
    match = re.fullmatch(r"v" + r"\.".join([part] * 3) + "-alpha", tag)
    if not match:
        raise ValueError("expected a vX.Y.Z-alpha tag")
    return tuple(map(int, match.groups()))


def release_tags(env):
    previous = env.get("HARNESS_PREVIOUS", "")
    target = env.get("HARNESS_RELEASE", "")
    if not previous or not target:
        raise ValueError("official packages require previous_release and release")
    if version(previous) >= version(target):
        raise ValueError("previous_release must precede release")
    return {"previous": previous, "target": target}


def verification_tags(env):
    """Pin the requested pair independently of the downloaded artifacts."""
    official = (env.get("HARNESS_MODE") == "release" or env.get("HARNESS_JOURNEYS") == "1"
                or env.get("HARNESS_JOBS") in ("pilot", "verify") or bool(env.get("HARNESS_MANIFEST")))
    if official or "HARNESS_PREVIOUS" in env or "HARNESS_RELEASE" in env:
        return release_tags(env)
    # CI alone can run standalone tests or replay the original offline archive.
    return {"previous": "v0.18.15-alpha", "target": "v0.18.16-alpha"}


def filename(system, arch, tag):
    return f"Euro-Office-Lite_{tag[1:]}_{SUFFIXES[system][arch]}"


def download_url(tag, name):
    return f"https://github.com/{REPO}/releases/download/{tag}/{name}"


def resolve(system, tags):
    manifest = {arch: {} for arch in SUFFIXES[system]}
    for role, tag in tags.items():
        release = fetch_release.read_release(REPO, tag)
        if release.get("tag_name") != tag or release.get("draft") is not False or not release.get("published_at"):
            raise ValueError(f"expected a published release for {tag}")
        for arch in manifest:
            name = filename(system, arch, tag)
            matches = [a for a in release["assets"] if a.get("name") == name]
            if len(matches) != 1:
                raise ValueError(f"expected exactly one {name}, found {len(matches)}")
            asset = matches[0]
            if asset.get("browser_download_url") != download_url(tag, name):
                raise ValueError(f"unexpected download URL for {name}")
            manifest[arch][role] = {
                "repo": REPO, "tag": tag, "name": name,
                "release_id": release["id"], "asset_id": asset["id"],
                "sha256": fetch_release.release_sha256(asset), "size": asset["size"],
            }
    validate(system, tags, manifest)
    return manifest


def validate(system, tags, manifest):
    if not isinstance(manifest, dict) or manifest.keys() != SUFFIXES[system].keys():
        raise ValueError("expected both architectures")
    releases = {}
    assets = set()
    for arch, packages in manifest.items():
        if not isinstance(packages, dict) or packages.keys() != tags.keys():
            raise ValueError(f"expected previous and target packages for {arch}")
        for role, tag in tags.items():
            entry = packages[role]
            name = filename(system, arch, tag)
            if entry["repo"] != REPO or entry["tag"] != tag or entry["name"] != name:
                raise ValueError(f"expected {REPO} {tag} {name}")
            for key in ("release_id", "asset_id", "size"):
                if type(entry[key]) is not int or entry[key] <= 0:
                    raise ValueError(f"invalid {key} for {name}")
            if not re.fullmatch("[0-9a-f]{64}", entry["sha256"]):
                raise ValueError(f"invalid sha256 for {name}")
            if entry["asset_id"] in assets:
                raise ValueError(f"duplicate asset ID for {name}")
            assets.add(entry["asset_id"])
            if releases.setdefault(entry["release_id"], tag) != tag:
                raise ValueError("same release ID for different tags")
    if len(releases) != len(tags):
        raise ValueError("inconsistent release IDs across architectures")


def plan(system, env):
    event = env["HARNESS_EVENT"]
    run = env.get("HARNESS_RUN_ID", "")
    target = env.get("HARNESS_RELEASE", "")
    jobs = env.get("HARNESS_JOBS") or "all"
    if event == "workflow_run":
        if run or target:
            raise ValueError("workflow_run only accepts its triggering build")
        run = env.get("HARNESS_BUILD_ID", "")
    elif event != "workflow_dispatch":
        raise ValueError("unexpected workflow event")
    elif bool(run) == bool(target):
        raise ValueError("specify exactly one of run_id and release")

    if jobs == "msix":
        if target or system != "windows":
            raise ValueError("msix requires a Windows Dev Build")
    elif jobs not in ("all", "harness", "upgrade"):
        raise ValueError("unknown jobs selection")

    if target:
        if env.get("HARNESS_CASES") not in (None, "", "all"):
            raise ValueError("official packages require the complete case inventory")
        tags = release_tags(env)
        manifest = resolve(system, tags)
        return {"mode": "release", "previous": tags["previous"], "run_id": "", "manifest": manifest}

    if not re.fullmatch("[1-9][0-9]*", run):
        raise ValueError("expected a positive build run ID")
    previous = env.get("HARNESS_PREVIOUS") or "v0.18.6-alpha"
    version(previous)
    return {"mode": "build", "previous": previous, "run_id": run, "manifest": {}}


def fetch(system, arch, role, out_dir, env):
    tags = release_tags(env)
    manifest = json.loads(env["HARNESS_MANIFEST"])
    validate(system, tags, manifest)
    entry = manifest[arch][role]
    target = Path(out_dir).absolute() / entry["name"]
    target.parent.mkdir(parents=True, exist_ok=True)
    fetch_release.remove_if_there(target)
    url = download_url(entry["tag"], entry["name"])
    # Publish the path only after both checks, even when retrying a failed job.
    with tempfile.TemporaryDirectory(dir=target.parent) as temporary:
        staged = Path(temporary) / target.name
        fetch_release.download(url, str(staged), [entry["sha256"]])
        if staged.stat().st_size != entry["size"]:
            raise ValueError(f"size mismatch for {target.name}")
        staged.replace(target)
    return target


def main(argv):
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(required=True, dest="command")
    commands.add_parser("plan").add_argument("system", choices=SUFFIXES)
    download = commands.add_parser("fetch")
    download.add_argument("system", choices=SUFFIXES)
    download.add_argument("arch", choices=("x86_64", "aarch64"))
    download.add_argument("role", choices=("target", "previous"))
    download.add_argument("out_dir")
    args = parser.parse_args(argv)
    try:
        if args.command == "fetch":
            print(fetch(args.system, args.arch, args.role, args.out_dir, os.environ))
            return
        outputs = plan(args.system, os.environ)
        outputs["manifest"] = json.dumps(outputs["manifest"], separators=(",", ":"))
        with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as stream:
            for key, value in outputs.items():
                print(f"{key}={value}", file=stream)
    except (ValueError, KeyError, TypeError, AttributeError, OSError) as error:
        parser.error(str(error))


if __name__ == "__main__":
    main(sys.argv[1:])
