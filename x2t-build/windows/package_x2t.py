#!/usr/bin/env python3
"""Makes the Windows zip of the short route: the official zip with only x2t.exe replaced.

Git Bash has no zip, so the zip is written here. Every other entry is copied
as it is in the official zip, compressed bytes included, and stays at its
place. x2t.exe keeps the date of the official one and gets no extra fields.
So the same x2t.exe gives the same zip wherever the zlib of Python is the same;
the output says which zlib it was.
Writes OUT_ZIP and OUT_ZIP.sha256.

Usage: package_x2t.py OFFICIAL_ZIP X2T_EXE OUT_ZIP
"""

import hashlib
import os
import struct
import sys
import zlib

ENTRY = "x2t.exe"
LOCAL_SIGNATURE = b"PK\x03\x04"
CENTRAL_SIGNATURE = b"PK\x01\x02"
END_SIGNATURE = b"PK\x05\x06"
LOCAL_HEADER = "<4sHHHHHIIIHH"
CENTRAL_HEADER = "<4sHHHHHHIIIHHHHHII"
END_RECORD = "<4sHHHHIIH"
DEFLATE = 8
# Bit 3: the sizes follow the data instead of being in the local header.
FLAG_DESCRIPTOR = 0x08


def read_central_directory(data):
    """Returns the entries of a zip, in the order of its central directory."""
    end = data.rfind(END_SIGNATURE)
    if end < 0:
        sys.exit("ERROR: no end record; not a zip")
    _, disk, _, _, count, _, offset, _ = struct.unpack_from(END_RECORD, data, end)
    if disk != 0 or count == 0xFFFF or offset == 0xFFFFFFFF:
        sys.exit("ERROR: a zip in several parts or in zip64 format is not handled")
    entries = []
    for _ in range(count):
        fields = struct.unpack_from(CENTRAL_HEADER, data, offset)
        if fields[0] != CENTRAL_SIGNATURE:
            sys.exit("ERROR: the central directory is damaged at byte %d" % offset)
        size = struct.calcsize(CENTRAL_HEADER) + fields[10] + fields[11] + fields[12]
        name = data[offset + struct.calcsize(CENTRAL_HEADER):][:fields[10]].decode("utf-8")
        entries.append({"name": name, "fields": list(fields), "record": data[offset:offset + size]})
        offset += size
    return entries


def local_record(data, entry):
    """The bytes of an entry as they are in the zip: local header, name and data."""
    fields = entry["fields"]
    if fields[3] & FLAG_DESCRIPTOR:
        sys.exit("ERROR: " + entry["name"] + " has its sizes after the data; that is not handled")
    start = fields[16]
    header = struct.unpack_from(LOCAL_HEADER, data, start)
    if header[0] != LOCAL_SIGNATURE:
        sys.exit("ERROR: no local header for " + entry["name"])
    return data[start:start + struct.calcsize(LOCAL_HEADER) + header[9] + header[10] + fields[8]]


def deflate(content):
    """Raw deflate at the highest level, as zip stores it."""
    packer = zlib.compressobj(9, zlib.DEFLATED, -15)
    return packer.compress(content) + packer.flush()


def new_records(entry, content):
    """The local record and the central fields of our x2t.exe.

    It takes from the official entry its name, its date and its attributes.
    """
    fields = list(entry["fields"])
    packed = deflate(content)
    name = entry["name"].encode("utf-8")
    crc = zlib.crc32(content) & 0xFFFFFFFF
    made_by, needed, date_time = fields[1], 20, (fields[5], fields[6])
    local = struct.pack(LOCAL_HEADER, LOCAL_SIGNATURE, needed, 0, DEFLATE, date_time[0], date_time[1],
                        crc, len(packed), len(content), len(name), 0) + name + packed
    fields[1:10] = [made_by, needed, 0, DEFLATE, date_time[0], date_time[1], crc, len(packed), len(content)]
    # No extra field and no comment.
    fields[11], fields[12] = 0, 0
    return local, fields, name


def build(official, content):
    """Returns the bytes of the new zip."""
    entries = read_central_directory(official)
    if [entry["name"] for entry in entries].count(ENTRY) != 1:
        sys.exit("ERROR: the official zip has to have exactly one " + ENTRY)
    body, directory = b"", b""
    for entry in entries:
        offset = len(body)
        if entry["name"] == ENTRY:
            local, fields, name = new_records(entry, content)
            fields[16] = offset
            central = struct.pack(CENTRAL_HEADER, *fields) + name
        else:
            local = local_record(official, entry)
            central = bytearray(entry["record"])
            struct.pack_into("<I", central, 42, offset)
        body += local
        directory += bytes(central)
    end = struct.pack(END_RECORD, END_SIGNATURE, 0, 0, len(entries), len(entries), len(directory), len(body), 0)
    return body + directory + end


def main():
    if len(sys.argv) != 4:
        sys.exit(__doc__)
    official_zip, x2t, out_zip = sys.argv[1:4]
    with open(official_zip, "rb") as handle:
        official = handle.read()
    with open(x2t, "rb") as handle:
        content = handle.read()
    result = build(official, content)
    os.makedirs(os.path.dirname(os.path.abspath(out_zip)), exist_ok=True)
    with open(out_zip, "wb") as handle:
        handle.write(result)
    digest = hashlib.sha256(result).hexdigest()
    # The format of sha256sum, which "sha256sum -c" reads.
    with open(out_zip + ".sha256", "w", newline="\n") as handle:
        handle.write(digest + "  " + os.path.basename(out_zip) + "\n")
    print("x2t.exe: %d bytes, sha256 %s" % (len(content), hashlib.sha256(content).hexdigest()))
    print("zip: %d bytes, sha256 %s (zlib %s)" % (len(result), digest, zlib.ZLIB_RUNTIME_VERSION))


if __name__ == "__main__":
    main()
