"""Offline controls for the slide move fixture and its independent ZIP reader."""
from contextlib import redirect_stdout
import hashlib
import io
from pathlib import Path
import unittest

from gen import mkpptxmove
from pptx_move import check


ORIGINAL = 'ABCDE comment=B shape=B text=B'
MOVED = 'ACBDE comment=B shape=B text=B'
BROKEN = 'ACBDE comment=missing shape=C text=C'


def package(deck):
    output = io.BytesIO()
    mkpptxmove.oo.write_package(output, deck.items())
    return output


class SlideMove(unittest.TestCase):
    def setUp(self):
        self.deck = mkpptxmove.parts()
        # Reorder just the presentation, keeping slide2.xml as B.
        part = 'ppt/presentation.xml'
        b = '<p:sldId id="257" r:id="rId5"/>'
        c = '<p:sldId id="258" r:id="rId6"/>'
        self.deck[part] = self.deck[part].replace(b + c, c + b)

    def redirect(self, index):
        part = f'ppt/slides/_rels/slide{index}.xml.rels'
        self.deck[part] = self.deck[part].replace('slide2.xml', 'slide3.xml')

    def check_status(self, observed):
        output = io.StringIO()
        with redirect_stdout(output):
            ok = check(package(self.deck), MOVED)
        self.assertEqual(output.getvalue().strip(), observed)
        self.assertEqual(ok, observed == MOVED)

    def test_original_hash_and_order(self):
        original = package(mkpptxmove.parts())
        case = Path(__file__).parent / 'cases/pptx-move-save.toml'
        digest = hashlib.sha256(original.getvalue()).hexdigest()
        self.assertIn(f'input_sha256 = "{digest}"', case.read_text())
        with redirect_stdout(io.StringIO()):
            self.assertTrue(check(original, ORIGINAL))
            self.assertFalse(check(original, MOVED))

    def test_preserved(self):
        self.check_status(MOVED)

    def test_orphan_comment(self):
        part = 'ppt/slides/_rels/slide2.xml.rels'
        self.deck[part] = self.deck['ppt/slides/_rels/slide3.xml.rels']
        self.check_status('ACBDE comment=missing shape=B text=B')

    def test_comment_on_other_slide(self):
        b, c = (f'ppt/slides/_rels/slide{i}.xml.rels' for i in (2, 3))
        self.deck[b], self.deck[c] = self.deck[c], self.deck[b]
        self.check_status('ACBDE comment=invalid shape=B text=B')

    def test_changed_comment(self):
        part = 'ppt/comments/comment1.xml'
        self.deck[part] = self.deck[part].replace('Review B', 'Review C')
        self.check_status('ACBDE comment=invalid shape=B text=B')

    def test_shape_only(self):
        self.redirect(1)
        self.check_status('ACBDE comment=B shape=C text=B')

    def test_text_only(self):
        self.redirect(5)
        self.check_status('ACBDE comment=B shape=B text=C')

    def test_both_defects(self):
        self.deck['ppt/slides/_rels/slide2.xml.rels'] = self.deck['ppt/slides/_rels/slide3.xml.rels']
        del self.deck['ppt/comments/comment1.xml']
        self.redirect(1)
        self.redirect(5)
        self.check_status(BROKEN)
        with redirect_stdout(io.StringIO()):
            self.assertTrue(check(package(self.deck), BROKEN))

    def test_wrong_relationship_id(self):
        part = 'ppt/slides/slide1.xml'
        self.deck[part] = self.deck[part].replace('r:id="rId2"', 'r:id="rId1"')
        with self.assertRaisesRegex(ValueError, 'missing slide relationship'):
            check(package(self.deck), MOVED)


if __name__ == '__main__':
    unittest.main()
