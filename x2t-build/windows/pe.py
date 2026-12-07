"""Reads what the x2t build needs of a 64-bit Windows program or DLL (PE32+), x64 or arm64.

Nothing here runs the file or needs Windows: the same checks are made on the
runner and on any other host. import_libs.py and compare_official.py use it.
"""

import struct

MACHINES = {0x8664: "x64", 0xAA64: "arm64", 0x14C: "x86"}
SECTION_CODE = 0x20
SECTION_EXECUTE = 0x20000000
DIR_EXPORT, DIR_IMPORT, DIR_RESOURCE, DIR_CERTIFICATE, DIR_DEBUG, DIR_LOAD_CONFIG = 0, 1, 2, 4, 6, 10
# Where the load configuration of a PE32+ file points to its hybrid (CHPE) metadata.
LOAD_CONFIG_CHPE = 200
# The fixed part of the version resource starts with this signature.
VERSION_SIGNATURE = struct.pack("<I", 0xFEEF04BD)
DEBUG_TYPES = {2: "CODEVIEW", 12: "VC_FEATURE", 13: "POGO", 14: "ILTCG", 16: "REPRO", 20: "EX_DLLCHARACTERISTICS"}
# Product ids of the Rich header that name a tool; the others count library objects.
RICH_TOOLS = {0x0FF: "link (cvtres)", 0x100: "link (export)", 0x101: "link (import)", 0x102: "link",
              0x103: "masm", 0x104: "C compiler", 0x105: "C++ compiler",
              0x109: "C compiler (LTCG)", 0x10A: "C++ compiler (LTCG)"}


class PE:
    """One PE32+ file: its headers, sections, exports and imports."""

    def __init__(self, path, data=None):
        """Reads the file at path, or takes its bytes as data when they are already read."""
        self.path = path
        if data is None:
            with open(path, "rb") as handle:
                data = handle.read()
        self.data = data
        if data[:2] != b"MZ":
            raise ValueError(path + " is not a PE file")
        self.pe_offset = struct.unpack_from("<I", data, 0x3C)[0]
        if data[self.pe_offset:self.pe_offset + 4] != b"PE\0\0":
            raise ValueError(path + " has no PE signature")
        coff = self.pe_offset + 4
        machine, section_count, self.timestamp, _, _, optional_size, self.characteristics = \
            struct.unpack_from("<HHIIIHH", data, coff)
        self.machine = MACHINES.get(machine, hex(machine))
        optional = coff + 20
        self.optional_offset = optional
        if struct.unpack_from("<H", data, optional)[0] != 0x20B:
            raise ValueError(path + " is not PE32+ (64-bit)")
        self.linker = "%d.%02d" % struct.unpack_from("<BB", data, optional + 2)
        self.entry_point = struct.unpack_from("<I", data, optional + 16)[0]
        self.image_base = struct.unpack_from("<Q", data, optional + 24)[0]
        self.os_version = "%d.%d" % struct.unpack_from("<HH", data, optional + 40)
        self.image_version = "%d.%d" % struct.unpack_from("<HH", data, optional + 44)
        self.subsystem_version = "%d.%d" % struct.unpack_from("<HH", data, optional + 48)
        self.image_size = struct.unpack_from("<I", data, optional + 56)[0]
        self.checksum = struct.unpack_from("<I", data, optional + 64)[0]
        self.subsystem, self.dll_characteristics = struct.unpack_from("<HH", data, optional + 68)
        self.stack_reserve = struct.unpack_from("<Q", data, optional + 72)[0]
        directory_count = struct.unpack_from("<I", data, optional + 108)[0]
        self.directories = [struct.unpack_from("<II", data, optional + 112 + 8 * i) for i in range(directory_count)]
        self.sections = []
        table = optional + optional_size
        for index in range(section_count):
            at = table + 40 * index
            name = data[at:at + 8].rstrip(b"\0").decode("latin-1")
            virtual_size, rva, raw_size, raw_offset = struct.unpack_from("<IIII", data, at + 8)
            flags = struct.unpack_from("<I", data, at + 36)[0]
            self.sections.append({"name": name, "rva": rva, "virtual_size": virtual_size,
                                  "raw_offset": raw_offset, "raw_size": raw_size, "flags": flags})

    def section_of(self, rva):
        for section in self.sections:
            if section["rva"] <= rva < section["rva"] + max(section["virtual_size"], section["raw_size"]):
                return section
        return None

    def offset_of(self, rva):
        section = self.section_of(rva)
        if section is None:
            raise ValueError("%s: RVA 0x%X is in no section" % (self.path, rva))
        return rva - section["rva"] + section["raw_offset"]

    def text_at(self, rva):
        start = self.offset_of(rva)
        return self.data[start:self.data.index(b"\0", start)].decode("latin-1")

    def section_bytes(self, section):
        """The bytes of a section that are in the file."""
        size = min(section["raw_size"], section["virtual_size"]) if section["virtual_size"] else section["raw_size"]
        return self.data[section["raw_offset"]:section["raw_offset"] + size]

    def directory(self, index):
        return self.directories[index] if index < len(self.directories) else (0, 0)

    def certificate_size(self):
        """Bytes of the Authenticode signature, 0 when the file is not signed."""
        return self.directory(DIR_CERTIFICATE)[1]

    def hybrid(self):
        """"ARM64EC" or "ARM64X" when the file also holds code for the other machine, else None.

        Both have hybrid metadata in their load configuration. An ARM64EC file says
        it is for x64; an ARM64X one says it is for arm64.
        """
        rva = self.directory(DIR_LOAD_CONFIG)[0]
        if rva == 0:
            return None
        at = self.offset_of(rva)
        size = struct.unpack_from("<I", self.data, at)[0]
        if size < LOAD_CONFIG_CHPE + 8:
            return None
        if struct.unpack_from("<Q", self.data, at + LOAD_CONFIG_CHPE)[0] == 0:
            return None
        return "ARM64X" if self.machine == "arm64" else "ARM64EC"

    def file_version(self):
        """The file version of the version resource, such as 10.0.0.169, or None."""
        at = self.data.find(VERSION_SIGNATURE)
        if at < 0:
            return None
        high, low = struct.unpack_from("<II", self.data, at + 8)
        return "%d.%d.%d.%d" % (high >> 16, high & 0xFFFF, low >> 16, low & 0xFFFF)

    def export_name(self):
        """The name the DLL gives itself, which is what its import library records."""
        rva = self.directory(DIR_EXPORT)[0]
        if rva == 0:
            return None
        return self.text_at(struct.unpack_from("<I", self.data, self.offset_of(rva) + 12)[0])

    def exports(self):
        """The exports that have a name: name, ordinal, kind and forwarder.

        kind is "code" when the export is in a section that holds code and "data"
        otherwise; a forwarder (an export that names another DLL) is "forward".
        """
        rva, size = self.directory(DIR_EXPORT)
        if rva == 0:
            return []
        data = self.data
        at = self.offset_of(rva)
        ordinal_base, function_count, name_count, functions, names, ordinals = struct.unpack_from("<IIIIII", data, at + 16)
        result = []
        for index in range(name_count):
            name = self.text_at(struct.unpack_from("<I", data, self.offset_of(names) + 4 * index)[0])
            slot = struct.unpack_from("<H", data, self.offset_of(ordinals) + 2 * index)[0]
            target = struct.unpack_from("<I", data, self.offset_of(functions) + 4 * slot)[0]
            if rva <= target < rva + size:
                result.append({"name": name, "ordinal": ordinal_base + slot, "kind": "forward", "forwarder": self.text_at(target)})
                continue
            section = self.section_of(target)
            is_code = section is not None and section["flags"] & (SECTION_CODE | SECTION_EXECUTE)
            result.append({"name": name, "ordinal": ordinal_base + slot, "kind": "code" if is_code else "data",
                           "forwarder": None, "section": section["name"] if section else "?"})
        self.unnamed_exports = function_count - name_count
        return result

    def imports(self):
        """A list of (DLL, [symbol names]) in the order of the import table.

        An import by ordinal is written #N.
        """
        rva = self.directory(DIR_IMPORT)[0]
        if rva == 0:
            return []
        data = self.data
        at = self.offset_of(rva)
        result = []
        while True:
            lookup, _, _, name, address_table = struct.unpack_from("<IIIII", data, at)
            if name == 0:
                break
            symbols = []
            entry = self.offset_of(lookup or address_table)
            while True:
                value = struct.unpack_from("<Q", data, entry)[0]
                if value == 0:
                    break
                if value >> 63:
                    symbols.append("#%d" % (value & 0xFFFF))
                else:
                    symbols.append(self.text_at((value & 0x7FFFFFFF) + 2))
                entry += 8
            result.append((self.text_at(name), symbols))
            at += 20
        return result

    def debug_entries(self):
        """The types of the debug directory, and the PDB path when there is one."""
        rva, size = self.directory(DIR_DEBUG)
        entries = []
        if rva == 0:
            return entries
        at = self.offset_of(rva)
        for index in range(size // 28):
            _, stamp, _, _, kind, data_size, _, raw = struct.unpack_from("<IIHHIIII", self.data, at + 28 * index)
            entry = {"type": DEBUG_TYPES.get(kind, str(kind)), "timestamp": stamp, "size": data_size}
            if kind == 2 and self.data[raw:raw + 4] == b"RSDS":
                entry["guid"] = self.data[raw + 4:raw + 20].hex()
                entry["pdb"] = self.data[raw + 24:self.data.index(b"\0", raw + 24)].decode("latin-1")
            entries.append(entry)
        return entries

    def rich_header(self):
        """What the linker recorded about the tools: (product id, build, count)."""
        stub = self.data[0x80:self.pe_offset]
        end = stub.find(b"Rich")
        if end < 0:
            return []
        key = struct.unpack_from("<I", stub, end + 4)[0]
        words = [struct.unpack_from("<I", stub, i)[0] ^ key for i in range(0, end, 4)]
        if not words or words[0] != 0x536E6144:  # "DanS"
            return []
        entries = []
        for index in range(4, len(words) - 1, 2):
            entries.append((words[index] >> 16, words[index] & 0xFFFF, words[index + 1]))
        return entries

    def tools(self):
        """The compilers and the linker of the Rich header, as text."""
        named = ["%s build %d (%d objects)" % (RICH_TOOLS[product], build, count)
                 for product, build, count in self.rich_header() if product in RICH_TOOLS]
        return ", ".join(named) if named else "not recorded"
