"""F1 document, embedded fonts and first-launch evidence, without running a GUI."""
import json
import os
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest.mock import patch
from xml.etree import ElementTree as ET

import font_journey as fj
from journey_files import WORD, NS
from release_results import CHECKS
from test_font_generation import sample

FONTS = """name type encoding emb sub uni object ID
-----------------------------------------
BAAAAA+Carlito TrueType Identity-H yes yes yes 12 0
CAAAAA+Carlito-Bold TrueType Identity-H yes yes yes 21 0
"""


class FontJourneyTest(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.folder = Path(work.name) / 'f1'
        self.folder.mkdir()
        self.token = 'ab12cd34'
        self.doc = self.folder / ('carlito-' + self.token + '.docx')
        fj.fixture(self.doc, self.token)

    def test_both_paragraphs_specify_carlito(self):
        with zipfile.ZipFile(self.doc) as archive:
            doc = ET.fromstring(archive.read(WORD))
        runs = doc.findall('w:body/w:p/w:r', NS)
        self.assertEqual([run.find('w:t', NS).text for run in runs], ['Regular ab12cd34', 'Bold ab12cd34'])
        for i, run in enumerate(runs):
            props = run.find('w:rPr', NS)
            self.assertEqual(set(props.find('w:rFonts', NS).attrib.values()), {'Carlito'})
            self.assertEqual(props.find('w:b', NS) is not None, i == 1)

    def test_no_substitution(self):
        fj.check_fonts(FONTS)
        fj.check_fonts(FONTS.replace('+Carlito ', '+Carlito-Regular '))
        for data in (FONTS.replace('Carlito', 'Calibri'), FONTS.replace('-Bold', ''),
                     FONTS.replace('Carlito-Bold', 'Other-Bold'), FONTS + FONTS.replace('Carlito', 'Arial')):
            with self.assertRaises(ValueError):
                fj.check_fonts(data)
        with self.assertRaisesRegex(ValueError, 'font not embedded'):
            fj.check_fonts(FONTS.replace('yes yes yes', 'no yes yes'))

    def make_report(self):
        report = dict(run='44', attempt='1', sha='c'*40, round='keep', visual_review='pending', token=self.token)
        checks = [dict(check=k, ok=True, expected_ok=True, detail='pid 41') for k in CHECKS]
        keep = dict(verdict='ok', lost='', checks=checks)
        packages = {}
        for role, launch, key, pid in [('previous', 'open', 'from', 31), ('target', 'reopen', 'to', 51)]:
            pkg, cache = sample('linux', fj.TAGS[role][1:])
            pkg.update(name=role + '.deb', binary_sha256=str(pid)*32)
            packages[role] = pkg
            keep[key] = pkg['name']
            keep[key + '_binary_sha256'] = pkg['binary_sha256']
            (self.folder / (launch + '.pid')).write_text(str(pid))
            (self.folder / (launch + '.status')).write_text('0')
            report[role] = dict(package=pkg, pid=pid, cache=dict(cache, pid=pid, lock_pid=pid), step='close',
                                seconds=1, binary_sha256=pkg['binary_sha256'], path=str(self.doc),
                                sha256=fj.sha256_of(self.doc), exit=0, outcome='passed')
        report['first'] = dict(pid=41, cache=dict(cache, pid=41, lock_pid=41), seconds=1,
                               binary_sha256=pkg['binary_sha256'], outcome='passed')
        (self.folder.parent / 'upgrade.json').write_text(json.dumps(keep))
        (self.folder / 'export.fonts').write_text(FONTS)
        for ext in ('pdf', 'png'):
            (self.folder / ('export.' + ext)).write_bytes(ext.encode())
        report['target'].update(screenshot='observed', fonts=FONTS, pdf=fj.sha256_of(self.folder / 'export.pdf'),
                                render=fj.sha256_of(self.folder / 'export.png'))
        return report, packages

    @patch.dict(os.environ, GITHUB_RUN_ID='44', GITHUB_SHA='c'*40, GITHUB_RUN_ATTEMPT='1')
    @patch('font_journey.screenshot_digest', return_value='observed')
    def test_first_launch_cannot_be_replaced_by_the_second(self, _):
        report, packages = self.make_report()
        fj.audit(self.folder, report, packages)
        report['first']['cache']['marker'] = report['previous']['cache']['marker']
        with self.assertRaisesRegex(ValueError, 'stale font marker'):
            fj.audit(self.folder, report, packages)
        report, packages = self.make_report()
        report['first']['cache']['marker_mtime_ns'] += 1
        with self.assertRaisesRegex(ValueError, 'changed after first'):
            fj.audit(self.folder, report, packages)
        report, packages = self.make_report()
        report['first']['pid'] = 51
        with self.assertRaisesRegex(ValueError, 'wrong first'):
            fj.audit(self.folder, report, packages)
        report, packages = self.make_report()
        self.doc.write_bytes(b'changed')
        with self.assertRaisesRegex(ValueError, 'wrong F1 document'):
            fj.audit(self.folder, report, packages)


if __name__ == '__main__':
    unittest.main()
