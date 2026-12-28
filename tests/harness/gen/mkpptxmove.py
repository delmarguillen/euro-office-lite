"""A five-slide deck with a comment on B and two different ways of jumping to B."""
from pathlib import Path
import sys

# run.sh invokes generators in isolated mode.
sys.path.insert(0, str(Path(__file__).resolve().parent))
import mkooxml as oo


def parts():
    deck = dict(oo.slide_parts(oo.KINDS['pptx'][1]))
    template = deck['ppt/slides/slide1.xml']
    ids = []
    links = [('slideMaster', 'slideMasters/slideMaster1.xml'), ('theme', 'theme/theme1.xml'),
             ('commentAuthors', 'commentAuthors.xml')]
    types = [('commentAuthors.xml', 'commentAuthors'), ('comments/comment1.xml', 'comments')]
    jump = '<a:hlinkClick r:id="rId2" action="ppaction://hlinksldjump"/>'
    for i, label in enumerate('ABCDE', 1):
        name = f'slides/slide{i}.xml'
        links.append(('slide', name))
        ids.append(f'<p:sldId id="{255 + i}" r:id="rId{len(links)}"/>')
        if i > 1:
            types.append((name, 'slide'))
        rels = [('slideLayout', '../slideLayouts/slideLayout1.xml')]
        slide = template.replace('Harness slide text', label).replace('sz="2400"', 'sz="9600"')
        if label in 'AE':
            rels.append(('slide', 'slide2.xml'))
            if label == 'A':
                slide = slide.replace('name="Text"/>', f'name="Text">{jump}</p:cNvPr>')
            else:
                slide = slide.replace('sz="9600"/>', f'sz="9600">{jump}</a:rPr>')
        if label == 'B':
            rels.append(('comments', '../comments/comment1.xml'))
        deck['ppt/' + name] = slide
        deck[f'ppt/slides/_rels/slide{i}.xml.rels'] = oo.relationships(rels)

    deck['ppt/_rels/presentation.xml.rels'] = oo.relationships(links)
    deck['ppt/presentation.xml'] = deck['ppt/presentation.xml'].replace(
        '<p:sldId id="256" r:id="rId2"/>', ''.join(ids))
    deck['ppt/commentAuthors.xml'] = (
        oo.XML + f'<p:cmAuthorLst {oo.SLIDE_NAMESPACES}>'
        '<p:cmAuthor id="0" name="Harness" initials="H" lastIdx="1" clrIdx="0"/></p:cmAuthorLst>')
    deck['ppt/comments/comment1.xml'] = (
        oo.XML + f'<p:cmLst {oo.SLIDE_NAMESPACES}>'
        '<p:cm authorId="0" dt="2026-01-01T00:00:00Z" idx="1">'
        '<p:pos x="100" y="100"/><p:text>Review B</p:text></p:cm></p:cmLst>')
    extra = ''.join(f'<Override PartName="/ppt/{part}" ContentType="{oo.OFFICE}presentationml.{kind}+xml"/>'
                    for part, kind in types)
    deck['[Content_Types].xml'] = deck['[Content_Types].xml'].replace('</Types>', extra + '</Types>')
    return deck


if __name__ == '__main__':
    oo.write_package(sys.argv[1], parts().items())
