#!/usr/bin/env python3
"""fetch_release.py TAG ASSET_REGEX OUT_DIR [--repo OWNER/NAME] [--sha256 HEX]

Downloads to OUT_DIR the asset of the GitHub release TAG whose name matches
ASSET_REGEX, checks it against the sha256 digest the release gives for it and
prints its path. --sha256 is a digest the file must also have. A file that is
already in OUT_DIR with the right digest is not downloaded again; one with
another digest is removed. A download gets its name only once its digest is
checked, so when the script fails no file of that name is left.

The releases of a public repository need no token. When GITHUB_TOKEN is set it
is sent to the API only, to read: the shared address of a CI runner runs out
of requests without one.
Exit status: 0 the file is there and checked, 2 otherwise.
"""
import argparse
import hashlib
import json
import os
import re
import sys
import urllib.error
import urllib.request

DEFAULT_REPO = "delmarguillen/euro-office-lite"
API = "https://api.github.com"
CHUNK = 1024 * 1024
TIMEOUT_SECONDS = 120


def fail(message):
    print("[fetch-release] " + message, file=sys.stderr)
    sys.exit(2)


def api_headers():
    headers = {"Accept": "application/vnd.github+json", "User-Agent": "eol-harness"}
    token = os.environ.get("GITHUB_TOKEN", "")
    if token:
        headers["Authorization"] = "Bearer " + token
    return headers


def read_release(repo, tag):
    url = "{}/repos/{}/releases/tags/{}".format(API, repo, tag)
    request = urllib.request.Request(url, headers=api_headers())
    try:
        with urllib.request.urlopen(request, timeout=TIMEOUT_SECONDS) as response:
            return json.load(response)
    except urllib.error.HTTPError as error:
        fail("release {} of {}: HTTP {}".format(tag, repo, error.code))
    except (urllib.error.URLError, OSError, ValueError) as error:
        fail("release {} of {}: {}".format(tag, repo, error))


def pick_asset(release, pattern):
    """The one asset whose name matches; the others are named when it is not one."""
    names = [asset.get("name", "") for asset in release.get("assets", [])]
    matching = [asset for asset in release.get("assets", []) if re.search(pattern, asset.get("name", ""))]
    if len(matching) == 1:
        return matching[0]
    fail("{} assets match {!r}; the release has: {}".format(len(matching), pattern, ", ".join(names)))


def release_sha256(asset):
    """The sha256 the release gives for the asset, or nothing."""
    digest = asset.get("digest") or ""
    if not digest.startswith("sha256:"):
        return ""
    return digest[len("sha256:"):].lower()


def sha256_of(path):
    digest = hashlib.sha256()
    with open(path, "rb") as source:
        for chunk in iter(lambda: source.read(CHUNK), b""):
            digest.update(chunk)
    return digest.hexdigest()


def remove_if_there(path):
    if os.path.lexists(path):
        os.remove(path)


def is_wanted(have, wanted):
    return all(digest == have for digest in wanted)


def download(url, target, wanted):
    """Downloads to TARGET.part and renames it TARGET only when it has the digests."""
    partial = target + ".part"
    request = urllib.request.Request(url, headers={"User-Agent": "eol-harness"})
    try:
        with urllib.request.urlopen(request, timeout=TIMEOUT_SECONDS) as response, open(partial, "wb") as out:
            for chunk in iter(lambda: response.read(CHUNK), b""):
                out.write(chunk)
    except (urllib.error.URLError, OSError) as error:
        remove_if_there(partial)
        fail("download of {}: {}".format(url, error))
    have = sha256_of(partial)
    if not is_wanted(have, wanted):
        remove_if_there(partial)
        fail("{} has sha256 {}, expected {}".format(url, have, " and ".join(wanted)))
    os.replace(partial, target)


def expected_digests(asset, pinned):
    """The digests the file must have: the one of the release and the pinned one."""
    wanted = [digest for digest in (release_sha256(asset), pinned.lower()) if digest]
    if not wanted:
        fail("the release gives no sha256 for {}: pin one with --sha256".format(asset.get("name")))
    return wanted


def has_digests(path, wanted):
    if not os.path.isfile(path):
        return False
    return is_wanted(sha256_of(path), wanted)


def main(argv):
    parser = argparse.ArgumentParser(usage=__doc__)
    parser.add_argument("tag")
    parser.add_argument("asset_regex")
    parser.add_argument("out_dir")
    parser.add_argument("--repo", default=DEFAULT_REPO)
    parser.add_argument("--sha256", default="")
    args = parser.parse_args(argv[1:])

    asset = pick_asset(read_release(args.repo, args.tag), args.asset_regex)
    wanted = expected_digests(asset, args.sha256)
    os.makedirs(args.out_dir, exist_ok=True)
    target = os.path.join(args.out_dir, asset["name"])
    if not has_digests(target, wanted):
        # A file there with another digest goes first: a failed download
        # must leave nothing a caller could pick up.
        remove_if_there(target)
        download(asset["browser_download_url"], target, wanted)
    print("[fetch-release] {} {} sha256 {}".format(args.tag, asset["name"], wanted[0]), file=sys.stderr)
    print(os.path.abspath(target))


if __name__ == "__main__":
    main(sys.argv)
