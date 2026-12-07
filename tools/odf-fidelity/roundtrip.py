# Runs the app's save/reopen cycle with the real x2t, once through OOXML and
# once through ODF, from the same Editor.bin.
#   open:  source -> Editor.bin (8192)
#   OOXML: bin -> s1.docx -> bin -> s2.docx -> bin -> final.docx
#   ODF:   bin -> s1.odt  -> bin -> s2.odt  -> bin -> final.docx
# final.docx is written by the same OOXML writer on both paths, so what differs
# between them came from the ODF leg.
# Usage: python3 roundtrip.py X2T_DIR OUT_DIR SOURCE...
import os
import shutil
import subprocess
import sys
from xml.sax.saxutils import escape

FORMAT = {"bin": 8192, "docx": 65, "odt": 67, "xlsx": 257, "ods": 259, "pptx": 129, "odp": 131}
FAMILY = {"docx": ("docx", "odt"), "xlsx": ("xlsx", "ods"), "pptx": ("pptx", "odp"),
          "odt": ("docx", "odt"), "ods": ("xlsx", "ods"), "odp": ("pptx", "odp")}

X2T_DIR = os.path.abspath(sys.argv[1])
OUT = os.path.abspath(sys.argv[2])
X2T = os.path.join(X2T_DIR, "x2t-x86_64-unknown-linux-gnu")


def convert(src, dst, fmt):
    work = os.path.dirname(dst)
    os.makedirs(work, exist_ok=True)
    params = os.path.join(work, f"params-{os.path.basename(dst)}.xml")
    with open(params, "w") as f:
        f.write('<?xml version="1.0" encoding="utf-8"?>\n'
                '<TaskQueueDataConvert xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" '
                'xmlns:xsd="http://www.w3.org/2001/XMLSchema">\n'
                f"<m_sFileFrom>{escape(src)}</m_sFileFrom>\n<m_sFileTo>{escape(dst)}</m_sFileTo>\n"
                f"<m_nFormatTo>{FORMAT[fmt]}</m_nFormatTo>\n<m_sTempDir>{escape(work)}</m_sTempDir>\n"
                "<options>\n<allowPrivateIP>false</allowPrivateIP>\n"
                "<allowNetworkRequest>false</allowNetworkRequest>\n</options>\n</TaskQueueDataConvert>")
    env = dict(os.environ, APPLICATION_NAME="Euro-Office-Lite", LD_LIBRARY_PATH=X2T_DIR)
    run = subprocess.run([X2T, params], cwd=X2T_DIR, env=env, capture_output=True, text=True, timeout=300)
    os.remove(params)
    if run.returncode != 0:
        raise SystemExit(f"x2t {src} -> {dst}: exit {run.returncode} {run.stderr}{run.stdout}")
    return dst


# Each Editor.bin gets a folder of its own: x2t puts its media/ next to it.
def open_bin(src, folder):
    return convert(src, os.path.join(folder, "Editor.bin"), "bin")


def cycle(bin0, base, ext, final_ext):
    s1 = convert(bin0, os.path.join(base, f"s1.{ext}"), ext)
    b1 = open_bin(s1, os.path.join(base, "o1"))
    s2 = convert(b1, os.path.join(base, f"s2.{ext}"), ext)
    b2 = open_bin(s2, os.path.join(base, "o2"))
    convert(b2, os.path.join(base, "o2", f"final.{final_ext}"), final_ext)


for source in map(os.path.abspath, sys.argv[3:]):
    name = os.path.basename(source)
    stem, src_ext = name.rsplit(".", 1)
    ooxml, odf = FAMILY[src_ext]
    base = os.path.join(OUT, name)
    shutil.rmtree(base, ignore_errors=True)
    os.makedirs(base)
    shutil.copy(source, os.path.join(base, name))
    bin0 = open_bin(source, os.path.join(base, "o0"))
    convert(bin0, os.path.join(base, "o0", f"first.{ooxml}"), ooxml)
    cycle(bin0, os.path.join(base, "ooxml"), ooxml, ooxml)
    cycle(bin0, os.path.join(base, "odf"), odf, ooxml)
    print("done", name)
