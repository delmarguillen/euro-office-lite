#!/usr/bin/env python3
"""validate.py [--tools DIR] [--known FILE] [--report FILE] [--summary FILE] FILE...

Validates each OOXML (docx, xlsx, pptx and their templates) and ODF (odt, ods,
odp and theirs) FILE with the validator of its format: OOXML-Validator or
odfvalidator, installed by install.sh under DIR/bin ($HARNESS_VALIDATORS,
~/eol-validators by default). Every finding is matched against the known list
(known.tsv next to this script): a known finding is reported with its cause, a
new one makes the run fail. A file the validator cannot read is always new.

Prints one line per finding: FILE, known or new, cause, tool, part, where (the
XPath of OOXML-Validator without its indices, or -), rule and message,
separated by tabs. --report writes the same lines to FILE, --summary
a Markdown table of the findings by format and cause, with the seconds each
validator took per file.
Exit status: 0 no new finding, 1 some new finding, 2 a validator is missing.
"""
import argparse
import fnmatch
import json
import os
import re
import subprocess
import sys
import time
import zipfile
from collections import Counter, defaultdict

HERE = os.path.dirname(os.path.abspath(__file__))
OOXML = ("docx", "docm", "dotx", "xlsx", "xlsm", "xltx", "pptx", "pptm", "potx")
ODF = ("odt", "ott", "ods", "ots", "odp", "otp")
# The Office version OOXML-Validator checks against: the newest, which knows
# the extensions x2t writes (w14, x14ac and the like).
OFFICE_VERSION = "Microsoft365"
# Every finding: without it OOXML-Validator stops at 1000 a file.
ALL_FINDINGS = "--all"
# Seconds a validator gets for one file.
TOOL_SECONDS = 120
# The rule of a file the validator could not read; no known entry covers it.
UNREADABLE = "unreadable"
KNOWN_COLUMNS = ["tool", "formats", "part", "where", "rule", "message", "cause", "reason", "issue"]
# The index of an element in an XPath: /w:styles[1]/w:style[12].
XPATH_INDEX = re.compile(r"\[\d+\]")
# odfvalidator: "PATH/part[line,column]:  Error: message".
ODF_LINE = re.compile(r"^(?P<where>.*?)(?:\[\d+,\d+\])?:\s+(?P<severity>Fatal|Error|Warning):\s+(?P<message>.*)$")
# The parts a package cannot be read without.
REQUIRED_PARTS = {"ooxml": ("[Content_Types].xml", "_rels/.rels"), "odf": ("mimetype", "content.xml", "META-INF/manifest.xml")}


class Missing(Exception):
    pass


def tool_of(path):
    """ooxml or odf, by the extension of PATH; None for any other file."""
    ext = os.path.splitext(path)[1].lower().lstrip(".")
    if ext in OOXML:
        return "ooxml"
    if ext in ODF:
        return "odf"
    return None


def format_of(path):
    return os.path.splitext(path)[1].lower().lstrip(".")


def tools_dir(given):
    if given:
        return given
    return os.environ.get("HARNESS_VALIDATORS") or os.path.expanduser("~/eol-validators")


def command_of(tools, tool):
    name = {"ooxml": "ooxml-validator", "odf": "odfvalidator"}[tool]
    path = os.path.join(tools, "bin", name)
    if not os.access(path, os.X_OK):
        raise Missing("no {} (run install.sh)".format(path))
    return path


def finding(tool, part, rule, message, xpath=""):
    where = XPATH_INDEX.sub("", xpath) or "-"
    return {"tool": tool, "part": part, "where": where, "rule": rule, "message": " ".join(message.split())}


def unreadable(tool, why):
    return [finding(tool, "-", UNREADABLE, why)]


def run_tool(command, args):
    try:
        done = subprocess.run([command] + args, capture_output=True, text=True,
                              timeout=TOOL_SECONDS, errors="replace")
    except subprocess.TimeoutExpired:
        return None, "no answer within {} s".format(TOOL_SECONDS)
    return done, ""


def last_line(text):
    lines = [line.strip() for line in text.splitlines() if line.strip()]
    return lines[-1] if lines else "no output"


# OOXML-Validator prints a JSON list of errors, or, with several files, a
# list of {FilePath, ValidationErrorInfoList}.
def ooxml_errors(data):
    if isinstance(data, dict):
        data = [data]
    errors = []
    for item in data:
        if isinstance(item, dict) and "ValidationErrorInfoList" in item:
            errors.extend(item["ValidationErrorInfoList"] or [])
            continue
        errors.append(item)
    return errors


def ooxml_finding(error):
    path = error.get("Path") or {}
    part = path.get("PartUri") or "-"
    return finding("ooxml", part, error.get("Id") or "-", error.get("Description") or "", path.get("XPath") or "")


def validate_ooxml(command, path):
    done, why = run_tool(command, [path, OFFICE_VERSION, ALL_FINDINGS])
    if done is None:
        return unreadable("ooxml", why)
    try:
        data = json.loads(done.stdout)
    except ValueError:
        return unreadable("ooxml", "exit {}: {}".format(done.returncode, last_line(done.stdout + done.stderr)))
    if done.returncode != 0:
        return unreadable("ooxml", "exit {}: {}".format(done.returncode, last_line(done.stderr)))
    return [ooxml_finding(error) for error in ooxml_errors(data)]


def odf_part(where, path):
    if where == path:
        return "-"
    if where.startswith(path + "/"):
        return where[len(path) + 1:]
    return where


def odf_findings(output, path):
    found = []
    for line in output.splitlines():
        match = ODF_LINE.match(line.strip())
        if not match:
            continue
        part = odf_part(match.group("where"), path)
        # A Fatal is a package odfvalidator could not read.
        rule = UNREADABLE if match.group("severity") == "Fatal" else match.group("severity")
        found.append(finding("odf", part, rule, match.group("message")))
    return found


# odfvalidator exits 0 for a valid file, 2 when it found errors, and 0 with a
# Fatal for a package it could not read.
def validate_odf(command, path):
    # -e: extended conformance, which allows the foreign elements and
    # attributes LibreOffice writes (loext:, calcext:); -w: warnings too.
    done, why = run_tool(command, ["-e", "-w", path])
    if done is None:
        return unreadable("odf", why)
    found = odf_findings(done.stdout + "\n" + done.stderr, path)
    if done.returncode not in (0, 2):
        return unreadable("odf", "exit {}: {}".format(done.returncode, last_line(done.stdout + done.stderr)))
    if done.returncode == 2 and not found:
        return unreadable("odf", "exit 2 and no finding: {}".format(last_line(done.stdout + done.stderr)))
    return found


VALIDATORS = {"ooxml": validate_ooxml, "odf": validate_odf}


# The validators read what they find: odfvalidator passes a ZIP cut after its
# first parts. The package is checked first: a whole ZIP, every CRC right,
# and the parts every document has.
def package_problem(tool, path):
    try:
        with zipfile.ZipFile(path) as package:
            broken = package.testzip()
            names = set(package.namelist())
    except (zipfile.BadZipFile, OSError, EOFError) as error:
        return "not a whole ZIP: {}".format(error)
    if broken:
        return "bad CRC in {}".format(broken)
    missing = [part for part in REQUIRED_PARTS[tool] if part not in names]
    if missing:
        return "no " + ", ".join(missing)
    return ""


# --- the known list ---------------------------------------------------------------

def read_known(path):
    entries = []
    with open(path, encoding="utf-8") as source:
        for number, line in enumerate(source, 1):
            line = line.rstrip("\r\n")
            if not line or line.startswith("#"):
                continue
            fields = line.split("\t")
            if fields == KNOWN_COLUMNS:
                continue
            if len(fields) != len(KNOWN_COLUMNS):
                raise ValueError("{}:{}: {} columns, expected {}".format(path, number, len(fields), len(KNOWN_COLUMNS)))
            entry = dict(zip(KNOWN_COLUMNS, fields))
            entry["pattern"] = re.compile(entry["message"])
            entry["line"] = number
            entries.append(entry)
    return entries


def formats_match(entry, fmt):
    return entry["formats"] == "*" or fmt in entry["formats"].split(",")


def covers(entry, fmt, found):
    if found["rule"] == UNREADABLE:
        return False
    if entry["tool"] != found["tool"] or not formats_match(entry, fmt):
        return False
    if not fnmatch.fnmatchcase(found["part"], entry["part"]):
        return False
    if not fnmatch.fnmatchcase(found["where"], entry["where"]):
        return False
    if entry["rule"] != "*" and entry["rule"] != found["rule"]:
        return False
    return entry["pattern"].fullmatch(found["message"]) is not None


def known_entry(entries, fmt, found):
    for entry in entries:
        if covers(entry, fmt, found):
            return entry
    return None


# --- one file ----------------------------------------------------------------------

def validate_file(tools, entries, path):
    """The findings of PATH, each with its known entry or None, and the seconds."""
    tool = tool_of(path)
    command = command_of(tools, tool)
    started = time.monotonic()
    problem = package_problem(tool, path)
    if problem:
        found = [finding("package", "-", UNREADABLE, problem)]
    else:
        found = VALIDATORS[tool](command, os.path.abspath(path))
    seconds = time.monotonic() - started
    fmt = format_of(path)
    for item in found:
        item["entry"] = known_entry(entries, fmt, item)
    return tool, found, seconds


def line_of(path, item):
    entry = item["entry"]
    state = "known" if entry else "new"
    cause = entry["cause"] if entry else "-"
    return "\t".join([path, state, cause, item["tool"], item["part"], item["where"], item["rule"], item["message"]])


# --- the summary ---------------------------------------------------------------------

def summary_rows(results):
    """(format, cause or new message) -> [files, findings]."""
    rows = defaultdict(lambda: [set(), 0])
    for path, _, found, _ in results:
        fmt = format_of(path)
        for item in found:
            entry = item["entry"]
            key = (fmt, entry["cause"] if entry else "NEW " + item["part"] + " " + item["message"][:120])
            rows[key][0].add(path)
            rows[key][1] += 1
    return rows


def timing_rows(results):
    seconds = defaultdict(list)
    for _, tool, _, spent in results:
        seconds[tool].append(spent)
    return seconds


def files_by_format(results):
    counts = Counter(format_of(path) for path, _, _, _ in results)
    clean = Counter(format_of(path) for path, _, found, _ in results if not found)
    return counts, clean


def write_summary(path, results, entries):
    counts, clean = files_by_format(results)
    lines = ["| format | files | without findings |", "|---|---|---|"]
    for fmt in sorted(counts):
        lines.append("| {} | {} | {} |".format(fmt, counts[fmt], clean[fmt]))
    lines += ["", "| format | cause | files | findings |", "|---|---|---|---|"]
    rows = summary_rows(results)
    for (fmt, cause) in sorted(rows):
        files, total = rows[(fmt, cause)]
        lines.append("| {} | {} | {} | {} |".format(fmt, cause.replace("|", "\\|"), len(files), total))
    lines += ["", "| validator | files | seconds per file (mean) | slowest |", "|---|---|---|---|"]
    for tool, spent in sorted(timing_rows(results).items()):
        lines.append("| {} | {} | {:.2f} | {:.2f} |".format(tool, len(spent), sum(spent) / len(spent), max(spent)))
    used = {item["entry"]["line"] for _, _, found, _ in results for item in found if item["entry"]}
    unused = [entry for entry in entries if entry["line"] not in used]
    if unused:
        lines += ["", "Lines of the known list no file showed: " + ", ".join(e["cause"] + " (line " + str(e["line"]) + ")" for e in unused)]
    with open(path, "w", encoding="utf-8") as out:
        out.write("\n".join(lines) + "\n")


def main(argv):
    parser = argparse.ArgumentParser(usage=__doc__)
    parser.add_argument("files", nargs="+")
    parser.add_argument("--tools", default="")
    parser.add_argument("--known", default=os.path.join(HERE, "known.tsv"))
    parser.add_argument("--report", default="")
    parser.add_argument("--summary", default="")
    args = parser.parse_args(argv[1:])

    entries = read_known(args.known)
    tools = tools_dir(args.tools)
    results = []
    report = []
    for path in args.files:
        if tool_of(path) is None:
            continue
        try:
            tool, found, seconds = validate_file(tools, entries, path)
        except Missing as error:
            print("[validate] " + str(error), file=sys.stderr)
            return 2
        results.append((path, tool, found, seconds))
        report += [line_of(path, item) for item in found]
    for line in report:
        print(line)
    if args.report:
        with open(args.report, "w", encoding="utf-8") as out:
            out.write("".join(line + "\n" for line in report))
    if args.summary:
        write_summary(args.summary, results, entries)
    new = sum(1 for line in report if line.split("\t")[1] == "new")
    print("[validate] {} files, {} findings, {} new".format(len(results), len(report), new), file=sys.stderr)
    return 1 if new else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
