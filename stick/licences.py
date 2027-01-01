#!/usr/bin/env python3
"""licences.py: the licences of the Rust libraries in rustic-bko (docs/design/distribution.md, "Built (DI6)").

    licences.py make --rustic REPO --rev REV --out stick/licences-rustic.txt

Run it by hand when rustic-bko changes, on a host that has the fork as a git repository and all its
crates (cargo runs --offline), and commit the result: backup-tarball.sh puts it in the tarball and both
packages, and refuses one that was made for another rustic-bko.

The file's first lines: "rustic REV", "rustic_core REV", "rust X.Y.Z", "licences: ID ID ..." (what the
.rpm names as its licence).  Then a line for each library, and each licence text once.

Which libraries: those that are built into the program for Linux, amd64 or arm64.  Not those that only run
while it is built (build scripts, macros).  Each needs a licence of ALLOWED, and that licence's text: its
own, or a line in NO_TEXT.  Exit 2 when one hasn't, with each reason, and nothing is written.
"""

import argparse
import json
import os
import re
import subprocess
import sys
import tempfile

# DECISION(licences-committed): one committed text, made again when rustic-bko changes.
# Alternative: made at each build, which needs all crates there. Default, not asked.

# The licences that a library may have.  Where it offers a choice, the first of them here is taken.
# With each, words by which its text is known (small letters, without signs).
WORDS = {
    "MIT": "the above copyright notice and this permission notice",
    "Apache-2.0": "terms and conditions for use reproduction and distribution",
    "ISC": "provided that the above copyright notice and this permission notice appear in all copies",
    "BSD-2-Clause": "redistribution and use in source and binary forms",
    "BSD-3-Clause": "redistribution and use in source and binary forms",
    "Zlib": "altered source versions must be plainly marked as such",
    "0BSD": "permission to use copy modify and or distribute this software for any purpose",
    "Unicode-3.0": "permission notice appear with all copies of the data files or software",
    "Unicode-DFS-2016": "permission notice appear with all copies of the data files or software",
    "WTFPL": "do what the fuck you want to public license",
    "MPL-2.0": "mozilla public license version 2 0",
}
ALLOWED = tuple(WORDS)[:-1]
# The MPL-2.0 asks us to say where the source is.  Only these libraries, each looked at, may have it.
MPL = ("option-ext",)
# Libraries that don't ship the text of their licence: the standard text of this one stands for it.
NO_TEXT = {
    "abscissa_core": "Apache-2.0", "aes256ctr_poly1305aes": "MIT", "awaitable-error": "MIT", "binrw": "MIT", "canonical-path": "Apache-2.0",
    "dav-server": "Apache-2.0", "dunce": "Apache-2.0", "governor": "MIT", "hifijson": "MIT", "htmlescape": "MIT", "integer-sqrt": "MIT", "jaq-core": "MIT",
    "jaq-json": "MIT", "jaq-std": "MIT", "openssh-sftp-protocol-error": "MIT", "opentelemetry": "Apache-2.0",
    "opentelemetry-http": "Apache-2.0", "opentelemetry-otlp": "Apache-2.0", "opentelemetry_sdk": "Apache-2.0", "pariter": "MIT",
    "ratatui-termina": "MIT", "suppaftp": "MIT", "vtparse": "MIT", "wezterm-input-types": "MIT", "xml-rs": "MIT",
}
# zstd may be had under the BSD licence or the GPL 2; we take the first.
LEFT_OUT = {("zstd-sys", "zstd/COPYING")}
TARGETS = ("x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl")
NAME = re.compile(r"(?i)(licen[sc]e|copying|copyright|notice|unlicense)")
RULE = "\n" + "-" * 78 + "\n\n"


class Refused(Exception):
    pass


def run(*cmd, cwd=None):
    r = subprocess.run(cmd, cwd=cwd, capture_output=True, check=False)
    if r.returncode:
        raise Refused(f"{' '.join(cmd[:4])} ...: {r.stderr.decode(errors='replace').strip()}")
    return r.stdout


def choose(expression, allowed):
    """The licences that hold for us, as a list; None when ALLOWED doesn't cover EXPRESSION."""
    words = re.findall(r"[()/]|[^\s()/]+", expression)

    def either():
        parts = [both()]
        while words and words[0] in ("OR", "/"):
            words.pop(0)
            parts.append(both())
        return min((p for p in parts if p), key=lambda p: max(map(allowed.index, p)), default=None)

    def both():
        parts = [one()]
        while words and words[0] == "AND":
            words.pop(0)
            parts.append(one())
        return sum(parts, []) if all(parts) else None

    def one():
        word = words.pop(0) if words else ""
        if word == "(":
            got = either()
            if not words or words.pop(0) != ")":
                raise Refused(f"can't read the licence '{expression}'")
            return got
        if not re.match(r"[A-Za-z0-9]", word) or word in ("AND", "OR", "WITH"):
            raise Refused(f"can't read the licence '{expression}'")
        if words and words[0] == "WITH":
            word = " ".join([word] + [words.pop(0) for _ in words[:2]])
        return [word] if word in allowed else None

    got = either()
    if words:
        raise Refused(f"can't read the licence '{expression}'")
    return got


def libraries(src):
    """The packages that are linked into the program in SRC, by name and version."""
    found = {}
    for target in TARGETS:
        d = json.loads(run("cargo", "metadata", "--format-version", "1", "--locked", "--offline", "--features", "mimalloc",
                           "--filter-platform", target, cwd=src))
        package, node = ({x["id"]: x for x in y} for y in (d["packages"], d["resolve"]["nodes"]))
        todo, seen = [d["resolve"]["root"]], set()
        while todo:
            i = todo.pop()
            if i in seen or any("proc-macro" in t["kind"] for t in package[i]["targets"]):
                continue
            seen.add(i)
            todo += [x["pkg"] for x in node[i]["deps"] if any(k["kind"] is None for k in x["dep_kinds"])]
        found.update((i, package[i]) for i in seen)
    return sorted(found.values(), key=lambda p: (p["name"], p["version"]))


def read(path):
    with open(path, "rb") as f:
        data = f.read()
    try:
        text = data.decode("utf-8-sig")
    except UnicodeDecodeError:
        text = data.decode("latin-1")
    return text.replace("\r\n", "\n")


def texts(p):
    """The licence texts that the package P ships."""
    root, found = os.path.dirname(p["manifest_path"]), []
    for d, dirs, files in os.walk(root):
        dirs[:] = sorted(x for x in dirs if x not in ("tests", "docs", "target"))
        found += [os.path.join(d, f) for f in sorted(files) if NAME.match(f) or re.fullmatch("(?i)licen[sc]es", os.path.basename(d))]
    found = [f for f in found if (p["name"], os.path.relpath(f, root)) not in LEFT_OUT]
    if not found and (p["source"] or "").startswith("git+"):    # (one repository, several packages: its top folder has them)
        while not os.path.exists(os.path.join(root, ".cargo-ok")) and root != os.path.dirname(root):
            root = os.path.dirname(root)
        found = [os.path.join(root, f) for f in sorted(os.listdir(root)) if NAME.match(f)]
    return [read(f) for f in found]


def make(repo, rev):
    rev = run("git", "-C", repo, "rev-parse", "--verify", "--quiet", rev + "^{commit}").decode().strip()
    with tempfile.TemporaryDirectory() as t:
        src = os.path.join(t, "src")
        os.mkdir(src)
        run("git", "-C", repo, "archive", "-o", os.path.join(t, "src.tar"), rev)
        run("tar", "-xf", os.path.join(t, "src.tar"), "-C", src)
        rust = run("rustc", "--version", cwd=src).decode().split()[1]
        standard = os.path.join(run("rustc", "--print", "sysroot", cwd=src).decode().strip(), "share", "doc", "rust", "licenses")
        core, used, numbers, lines, bad = "", set(), {}, [], []
        for p in libraries(src):
            name, licence = p["name"], p["license"] or ""
            try:
                got = choose(licence, ALLOWED + (("MPL-2.0",) if name in MPL else ()))
            except Refused as e:
                bad.append(f"{name} {p['version']}: {e}")
                continue
            have = texts(p)
            words = [" ".join(re.findall(r"[a-z0-9]+", x.lower())) for x in have]
            lacks = [x for x in got or () if not any(WORDS[x] in w for w in words)]
            line = f"{name} {p['version']} ({licence})"
            if not got:
                bad.append(f"{name} {p['version']} has the licence '{licence}', which isn't one of ALLOWED's")
            elif lacks and lacks != [NO_TEXT.get(name)]:
                bad.append(f"{name} {p['version']} ({licence}) doesn't ship the text of {' and '.join(lacks)}, and NO_TEXT has no line for it that fits")
            if bad:
                continue
            about = []
            if lacks:
                have += [read(os.path.join(standard, NO_TEXT[name] + ".txt"))]
                about = [f"It doesn't ship the text of {NO_TEXT[name]}; the standard one stands for it. Authors: {', '.join(p['authors']) or 'not named'}. {p['repository'] or ''}"]
            if "MPL-2.0" in got:
                about += [f"Its source: https://static.crates.io/crates/{name}/{name}-{p['version']}.crate"]
            if name == "rustic_core":
                core = (p["source"] or "").partition("#")[2]
            used.update(got)
            mine = []
            for text in have:
                n = numbers.setdefault(" ".join(text.split()), (len(numbers) + 1, text))[0]
                mine += [n] if n not in mine else []
            lines += [f"{line}: {', '.join(map(str, mine))}"] + ["    " + x.strip() for x in about]
    if not core and not bad:
        bad.append("rustic_core isn't a library from git here, so its revision isn't known")
    if bad:
        raise Refused("\n".join(bad))
    order = ALLOWED + ("MPL-2.0",)
    return (f"rustic {rev}\nrustic_core {core}\nrust {rust}\nlicences: {' '.join(sorted(used, key=order.index))}\n\n"
            "The Rust libraries in rustic-bko, each with its version, its licence in its author's words, and\n"
            "the numbers of its texts below. Where there is a choice, BackOtter takes the first of these that\n"
            f"is offered: {', '.join(ALLOWED[:2])}, then the others.\n\n" + "\n".join(lines) + "\n"
            + "".join(f"{RULE}[{n}]\n\n{text.strip()}\n" for n, text in numbers.values()) + RULE)


def main():
    a = argparse.ArgumentParser(description="The licences of the Rust libraries in rustic-bko.")
    m = a.add_subparsers(dest="word", required=True).add_parser("make")
    m.add_argument("--rustic", required=True, metavar="REPO", help="the fork's git repository")
    m.add_argument("--rev", required=True, help="the commit that rustic-bko was built from")
    m.add_argument("--out", required=True, metavar="FILE")
    a = a.parse_args()
    # (Rust as the builds choose it: over ssh the PATH's is Debian's.)
    os.environ["PATH"] = os.path.expanduser("~/.cargo/bin") + os.pathsep + os.environ["PATH"]
    os.environ.setdefault("RUSTUP_TOOLCHAIN", "1.95.0")
    try:
        text = make(a.rustic, a.rev)
    except Refused as e:
        print("".join(f"licences: {x}\n" for x in str(e).splitlines()), end="", file=sys.stderr)
        return 2
    with open(a.out + ".part", "w", encoding="utf-8", newline="\n") as f:
        f.write(text)
    os.rename(a.out + ".part", a.out)
    return 0


if __name__ == "__main__":
    sys.exit(main())
