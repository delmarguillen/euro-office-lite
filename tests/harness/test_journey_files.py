"""Offline mutations of the upgrade inputs. The application performs the real edits."""
import tempfile
import unittest
import zipfile
from pathlib import Path

from gen.mkooxml import write_package
from journey_files import make_document, verify_document

TOKEN = 'a764bc20'
EDIT = ' Edit' + TOKEN


class JourneyFilesTest(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)

    def original(self, suffix):
        self.path = self.root / ('example.' + suffix)
        make_document(self.path, TOKEN)
        verify_document(self.path, TOKEN, edited=False)
        with zipfile.ZipFile(self.path) as package:
            self.parts = {name: package.read(name).decode() for name in package.namelist()}

    def change(self, name, before, after):
        self.assertEqual(self.parts[name].count(before), 1)
        self.parts[name] = self.parts[name].replace(before, after)

    def check(self, error=None):
        write_package(self.path, self.parts.items())
        if error is None:
            verify_document(self.path, TOKEN, edited=True)
        else:
            with self.assertRaisesRegex(ValueError, error):
                verify_document(self.path, TOKEN, edited=True)

    def test_inputs_are_unique_and_missing_edits_fail(self):
        for suffix, error in [('docx', 'paragraph'), ('xlsx', 'A1'), ('pptx', 'title')]:
            with self.subTest(suffix=suffix):
                self.original(suffix)
                self.check(error)
                other = self.root / ('other.' + suffix)
                make_document(other, '00000000')
                self.assertNotEqual(self.path.read_bytes(), other.read_bytes())
                with self.assertRaises(ValueError):
                    verify_document(other, TOKEN, edited=False)

    def test_docx_split_runs_and_lost_bold(self):
        self.original('docx')
        name = 'word/document.xml'
        self.change(name, 'Report', 'Report</w:t></w:r><w:r><w:t xml:space="preserve">' + EDIT)
        self.check()
        self.change(name, '<w:b/>', '<w:b w:val="0"/>')
        self.check('bold')

    def test_docx_edit_in_other_paragraph(self):
        self.original('docx')
        self.change('word/document.xml', TOKEN, TOKEN + EDIT)
        self.check('paragraph')

    def test_xlsx_recalculation_and_formula(self):
        self.original('xlsx')
        name = 'xl/worksheets/sheet1.xml'
        self.change(name, '<v>12</v>', '<v>47</v>')
        self.check('cached result 148')
        self.change(name, '<v>43</v>', '<v>148</v>')
        self.check()
        self.change(name, '<f>A1*3+7</f>', '')
        self.check('formula in B1')

    def test_xlsx_shared_reference(self):
        self.original('xlsx')
        name = 'xl/worksheets/sheet1.xml'
        self.change(name, '<v>12</v>', '<v>47</v>')
        self.change(name, '<v>43</v>', '<v>148</v>')
        self.change(name, f't="inlineStr"><is><t>Ref{TOKEN}</t></is>', 't="s"><v>1</v>')
        self.parts['xl/sharedStrings.xml'] = (
            '<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">'
            f'<si><t>Other</t></si><si><t>Ref{TOKEN}</t></si></sst>')
        self.check()
        self.change(name, '<v>1</v>', '<v>0</v>')
        self.check('reference in C1')

    def test_pptx_title_only(self):
        name = 'ppt/slides/slide1.xml'
        for source, replacement, reason in [
            ('type="title"', 'type="body"', 'title placeholder'),
            ('x="914400"', 'x="0"', 'geometry'),
            ('cx="7315200"', 'cx="9144000"', 'geometry'),
            ('algn="ctr"', 'algn="l"', 'alignment'),
        ]:
            with self.subTest(source=source):
                self.original('pptx')
                self.change(name, '>Title<', '>Title' + EDIT + '<')
                self.check()
                self.change(name, source, replacement)
                self.check(reason)

    def test_pptx_edit_outside_title(self):
        self.original('pptx')
        self.change('ppt/slides/slide1.xml', f'name="Title {TOKEN}"', f'name="Title{EDIT}"')
        self.check('expected title')

    def test_invalid_input(self):
        with self.assertRaisesRegex(ValueError, 'token'):
            make_document(self.root / 'example.docx', '<bad>')
        self.original('pptx')
        del self.parts['ppt/slides/slide1.xml']
        self.check('missing')


if __name__ == '__main__':
    unittest.main()
