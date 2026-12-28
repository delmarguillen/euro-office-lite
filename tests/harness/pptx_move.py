"""Inspect a saved deck by content, independently of part names and relationship IDs."""
from pathlib import Path
import posixpath
import sys
from xml.etree import ElementTree as ET
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
from journey_files import NS, one, read_xml, require, text

OFFICE = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships'
PACKAGE = 'http://schemas.openxmlformats.org/package/2006/relationships'
RID = '{' + OFFICE + '}id'


def relationships(package, part):
    folder, name = posixpath.split(part)
    rels = read_xml(package, posixpath.join(folder, '_rels', name + '.rels'))
    result = {}
    for rel in rels.findall('{' + PACKAGE + '}Relationship'):
        key = rel.get('Id')
        require(key and key not in result, 'missing or duplicate relationship Id')
        result[key] = rel
    return result


def target(part, rel, kind):
    require(rel is not None and rel.get('Type') == OFFICE + '/' + kind, 'missing ' + kind + ' relationship')
    require(rel.get('TargetMode', 'Internal') == 'Internal', 'external ' + kind + ' target')
    path = rel.get('Target')
    require(path, 'empty ' + kind + ' target')
    return posixpath.normpath(posixpath.join(posixpath.dirname(part), path)).lstrip('/')


def inspect(package):
    presentation = 'ppt/presentation.xml'
    rels = relationships(package, presentation)
    slides = {}
    for entry in read_xml(package, presentation).findall('p:sldIdLst/p:sldId', NS):
        part = target(presentation, rels.get(entry.get(RID)), 'slide')
        slide = read_xml(package, part)
        label = text(slide, 'p:cSld/p:spTree/p:sp/p:txBody/a:p/a:r/a:t')
        require(len(label) == 1 and label in 'ABCDE' and part not in slides, 'unexpected slide')
        slides[part] = label
    order = ''.join(slides.values())
    require(sorted(order) == list('ABCDE'), 'missing or duplicate slide')

    comments = []
    jumps = {}
    for part, label in slides.items():
        rels = relationships(package, part)
        for rel in rels.values():
            if rel.get('Type') == OFFICE + '/comments':
                root = read_xml(package, target(part, rel, 'comments'))
                for comment in root.findall('p:cm', NS):
                    comments.append((label, one(comment, 'p:text').text))
        if label in 'AE':
            path = 'p:nvSpPr/p:cNvPr' if label == 'A' else 'p:txBody/a:p/a:r/a:rPr'
            click = one(read_xml(package, part), 'p:cSld/p:spTree/p:sp/' + path + '/a:hlinkClick')
            require(click.get('action') == 'ppaction://hlinksldjump', 'wrong jump action on ' + label)
            dest = target(part, rels.get(click.get(RID)), 'slide')
            require(dest in slides, 'jump outside presentation')
            jumps[label] = slides[dest]
    comment = 'missing' if not comments else 'invalid'
    if comments == [('B', 'Review B')]:
        comment = 'B'
    return f'{order} comment={comment} shape={jumps["A"]} text={jumps["E"]}'


def check(path, expected):
    with zipfile.ZipFile(path) as package:
        status = inspect(package)
    print(status)
    return status == expected


if __name__ == '__main__':
    try:
        sys.exit(0 if check(*sys.argv[1:]) else 1)
    except (OSError, ET.ParseError, ValueError, zipfile.BadZipFile) as error:
        sys.exit(f'invalid deck: {error}')
