#!/usr/bin/env python3
"""zip_xpath.py FILE 'PART PATH'...: for the zip-xpath check, whether each PATH
finds an element in the XML part PART of the package FILE. PATH is the XPath
subset of Python's ElementTree, relative to the root element of the part
(.//x:cellStyle[@name='Totals']), with the prefixes of NAMESPACES. It reads
elements and attributes by name, so it does not depend on the order x2t writes
attributes in, as a regex on the XML does.

Prints the PART PATH of each that finds nothing, one per line.
Exit status: 0 every PATH found an element, 1 some did not, 2 the file, a
part or a PATH could not be read.
"""
import sys
import zipfile
import xml.etree.ElementTree as ET

NAMESPACES = {
    "w": "http://schemas.openxmlformats.org/wordprocessingml/2006/main",
    "x": "http://schemas.openxmlformats.org/spreadsheetml/2006/main",
    "p": "http://schemas.openxmlformats.org/presentationml/2006/main",
    "a": "http://schemas.openxmlformats.org/drawingml/2006/main",
    "r": "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
    "rel": "http://schemas.openxmlformats.org/package/2006/relationships",
    "ct": "http://schemas.openxmlformats.org/package/2006/content-types",
    "office": "urn:oasis:names:tc:opendocument:xmlns:office:1.0",
    "text": "urn:oasis:names:tc:opendocument:xmlns:text:1.0",
    "table": "urn:oasis:names:tc:opendocument:xmlns:table:1.0",
    "style": "urn:oasis:names:tc:opendocument:xmlns:style:1.0",
    "fo": "urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0",
    "draw": "urn:oasis:names:tc:opendocument:xmlns:drawing:1.0",
    "presentation": "urn:oasis:names:tc:opendocument:xmlns:presentation:1.0",
    "number": "urn:oasis:names:tc:opendocument:xmlns:datastyle:1.0",
    "manifest": "urn:oasis:names:tc:opendocument:xmlns:manifest:1.0",
}


class Unreadable(Exception):
    pass


def read_part(package, part):
    try:
        return ET.fromstring(package.read(part))
    except KeyError:
        raise Unreadable("no part " + part)
    except ET.ParseError as error:
        raise Unreadable("%s is not XML: %s" % (part, error))


def finds(root, path):
    try:
        return root.find(path, NAMESPACES) is not None
    except (SyntaxError, KeyError, TypeError) as error:
        raise Unreadable("bad path %r: %s" % (path, error))


def missing(package, matches):
    roots = {}
    for match in matches:
        part, _, path = match.partition(" ")
        if not path:
            raise Unreadable("no path in %r" % match)
        if part not in roots:
            roots[part] = read_part(package, part)
        if not finds(roots[part], path):
            yield match


def main(argv):
    if len(argv) < 3:
        print(__doc__, file=sys.stderr)
        return 2
    try:
        with zipfile.ZipFile(argv[1]) as package:
            absent = list(missing(package, argv[2:]))
    except (zipfile.BadZipFile, OSError) as error:
        print("cannot read %s: %s" % (argv[1], error), file=sys.stderr)
        return 2
    except Unreadable as error:
        print(str(error), file=sys.stderr)
        return 2
    for match in absent:
        print(match)
    return 1 if absent else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
