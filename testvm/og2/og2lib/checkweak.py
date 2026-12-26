"""`og2 check-weak COMMIT` (ottergrind2.md §4.6, §8.3): a weak-test fixer's commit holds tests only.

A weak-test fixer writes a test that kills the mutant, never a code change.  A commit passes when
every change in it is
  - a file under a `tests` directory (holt/tests/..., rescue/src/app/tests/...) or a `tests.rs`,
  - a line inside a #[cfg(test)] item of a Rust file (the attribute's own line, through the end of
    the item it gates: its `{...}` block or its `;`; `#![cfg(test)]` gates the whole file; also
    #[cfg(all(test, ...))]), judged in the old file for a removed line and the new file for an
    added one,
  - a line of testvm/og2/mutants-skip.tsv (an equivalent mutant; each added row must be well
    formed, mutants.skip_row, and is listed for the light lines-review, §8.3).
Anything else (a non-test line, another file, a deleted or binary file outside tests) is refused.
Comments and string literals are skipped when finding items, so a `{` in a string or a
`#[cfg(test)]` in a comment changes nothing.

check_commit(REPO, COMMIT) reads the commit's diff and its parent's and its own files by git;
check_diff(DIFF_TEXT, TREE) a unified diff against TREE: applied forward in memory, or, when TREE
has it applied already (a plant copy), backward.  Both return {ok, refused: [{file, line, side,
why, text}], files, skip_rows, review}.
"""

import os
import re
import subprocess

from . import Og2Error
from . import mutants as MU

SKIP_FILE = "testvm/og2/mutants-skip.tsv"
_CFG_TEST = re.compile(r"#\s*(!?)\s*\[\s*cfg\s*\(\s*(?:test\s*\)|all\s*\(\s*test\s*[,)])")
_ITEM_KW = re.compile(r"\s*(?:pub(?:\([^)]*\))?\s+)?(?:unsafe\s+|async\s+|const\s+|extern\s+(?:\"[^\"]*\"\s+)?)*"
                      r"(?:fn|struct|enum|impl|mod|trait|type|use|const|static|union|macro_rules!|extern)\b")


# --- Rust: comment and string stripping, #[cfg(test)] regions --------------------------------------------

def strip(src):
    """SRC with every comment and string or char literal's text turned to spaces (newlines kept), so
    offsets and line numbers still agree."""
    out = list(src)
    n = len(src)
    i = 0

    def blank(a, b):
        for k in range(a, min(b, n)):
            if out[k] != "\n":
                out[k] = " "

    while i < n:
        c = src[i]
        if c == "/" and src.startswith("//", i):
            j = src.find("\n", i)
            j = n if j < 0 else j
            blank(i, j)
            i = j
        elif c == "/" and src.startswith("/*", i):
            depth, j = 1, i + 2
            while j < n and depth:
                if src.startswith("/*", j):
                    depth, j = depth + 1, j + 2
                elif src.startswith("*/", j):
                    depth, j = depth - 1, j + 2
                else:
                    j += 1
            blank(i, j)
            i = j
        elif c in "rb" and re.match(r"(?:br|rb|r)#*\"", src[i:i + 300]) and (i == 0 or not (src[i - 1].isalnum()
                                                                                       or src[i - 1] == "_")):
            m = re.match(r"(?:br|rb|r)(#*)\"", src[i:])
            close = "\"" + m.group(1)
            j = src.find(close, i + m.end())
            j = n if j < 0 else j + len(close)
            blank(i, j)
            i = j
        elif c == "\"":
            j = i + 1
            while j < n and src[j] != "\"":
                j += 2 if src[j] == "\\" else 1
            blank(i, j + 1)
            i = j + 1
        elif c == "'":
            if src.startswith("\\", i + 1):
                j = src.find("'", i + 2)
                j = i + 1 if j < 0 or j - i > 12 else j
                blank(i, j + 1)
                i = j + 1
            elif i + 2 < n and src[i + 2] == "'":
                blank(i, i + 3)
                i += 3
            else:
                i += 1                                  # a lifetime or a label
        else:
            i += 1
    return "".join(out)


def _line_of(text, off):
    return text.count("\n", 0, off) + 1


def _item_end(code, k):
    """The offset just past the item starting at K: its first depth-0 `{...}` or `;` (`,` for a
    field, an arm or an argument: an item with no item keyword)."""
    j = k
    n = len(code)
    while j < n:                                  # further attributes
        m = re.compile(r"\s*#\s*\[").match(code, j)
        if not m:
            break
        depth, j = 1, m.end()
        while j < n and depth:
            depth += {"[": 1, "]": -1}.get(code[j], 0)
            j += 1
    is_item = bool(_ITEM_KW.match(code, j))
    depth = 0
    while j < n:
        c = code[j]
        if c in "([{":
            depth += 1
        elif c in ")]}":
            if depth == 0:
                return j                          # the enclosing block ends first
            depth -= 1
            if depth == 0 and c == "}":
                return j + 1
        elif depth == 0 and (c == ";" or (c == "," and not is_item)):
            return j + 1
        j += 1
    return n


def test_regions(src):
    """[(first line, last line)] of SRC's #[cfg(test)] items (1-based, inclusive)."""
    code = strip(src)
    total = src.count("\n") + 1
    out = []
    for m in _CFG_TEST.finditer(code):
        a = m.start()
        b = code.find("]", m.end())
        b = b + 1 if b >= 0 else m.end()
        if m.group(1):                            # #![cfg(test)]: the whole file (or block) is tests
            out.append((1, total))
            continue
        e = _item_end(code, b)
        out.append((_line_of(code, a), _line_of(code, max(a, e - 1))))
    return out


def in_regions(line, regions):
    return any(a <= line <= b for a, b in regions)


# --- diffs -----------------------------------------------------------------------------------------------------

_HUNK = re.compile(r"^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@")


def parse_diff(text):
    """[{old, new, old_null, new_null, binary, hunks: [{old_start, new_start, lines: [(op, text)]}]}] of a
    unified diff (git's or plain)."""
    files, cur, hunk = [], None, None
    left = [0, 0]

    def new_file():
        f = {"old": None, "new": None, "old_null": False, "new_null": False, "binary": False, "hunks": [],
             "seen_minus": False}
        files.append(f)
        return f

    for ln in (text or "").split("\n"):
        if hunk is not None and (left[0] > 0 or left[1] > 0) and ln[:1] in (" ", "-", "+", "\\"):
            if ln[:1] == "\\":
                continue
            hunk["lines"].append((ln[0], ln[1:]))
            if ln[0] in " -":
                left[0] -= 1
            if ln[0] in " +":
                left[1] -= 1
            continue
        hunk = None
        if ln.startswith("diff --git "):
            cur = new_file()
            m = re.match(r"diff --git a/(.+) b/(.+)$", ln)
            if m:
                cur["old"], cur["new"] = m.group(1), m.group(2)
        elif ln.startswith("--- "):
            if cur is None or cur["hunks"] or cur["seen_minus"]:
                cur = new_file()
            p = ln[4:].split("\t")[0].strip()
            cur["seen_minus"] = True
            cur["old_null"] = p == "/dev/null"
            if not cur["old_null"]:
                cur["old"] = p[2:] if p.startswith("a/") else p
        elif ln.startswith("+++ ") and cur is not None:
            p = ln[4:].split("\t")[0].strip()
            cur["new_null"] = p == "/dev/null"
            if not cur["new_null"]:
                cur["new"] = p[2:] if p.startswith("b/") else p
        elif ln.startswith(("Binary files", "GIT binary patch")) and cur is not None:
            cur["binary"] = True
        elif ln.startswith("new file mode") and cur is not None:
            cur["old_null"] = True
        elif ln.startswith("deleted file mode") and cur is not None:
            cur["new_null"] = True
        else:
            m = _HUNK.match(ln)
            if m and cur is not None:
                hunk = {"old_start": int(m.group(1)), "new_start": int(m.group(3)), "lines": []}
                left = [int(m.group(2) if m.group(2) is not None else 1),
                        int(m.group(4) if m.group(4) is not None else 1)]
                cur["hunks"].append(hunk)
    for f in files:
        f.pop("seen_minus", None)
        if f["old_null"]:
            f["old"] = None
        if f["new_null"]:
            f["new"] = None
    return [f for f in files if f["old"] or f["new"]]


def changes(fd):
    """[(side, line number, text)]: side "-" a removed line (old numbering), "+" an added one (new)."""
    out = []
    for h in fd["hunks"]:
        o, n = h["old_start"], h["new_start"]
        for op, t in h["lines"]:
            if op == " ":
                o, n = o + 1, n + 1
            elif op == "-":
                out.append(("-", o, t))
                o += 1
            else:
                out.append(("+", n, t))
                n += 1
    return out


def apply(old_text, fd, reverse=False):
    """FD's hunks applied to OLD_TEXT (reverse: taken back from it): the other side, or None when
    they do not apply."""
    lines = old_text.split("\n") if old_text else []
    out, i = [], 0
    for h in fd["hunks"]:
        start = (h["new_start"] if reverse else h["old_start"]) - 1
        if not any(op != ("-" if reverse else "+") for op, _ in h["lines"]):
            start += 1                              # a hunk with no old lines: its start is the line before
        if start < i:
            return None
        out.extend(lines[i:start])
        i = start
        for op, t in h["lines"]:
            keep, drop = (("+", "-") if reverse else ("-", "+"))
            if op == " " or op == keep:
                if i >= len(lines) or lines[i] != t:
                    return None
                i += 1
                if op == " ":
                    out.append(t)
            else:
                out.append(t)
    out.extend(lines[i:])
    return "\n".join(out)


# --- the check -------------------------------------------------------------------------------------------------

def allowed_path(p):
    parts = p.split("/")
    return "tests" in parts[:-1] or parts[-1] == "tests.rs"


def check_files(fds, read_old, read_new):
    """{ok, refused, files, skip_rows, review} for parsed diff files FDS; READ_OLD(path) and
    READ_NEW(path) give a file's text on each side (None: none)."""
    refused, skip_rows, review = [], [], []
    files = []
    for fd in fds:
        path = fd["new"] if not fd["new_null"] else fd["old"]
        files.append(path)
        if path == SKIP_FILE:
            for side, n, t in changes(fd):
                if side == "+" and t.strip() and not t.startswith("#"):
                    row, why = MU.skip_row(t, n)
                    skip_rows.append(row)
                    review.append(f"{SKIP_FILE}:{n}: {t}")
                    if why:
                        refused.append({"file": path, "line": n, "side": side, "why": f"mutants-skip.tsv row: {why}",
                                        "text": t})
            continue
        if allowed_path(path) and (fd["old"] is None or allowed_path(fd["old"])):
            continue
        if fd["binary"]:
            refused.append({"file": path, "line": None, "side": None, "why": "a binary file outside tests/",
                            "text": ""})
            continue
        if not path.endswith(".rs"):
            refused.append({"file": path, "line": None, "side": None,
                            "why": "not a test file, a Rust file or mutants-skip.tsv", "text": ""})
            continue
        if fd["old"] and fd["new"] and fd["old"] != fd["new"] and not fd["old_null"] and not fd["new_null"]:
            refused.append({"file": path, "line": None, "side": None, "why": f"renamed from {fd['old']}",
                            "text": ""})
            continue
        regs = {}
        for side, n, t in changes(fd):
            if side not in regs:
                text = read_old(fd["old"]) if side == "-" else read_new(fd["new"])
                regs[side] = test_regions(text) if text is not None else []
            if not in_regions(n, regs[side]):
                refused.append({"file": path, "line": n, "side": side,
                                "why": f"{'a removed' if side == '-' else 'an added'} line outside #[cfg(test)]",
                                "text": t})
    return {"ok": not refused, "refused": refused, "files": files, "skip_rows": skip_rows, "review": review}


def _git(repo, *args):
    r = subprocess.run(["git", "-C", repo, *args], stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    if r.returncode:
        raise Og2Error(f"git {' '.join(args)}: {r.stderr.decode(errors='replace').strip()[-300:]}")
    return r.stdout.decode("utf-8", errors="replace")


def check_commit(repo, commit):
    full = _git(repo, "rev-parse", "--verify", f"{commit}^{{commit}}").strip()
    parents = _git(repo, "rev-list", "--parents", "-n", "1", full).split()[1:]
    if len(parents) != 1:
        raise Og2Error(f"check-weak: {commit} has {len(parents)} parents (one: a fixer's commit)")
    diff = _git(repo, "diff", "--no-color", "--no-ext-diff", "-M", "--unified=0", parents[0], full)

    def show(rev):
        def f(path):
            if not path:
                return None
            r = subprocess.run(["git", "-C", repo, "show", f"{rev}:{path}"], stdout=subprocess.PIPE,
                               stderr=subprocess.DEVNULL)
            return r.stdout.decode("utf-8", errors="replace") if r.returncode == 0 else None
        return f
    out = check_files(parse_diff(diff), show(parents[0]), show(full))
    out["commit"] = full
    return out


def check_diff(text, tree):
    """A unified diff against TREE: forward when it applies to TREE, else backward (TREE has it
    applied already, a plant copy)."""
    fds = parse_diff(text)
    if not fds:
        raise Og2Error("check-weak --diff: no file in the diff")

    def read(p):
        try:
            with open(os.path.join(tree, p), encoding="utf-8", errors="replace") as f:
                return f.read()
        except (OSError, TypeError):
            return None

    for mode in ("forward", "backward"):
        olds, news, ok = {}, {}, True
        for fd in fds:
            if mode == "forward":
                here = None if fd["old_null"] else read(fd["old"])
                other = apply(here or "", fd) if (here is not None or fd["old_null"]) else None
                olds[fd["old"]], news[fd["new"]] = here, other
                ok = ok and (other is not None or fd["new_null"])
            else:
                here = None if fd["new_null"] else read(fd["new"])
                other = apply(here or "", fd, reverse=True) if (here is not None or fd["new_null"]) else None
                olds[fd["old"]], news[fd["new"]] = other, here
                ok = ok and (other is not None or fd["old_null"])
        if ok:
            out = check_files(fds, olds.get, news.get)
            out["applied"] = mode
            return out
    raise Og2Error(f"check-weak --diff: the diff applies to {tree} neither forward nor backward")


def text_report(res):
    head = f"og2 check-weak {res.get('commit') or 'diff'}: " + ("ok: tests only" if res["ok"] else
                                                                 f"REFUSED: {len(res['refused'])} change(s) "
                                                                 "outside tests")
    lines = [head]
    for r in res["refused"]:
        where = f"{r['file']}:{r['line']}" if r["line"] else r["file"]
        lines.append(f"  refused {where} ({r['side'] or ''}) {r['why']}: {r['text'].strip()[:120]}")
    for r in res["review"]:
        lines.append(f"  lines-review: {r}")
    return "\n".join(lines)
