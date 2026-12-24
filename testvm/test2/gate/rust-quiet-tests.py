#!/usr/bin/env python3
"""The tests of a Rust tree that may return early and don't say so.

Usage: rust-quiet-tests.py TESTS.tsv      (fork-root-core.sh runs it)

TESTS.tsv has a line per test of the test binaries: BIN<TAB>ROOT<TAB>NAME, ROOT the
binary's source file (crates/core/src/lib.rs), NAME what `BIN --list` calls the test.
Printed for each such test: BIN<TAB>NAME<TAB>FILE:LINE<TAB>the condition it returns on.

A Rust test can't skip.  One that finds no root, or not the file system it wants, prints
why and returns, and results.py counts it as skipped from what it printed; one that
prints nothing is a pass that nothing tells from a real one.  Only the source shows it: a
#[test] or #[rstest] function with a `return;` or `return Ok(());` in a block that prints
nothing before it, on a condition that calls no function of the file that prints (a
helper such as LoopMount::new says why itself).  A `return` in a closure is taken for the
test's own.  A test in no binary (another system's) is left out; one of a binary whose function
isn't found in the source (a macro made it, say) is listed too.
"""
import os
import re
import sys

TEST = re.compile(r"^\s*#\[(?:\w+::)*(?:rs)?test\b")
FN = re.compile(r"^\s*(?:pub(?:\([^)]*\))? )?(?:const )?(?:async )?(?:unsafe )?fn (\w+)")
IMPL = re.compile(r"^impl(?:<[^>]*>)? (?:.* for )?(\w+)")
RETURN = re.compile(r"\breturn(?: Ok\(\(\)\))?;|\{ return(?: Ok\(\(\)\))? \}")
PRINT = re.compile(r"\be?println!")


def indent(line):
    return len(line) - len(line.lstrip())


def functions(lines):
    """[(name with its impl's type, first line, last line, is it a test)]."""
    out, impl, marked, i = [], None, False, 0
    while i < len(lines):
        line = lines[i]
        m = IMPL.match(line.strip()) if line.lstrip().startswith("impl") else None
        if m and not line.rstrip().endswith("{}"):
            impl = (m.group(1), indent(line))
        elif impl and line.strip() == "}" and indent(line) <= impl[1]:
            impl = None
        marked = marked or bool(TEST.match(line))
        m = FN.match(line)
        if m:
            end = i
            while end < len(lines) - 1 and not ((lines[end].strip() == "}" and indent(lines[end]) <= indent(line))
                                                or (end == i and line.rstrip().endswith("}"))):
                end += 1
            out.append(((impl[0] + "::" if impl else "") + m.group(1), i, end, marked))
            marked = False
            if out[-1][3]:
                i = end      # what a test defines is the test's
        i += 1
    return out


def quiet(lines, fns):
    """{test: (line number, condition)} of its first early return that says nothing."""
    say = [n for n, a, b, test in fns if not test and any(PRINT.search(x) for x in lines[a:b + 1])]
    says = re.compile(r"\b(?:%s)\(" % "|".join(map(re.escape, say))) if say else None
    out = {}
    for name, a, b, test in fns:
        for n in range(a + 1, b) if test else ():
            if not RETURN.search(lines[n]):
                continue
            # The block the return is in: up to the line that opens it, and the statement
            # that line ends (the condition).
            top = n
            if "{ return" not in lines[n]:
                while top > a and not (lines[top].strip() and indent(lines[top]) < indent(lines[n])):
                    top -= 1
            if any(PRINT.search(x) for x in lines[top:n + 1]):
                continue
            first = top
            while first - 1 > a and not re.search(r"[;{}]\s*$|^\s*(?://|$)", lines[first - 1]):
                first -= 1
            cond = " ".join(x.strip() for x in lines[first:top + 1])
            if not (says and says.search(cond)):
                out[name] = (n + 1, cond)
                break
    return out


def main(tests):
    bins = {}
    for line in open(tests, encoding="utf-8"):
        b, root, name = line.rstrip("\n").split("\t")
        bins.setdefault((b, root), []).append(name)
    for (b, root), names in sorted(bins.items()):
        top = os.path.dirname(root)
        files = [root]
        for d, _, fs in os.walk(top if os.path.basename(root) == "lib.rs" else root[:-3]):
            files += [os.path.join(d, f) for f in fs if f.endswith(".rs")]
        seen = set()
        for path in sorted(set(files)):
            with open(path, encoding="utf-8", errors="replace") as f:
                lines = f.read().split("\n")
            fns = functions(lines)
            found = quiet(lines, fns)
            stem = os.path.splitext(os.path.basename(path))[0]
            for fn in sorted({n for n, _, _, test in fns if test}):
                for name in names:
                    parts = name.split("::")
                    if fn in parts and (path == root or stem in parts[:parts.index(fn)]):
                        seen.add(name)
                        if fn in found:
                            at, cond = found[fn]
                            print("%s\t%s\t%s:%d\t%s" % (b, name, os.path.relpath(path, top), at, cond[:160]))
        for name in names:
            if name not in seen:
                print("%s\t%s\t%s\tits function isn't found in the source" % (b, name, os.path.relpath(root, top)))


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit(__doc__.strip().split("\n\n")[1])
    main(sys.argv[1])
