# One x2t conversion with the parameters the app gives it; the format comes from the extension of DST.
# Usage: python3 convert.py X2T_DIR SRC DST   (DST ending in .bin is an Editor.bin)
import os, subprocess, sys
from xml.sax.saxutils import escape
FORMAT = {"bin": 8192, "docx": 65, "odt": 67, "xlsx": 257, "ods": 259, "pptx": 129, "odp": 131}
def conv(x2tdir, src, dst):
    src, dst, x2tdir = map(os.path.abspath, (src, dst, x2tdir))
    os.makedirs(os.path.dirname(dst), exist_ok=True)
    p = dst + ".params.xml"
    open(p, "w").write('<?xml version="1.0" encoding="utf-8"?>\n<TaskQueueDataConvert xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xmlns:xsd="http://www.w3.org/2001/XMLSchema">\n'
        f"<m_sFileFrom>{escape(src)}</m_sFileFrom>\n<m_sFileTo>{escape(dst)}</m_sFileTo>\n<m_nFormatTo>{FORMAT[dst.rsplit('.',1)[1]]}</m_nFormatTo>\n<m_sTempDir>{escape(os.path.dirname(dst))}</m_sTempDir>\n"
        "<options>\n<allowPrivateIP>false</allowPrivateIP>\n<allowNetworkRequest>false</allowNetworkRequest>\n</options>\n</TaskQueueDataConvert>")
    r = subprocess.run([os.path.join(x2tdir, "x2t-x86_64-unknown-linux-gnu"), p], cwd=x2tdir, env=dict(os.environ, APPLICATION_NAME="Euro-Office-Lite", LD_LIBRARY_PATH=x2tdir), capture_output=True, text=True, timeout=300)
    os.remove(p)
    return r.returncode
if __name__ == "__main__":
    print("exit", conv(*sys.argv[1:4]))
