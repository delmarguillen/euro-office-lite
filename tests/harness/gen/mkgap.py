# A gap followed by text and a number. Use the same input as the converter test.
from pathlib import Path
import runpy
import sys

suite = Path(__file__).resolve().parents[3] / "x2t-build/tests/test_ods_row_gaps.py"
fixture = runpy.run_path(str(suite))["fixture"]
fixture(Path(sys.argv[1]), [4999], 2, False)
