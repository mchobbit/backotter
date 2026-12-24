"""Which edits of holt/ leave bko-holt's program as it was: comments and test code.

bko-holt's CODE (keys.holt_code) is over its files' bytes, and stays so: it names a build
(HOST_ROOT/holt-bin/CODE, the image rule), and a build's bytes do move with a comment, as each
panic names the line it came from.  This module answers the question a change of CODE raises
(plan.py's holt_code_rule): did anything a release build compiles change?  unshipped() names the
changed files that hold no such change, by comparing what shipped() leaves of each.  plan.py asks
it of bko-rescue's sources too (rescue_behind).

Left out:
- comments, and doc comments outside macros (rustc makes attributes of them, which only a derive
  or an attribute macro could read: holt has no dependencies, and none of its own);
- the items a release build strips: under #[test], #[cfg(test)] or #[cfg(all(test, ...))], where
  such an item is of a kind whose end is sure (ITEM);
- the files that only such items' `mod NAME;` reach (scenarios.rs, commands/tests.rs);
- how much white space stands between two tokens (never whether there is any).

All else counts as code, and so does all this module can't be sure of:
- strings, raw strings and character literals, whole; the usage texts with them (the stick's
  scripts and BackShot1's choose options by what bko-holt's --help says);
- the inside of a macro call and of macro_rules!, doc comments and test items there too;
- cfg(any(test, ...)), cfg(not(test)), cfg!(test), cfg_attr, a test-only field or statement;
- a file that isn't Rust, that doesn't lex, or that no `mod` reaches, whole;
- every file, whole (Crate.whole says why), once holt has a dependency or a build script, reads
  source positions itself (line!, dbg!, Location: file! says the path alone) or a Rust file's text
  (include_str!), makes derives or attributes of its own, uses a nightly feature, or has a mod
  whose file isn't sure.

So one thing changes unseen: the line number in a panic's message.
"""

import bisect
import functools
import posixpath
import re

from . import sha256_hex

TOP = "holt/"

# Comments, literals and lifetimes; what is between them is code.  A quote none of these takes is bad.
LEX = re.compile(r"""//[^\n]*|/\*|(?<!\w)[bc]?r(\#*)"|"[^"\\]*(?:\\.[^"\\]*)*"
                     |'(?:\\(?:x[0-9A-Fa-f]{2}|u\{[0-9A-Fa-f_]+\}|.)|[^\\'\n])'|'\w+|["']""", re.S | re.X)
NEST = re.compile(r"/\*|\*/")
DOC = re.compile(r"///(?!/)|//!|/\*\*(?![*/])|/\*!")
BRACKET = re.compile(r"[()\[\]{}]")
CLOSES = {")": "(", "]": "[", "}": "{"}
SPACE = re.compile(r"\s+")
LIT = "\x01"                    # a literal's characters in Text.code
CALL = re.compile(r"!\s*(?:(?:r\#)?\w+\s*)?([(\[{])")           # NAME!(...), macro_rules! NAME {...}
NAME = re.compile(r"(?:r\#)?\w+\Z")
NO_MACRO = {"if", "while", "match", "return", "in", "break", "else"}            # (`if !(a || b)`)
OWN_ATTR = re.compile(r"(?<!\#)[({\[;]\s*(?:unsafe\s+)?(?:attr|derive)\s*\(")   # a macro_rules! for #[...]
ATTR = re.compile(r"#\s*(!?)\s*\[")
VIS = r"(?:pub(?:\s*\([^()]*\))?\s+)?"
ITEM = re.compile(VIS + r"""(?:
    (?P<mod>mod\s+(?:r\#)?\w+\s*[;{])
  | (?P<semi>use\s|type\s+\w+|static\s+(?:mut\s+)?\w+\s*:|const\s+\w+\s*:)
  | (?P<body>(?:(?:const|async|unsafe|extern(?:\s*\x01+)?)\s+)*fn\s+\w+|(?:unsafe\s+)?(?:impl\b|trait\s+\w+)|struct\s+\w+|enum\s+\w+)
  )""", re.X)
HEAD = re.compile(r"->|=>|[()\[\]{};<>]")
MOD = re.compile(r"mod\s+(?:r\#)?(\w+)\s*([;{])")
INCLUDE = re.compile(r"\binclude_(?:str|bytes)\b(?:\s*!\s*([(\[{]))?")
# What makes every file count, whole: a source position read, or a name for it this module doesn't follow.
# (Location: std::panic's, by its path or its caller(); a type of the crate's own may have the name.)
NEVER = re.compile(r"""\b(?:line|column|dbg|include)\s*!(?!=) | \btrack_caller\b | \bLocation\s*::\s*caller\b | \$\w+\s*!(?!=)
                       | \bpanic\s*(?:\bas\b | ::\s*(?:Location\b | \{[^;]*?\bLocation\b))
                       | \buse\s[^;]*?\b(?:line|column|dbg|include\w*)\s+as\b | \#\s*!\s*\[[^\]]*\bfeature\s*\(""", re.X)
# A file with none of these holds nothing brings() looks for, wherever comments stand: it isn't lexed.
WORTH = re.compile(r"""\bmod\b(?!\s+(?:r\#)?\w+\s*\{) | \b(?:include_str|include_bytes|macro_rules|Location|track_caller)\b
                       | \b(?:line|column|dbg|include)(?:\s|//[^\n]*\n)*(?:!(?!=)|as\b|/\*) | \bfeature\s*(?:\(|/[/*])""", re.X)


class Unsure(ValueError):
    """The text holds something this module doesn't read."""


class Text:
    """One Rust file, lexed.  code: its text at the same offsets, comments as spaces and literals
    as LIT; close: each opening bracket's closing one; macros: the insides of its macro calls and
    macro_rules!; cuts: the spans of its test items.  Raises Unsure."""

    def __init__(self, text):
        self.text = text
        if LIT in text or re.match(r"\ufeff?#!(?!\s*\[)", text):
            raise Unsure("a control character, or a #! line")
        self.lits, self.docs = [], []
        self.code = self.lex()
        self.close = self.brackets()
        self.macros = self.macro_spans()
        self.attrs()
        self.cuts = self.test_items()

    def lex(self):
        text, out, pos = self.text, [], 0
        while True:
            m = LEX.search(text, pos)
            if m is None:
                out.append(text[pos:])
                return "".join(out)
            s, e, t = m.start(), m.end(), m.group()
            out.append(text[pos:s])
            fill = LIT
            if t[:2] in ("//", "/*"):
                depth = 1 if t == "/*" else 0
                while depth:
                    n = NEST.search(text, e)
                    if n is None:
                        raise Unsure("a comment with no end")
                    depth, e = depth + (1 if n.group() == "/*" else -1), n.end()
                fill = " "
                if DOC.match(text, s):
                    self.docs.append((s, e))
            elif m.group(1) is not None:
                end = '"' + m.group(1)
                e = text.find(end, e) + len(end)
                if e < len(end):
                    raise Unsure("a raw string with no end")
            elif t in "\"'":
                raise Unsure("a quote with no end")
            elif t[-1] not in "\"'":
                fill = None         # (a lifetime or a label: code)
            if fill == LIT:
                self.lits.append((s, e))
            out.append(fill * (e - s) if fill else t)
            pos = e

    def brackets(self):
        close, stack = {}, []
        for m in BRACKET.finditer(self.code):
            c = m.group()
            if c in "([{":
                stack.append((c, m.start()))
            elif not stack or stack[-1][0] != CLOSES[c]:
                raise Unsure("brackets that don't pair")
            else:
                close[stack.pop()[1]] = m.start()
        if stack:
            raise Unsure("a bracket with no end")
        return close

    def macro_spans(self):
        """Outermost ones only, brackets included."""
        out, pos = [], 0
        while True:
            m = CALL.search(self.code, pos)
            if m is None:
                return out
            pos = m.end()
            e = self.before(m.start())
            name = NAME.search(self.code[max(0, e - 80):e])
            if name and name.group() not in NO_MACRO:
                pos = self.close[m.start(1)] + 1
                out.append((m.start(1), pos))
                if name.group() == "macro_rules" and OWN_ATTR.search(self.code, m.start(1), pos):
                    raise Unsure("an attribute or a derive of its own")

    def before(self, i):
        """Where the code before I ends: the white space and comments between left out."""
        while i and self.code[i - 1].isspace():
            i -= 1
        return i

    @staticmethod
    def within(spans, at):
        """Whether AT is inside one of SPANS (sorted, none inside another)."""
        i = bisect.bisect_right(spans, (at, float("inf"))) - 1
        return i >= 0 and at < spans[i][1]

    def attrs(self):
        """groups [[start, item, [(start, end) of each attribute's inside]]]: the outer attributes
        in a row before each item, and where it starts; inner: the ends of #![...] ones."""
        self.groups, self.inner = [], set()
        end = None
        for m in ATTR.finditer(self.code):
            if self.within(self.macros, m.start()):
                continue
            e = self.close[m.end() - 1] + 1
            if m.group(1):
                self.inner.add(e)
                continue
            if end is None or self.code[end:m.start()].strip():
                self.groups.append([m.start(), None, []])
            end = e
            rest = SPACE.match(self.code, e)
            self.groups[-1][1] = rest.end() if rest else e
            self.groups[-1][2].append((m.end(), e - 1))

    def test_items(self):
        cuts, last = [], 0
        for start, item, attrs in self.groups:
            texts = [SPACE.sub("", self.code[a:b]) for a, b in attrs]
            if start < last or not any(t in ("test", "cfg(test)") or t.startswith("cfg(all(test,") for t in texts):
                continue
            e = self.before(start)      # (an item follows an item, a statement or a block's start)
            if e and self.code[e - 1] not in "{};" and e not in self.inner:
                continue
            end = self.item_end(item)
            if end is not None:
                cuts.append((start, end))
                last = end
        return cuts

    def item_end(self, i):
        """Where the item at I ends, or None: not one of ITEM's kinds, or not sure."""
        m = ITEM.match(self.code, i)
        if m is None:
            return None
        if m.group("mod"):
            return m.end() if self.code[m.end() - 1] == ";" else self.close[m.end() - 1] + 1
        i, angle, body = m.end(), 0, bool(m.group("body"))
        while True:
            t = HEAD.search(self.code, i)
            if t is None or t.group() in (")", "]", "}"):
                return None
            c, i = t.group(), t.end()
            if c == ";" and not (body and angle):
                return i
            if c in ("(", "[", "{"):
                i = self.close[t.start()] + 1
                if c == "{" and body and not angle:         # (Foo<{ N }> is no body)
                    return i
            elif c in ("<", ">") and body:
                angle += 1 if c == "<" else -1
                if angle < 0:
                    return None

    def shipped(self):
        """The text less what a release build leaves out, white space between tokens as one space."""
        parts = [(s, e, self.text[s:e]) for s, e in self.lits]
        parts += [(s, e, self.text[s:e] + "\n") for s, e in self.docs if self.within(self.macros, s)]
        parts = [p for p in parts if not self.within(self.cuts, p[0])] + [(s, e, "") for s, e in self.cuts]
        out, pos = [" "], 0
        for s, e, text in sorted(parts) + [(len(self.code), 0, "")]:
            code = SPACE.sub(" ", self.code[pos:s])
            if code.startswith(" ") and out[-1].endswith(" "):
                code = code[1:]     # (what stood between the two is left out)
            out += [x for x in (code, text) if x]
            pos = e
        return "".join(out).strip()


def shipped(data):
    """Text.shipped() of a file's bytes; None when it isn't sure (then its bytes are what counts)."""
    try:
        return Text(data.decode("utf-8")).shipped()
    except (UnicodeDecodeError, Unsure):
        return None


# --- what a file brings in -----------------------------------------------------------------------

_BROUGHT = {}       # brings() by content: two trees share all but a few of their files


def brings(data):
    """(mods, never) of a file's bytes: mods [(NAME, its #[path] or None, whether test code)] for
    each `mod NAME;`, never what in its shipped code makes every file count, or None.  Raises
    Unsure."""
    k = sha256_hex(data)
    if k not in _BROUGHT:
        try:
            _BROUGHT[k] = _brings(data)
        except Unsure as e:
            _BROUGHT[k] = e
    if isinstance(_BROUGHT[k], Unsure):
        raise _BROUGHT[k]
    return _BROUGHT[k]


def _brings(data):
    try:
        text = data.decode("utf-8")
    except UnicodeDecodeError:
        raise Unsure("not UTF-8")
    if not WORTH.search(text):
        return [], None
    t = Text(text)
    paths = {}
    for _, item, attrs in t.groups:
        for a, b in attrs:
            if re.search(r"\bpath\s*=", t.code[a:b]):
                m = re.match(r"\s*path\s*=\s*(\x01+)\s*\Z", t.code[a:b])
                at = m and re.match(r'"([^"\\]+)"\Z', text[a + m.start(1):a + m.end(1)])
                if not at or item in paths:
                    raise Unsure("a #[path] that isn't a plain string")
                paths[item] = at.group(1)
    mods, inline = [], []
    for w in re.finditer(r"\bmod\b", t.code):
        i, test = w.start(), t.within(t.cuts, w.start())
        m = MOD.match(t.code, i)
        path = paths.pop(i - len(re.search(VIS + r"\Z", t.code[max(0, i - 200):i]).group()), None)
        if m and m.group(2) == "{" and path is None:
            inline.append((m.start(), t.close[m.end() - 1]))
        elif m and m.group(2) == ";" and not t.within(t.macros, i) and not any(s < i < e for s, e in inline):
            mods.append((m.group(1), path, test))
        elif not test:              # (else a file it would reach counts as code)
            raise Unsure("a mod whose file isn't sure")
    if paths:
        raise Unsure("a #[path] whose mod isn't there")
    ships = list(t.code)
    for s, e in t.cuts:
        ships[s:e] = " " * (e - s)
    ships = "".join(ships)
    m = NEVER.search(ships)
    never = m and SPACE.sub(" ", m.group())[:60]
    for m in INCLUDE.finditer(ships):
        arg = m.group(1) and re.match(r"\s*(\x01+)\s*,?\s*\Z", ships[m.end():t.close[m.end() - 1]])
        if not arg or re.search(r'\\|\.rs"\#*\Z', text[m.end() + arg.start(1):m.end() + arg.end(1)]):
            never = never or "the text of a Rust file, or of one that isn't sure"
    return mods, never


class Crate:
    """A crate at one tree: FILES its repo paths, READ(path) a file's bytes or None; TOP its directory,
    ALSO what it compiles in from outside that."""

    def __init__(self, files, read, top=TOP, also=()):
        self.files, self.read, self.top = {p for p in files if p.startswith(top) or p in also}, read, top
        self.ships, self.tests = set(), set()
        self._bytes, self._shipped = {}, {}

    @functools.cached_property
    def whole(self):
        """Why every file's bytes count, or None (asked first: it finds what ships)."""
        try:
            return self.manifest() or self.walk()
        except Unsure as e:
            return str(e)

    def bytes(self, path):
        """PATH's bytes; one that is no text where they can't be read."""
        if path not in self._bytes:
            b = self.read(path) if path in self.files else None
            self._bytes[path] = b"\xff" if b is None else b
        return self._bytes[path]

    def manifest(self):
        """Why Cargo.toml lets nothing be left out, or None; else roots: the crate's root files."""
        top, name = self.top, self.top[:-1]
        try:
            import tomllib          # (Python 3.11)
            toml = tomllib.loads(self.bytes(top + "Cargo.toml").decode("utf-8"))
        except (ImportError, ValueError):
            return f"{top}Cargo.toml can't be read here"
        for t in [toml] + list((toml.get("target") or {}).values()):
            for k in ("dependencies", "build-dependencies", "dev-dependencies"):
                if t.get(k):
                    return f"{top}Cargo.toml has {k}: their macros can read what a comment says"
        lib = toml.get("lib") or {}
        if re.search("proc[-_]macro", str(lib)):
            return f"{name}'s library is a macro library"
        if top + "build.rs" in self.files or (toml.get("package") or {}).get("build"):
            return f"{name} has a build script, which can read any file"
        self.roots = {top + p for p in ("src/lib.rs", "src/main.rs")}
        self.roots |= {top + x["path"] for x in [lib] + list(toml.get("bin") or ()) if x.get("path")}
        self.roots |= {p for p in self.files if re.match(re.escape(top) + r"src/bin/([^/]+|[^/]+/main)\.rs\Z", p)}
        self.roots &= self.files
        return None if self.roots else f"{name} has no crate root"

    def walk(self):
        """Follow every `mod NAME;` from the roots.  ships: the files a release build compiles,
        rather one too many (each place a mod's file could be); tests: those that test code
        reaches."""
        todo = [(p, False) for p in sorted(self.roots)]
        while todo:
            path, test = todo.pop()
            done = self.tests if test else self.ships
            if path in done:
                continue
            done.add(path)
            try:
                mods, never = brings(self.bytes(path))
            except Unsure as e:
                mods, never = [], e         # (a file test code would reach counts as code)
            if never and not test:
                raise Unsure(f"{path}: {never}")
            for mod, at, t in mods:
                found = {posixpath.normpath(posixpath.join(d, x)) for d in (posixpath.dirname(path), path[:-len(".rs")])
                         for x in ([at] if at else [f"{mod}.rs", f"{mod}/mod.rs"])} & self.files
                if not found and not (test or t):
                    raise Unsure(f"{path}: mod {mod}: no file")
                todo += [(p, test or t) for p in found]
        return None

    def kind(self, path):
        """gone, test (only test code reaches it), code, or whole (its bytes count)."""
        if path not in self.files:
            return "gone"
        return "whole" if not path.endswith(".rs") else "code" if path in self.ships else \
            "test" if path in self.tests else "whole"

    def shipped(self, path):
        if path not in self._shipped:
            self._shipped[path] = shipped(self.bytes(path))
        return self._shipped[path]


def unshipped(old, new, paths, enough=()):
    """{path: why} of the changed PATHS that hold no change of the program between the Crates
    OLD and NEW; {} when either's whole says why not.  ENOUGH: those of PATHS a change of the
    program in one of which settles it for the caller: then {}, the rest not read."""
    def same(p):
        a = old.shipped(p) if p in old.files else None
        return a is not None and a == new.shipped(p)
    if new.whole or any(new.kind(p) == "code" and not same(p) for p in enough) or old.whole:
        return {}
    out = {}
    for p in paths:
        kinds = {old.kind(p), new.kind(p)}
        if "test" in kinds and kinds <= {"test", "gone"}:
            out[p] = "test code"
        elif kinds == {"code"} and same(p):
            out[p] = "comments or test code"
    return out
