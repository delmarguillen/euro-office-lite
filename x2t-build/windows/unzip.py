#!/usr/bin/env python3
"""The part of Info-ZIP unzip the Windows build uses, for runners without it.

Since the runner images of December 2026 Git Bash has no unzip. platform.sh puts
windows/bin first in PATH there, whose unzip runs this script. It reads:
  unzip [-q] [-o] ZIP [MEMBER...] [-d DIR]   extract all, or only the members named
  unzip -Z1 ZIP                              list the entries, one name per line
  unzip -v                                   one line about itself
Files keep the date the zip gives them, as unzip does.
"""
import os
import struct
import sys
import time
import zipfile


def usage(message):
    sys.stderr.write("unzip.py: %s\n" % message)
    sys.exit(10)


def parse(args):
    options = {"quiet": False, "dest": ".", "zip": None, "members": []}
    index = 0
    while index < len(args):
        arg = args[index]
        index += 1
        if arg == "-q":
            options["quiet"] = True
        elif arg == "-o":
            continue
        elif arg == "-d":
            if index >= len(args):
                usage("-d needs a folder")
            options["dest"] = args[index]
            index += 1
        elif arg.startswith("-"):
            usage("option %s is not supported" % arg)
        elif options["zip"] is None:
            options["zip"] = arg
        else:
            options["members"].append(arg)
    if options["zip"] is None:
        usage("no zip given")
    return options


def utc_stamp(extra):
    """The modification time of the extended timestamp field (0x5455), UTC, if any."""
    offset = 0
    while offset + 4 <= len(extra):
        tag, size = struct.unpack_from("<HH", extra, offset)
        body = extra[offset + 4:offset + 4 + size]
        offset += 4 + size
        if tag != 0x5455 or len(body) < 5 or not body[0] & 1:
            continue
        return struct.unpack_from("<I", body, 1)[0]
    return None


def set_date(path, info):
    # As unzip: the UTC time of the extended field when the zip has one, else
    # the DOS date of the entry read as local time.
    stamp = utc_stamp(info.extra)
    if stamp is None:
        stamp = time.mktime(info.date_time + (0, 0, -1))
    os.utime(path, (stamp, stamp))


def extract(options):
    with zipfile.ZipFile(options["zip"]) as archive:
        names = archive.namelist()
        wanted = options["members"] or names
        missing = [name for name in wanted if name not in names]
        if missing:
            usage("not in %s: %s" % (options["zip"], ", ".join(missing)))
        os.makedirs(options["dest"], exist_ok=True)
        for name in wanted:
            info = archive.getinfo(name)
            path = archive.extract(info, options["dest"])
            if not info.is_dir():
                set_date(path, info)
            if not options["quiet"]:
                print("  inflating: %s" % path)


def list_names(zip_path):
    # Bytes, not print: on Windows print would end each name with CR LF.
    with zipfile.ZipFile(zip_path) as archive:
        for name in archive.namelist():
            sys.stdout.buffer.write((name + "\n").encode("utf-8"))


def main(args):
    if args == ["-v"]:
        print("unzip.py (Python %s zipfile), the subset of unzip the build uses" % sys.version.split()[0])
        return
    if args[:1] == ["-Z1"]:
        if len(args) != 2:
            usage("-Z1 takes one zip")
        list_names(args[1])
        return
    extract(parse(args))


if __name__ == "__main__":
    main(sys.argv[1:])
