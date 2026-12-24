"""rustcode.py, what of an edit of holt/ a release build compiles, and plan.py's rule carry:same-code
over it (script audit issue 36).  The samples are what a reader of Rust gets wrong: where one is
left out of the count that shouldn't be, a wave of HoltTest2 is skipped for a program that changed.
No host."""

import os
import shutil
import sys
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(os.path.dirname(os.path.dirname(HERE)))
# (the farm these tests model, not the live table: test_plan.py says why)
os.environ.setdefault("BKO_HOSTS_JSON", os.path.join(HERE, "farm", "hosts.json"))
sys.path.insert(0, os.path.dirname(HERE))
sys.path.insert(0, os.path.join(HERE, "fixtures", "p2"))

from t2lib import keys, plan, rustcode   # noqa: E402
import world                             # noqa: E402

TOML = '[package]\nname = "bko-holt"\nversion = "0.2.4"\nedition = "2024"\n'


def shipped(text):
    return rustcode.shipped(text.encode())


# What a release build never sees, each in a place where it stands beside shipped code (@ is where).
LEFT_OUT = {
    "a line comment": "// it's (one { with \"halves\n",
    "a doc comment": "/// Bug: it's [\n",
    "a comment of slashes": "//// not a doc\n",
    "a block comment": "/* a \" { */",
    "nested block comments": "/* a /* b */ // c\n /*/ d */ \" */",
    "an empty block comment": "/**/",
    "a doc block": "/** it's { */",
    "white space": "\n\n\t  \n",
    "a test module": """#[cfg(test)]
mod tests {
    use super::*;
    const S: &str = r##"}"#  // "}"##;
    const Q: [char; 5] = ['"', '\\'', '\\\\', '{', '\\u{7d}'];
    const B: &[u8] = b"}\\"}\\\\"; // }
    fn f<'a>(x: &'a str) -> u8 { b'}' + b'\\'' + x.len() as u8 }
    #[test]
    fn g() { 'l: loop { break 'l; } assert!("}" != "{\\
        }"); }
}
""",
    "a test": "#[test]\nfn it_holds() { assert_eq!(1, 1, \"{}\", '}'); }\n",
    "an ignored test": "#[ignore = \"why; { not\"] // now\n#[test]\n#[should_panic(expected = \"]\")]\nfn slow() -> Result<(), ()> { Ok(()) }\n",
    "a test-only use": "#[cfg(test)]\npub(crate) use self::a::{b, c as d};\n",
    "a test-only constant": "#[cfg(test)] const N: [u8; 2] = { let a = 1; [a, 2] };\n",
    "a test-only static": "#[cfg( test )] static mut S: Vec<u8> = Vec::new();\n",
    "a test-only type": "#[cfg(test)] type T<const N: usize> = [u8; N];\n",
    "a test-only struct": "#[derive(Debug)] #[cfg(test)] pub struct P(u8, [u8; 3]);\n",
    "a test-only enum": "#[cfg(test)] enum E<T> where T: Fn(u8) -> Vec<Vec<u8>> { A(T), B { x: u8 } }\n",
    "a test-only impl": "#[cfg(test)] impl<T: Iterator<Item = u8>> X<T> for Y<{ 1 }> where T: Z<1> { fn f() {} }\n",
    "a test-only trait": "#[cfg(test)] unsafe trait T { fn f(); const C: u8; }\n",
    "a test-only function": "#[cfg(test)] pub(in crate::a) const unsafe extern \"C\" fn f<const N: usize>(x: [u8; N])"
                            " -> Y<{ N + 1 }> where [(); { N }]: Sized { loop { } }\n",
    "test and more": "#[cfg(all(test, target_os = \"linux\"))] mod on_linux { fn f() { } }\n",
    "a test-only module's name": "#[cfg(test)] #[path = \"x/y.rs\"] mod y;\n",
}
# The shipped code around it: at the top, in an impl, in a function.
AROUND = ("use a::b;\n@pub fn f() { g(\"x\") }\n", "impl X {\n    @fn f(&self) -> char { '\"' }\n}\n",
          "fn f() -> u8 {\n    let x = 1;\n    @let y = x;\n    y\n}\n")

# (old, new): the program changed, or may have.
COUNTS = {
    "a string like a comment": ('let a = "x // a";', 'let a = "x // b";'),
    "a string like a block comment": ('let a = "/* a */";', 'let a = "/* b */";'),
    "a comment's start in a string": ('let a = "/*"; f(); let b = "*/";', 'let a = "/*"; g(); let b = "*/";'),
    "a line of a string": ('let a = "x\n// a\n";', 'let a = "x\n// b\n";'),
    "after an escaped quote": ('let a = "\\"// a";', 'let a = "\\"// b";'),
    "after an escaped backslash": ('let a = "\\\\"; f();', 'let a = "\\\\"; g();'),
    "a raw string": ('let a = r#"" // a"#;', 'let a = r#"" // b"#;'),
    "a raw string's backslash": ('let a = r"\\"; f(); // "', 'let a = r"\\"; g(); // "'),
    "a raw byte string": ('let a = br##"/* "# a"##;', 'let a = br##"/* "# b"##;'),
    "a raw C string": ('let a = cr#"// a"#;', 'let a = cr#"// b"#;'),
    "white space in a string": ('let a = "x  y";', 'let a = "x y";'),
    "the space at a string's end": ('f("x ", y);', 'f("x", y);'),
    "a quote as a character": ("let a = '\"'; f(); // \"", "let a = '\"'; g(); // \""),
    "a quote as a byte": ("let a = b'\\''; f(); // '", "let a = b'\\''; g(); // '"),
    "a slash as a character": ("let a = ['/', '/']; f();", "let a = ['/', '/']; g();"),
    "a lifetime": ("fn f<'a>(x: &'a u8, y: &u8) {}", "fn f<'a>(x: &u8, y: &'a u8) {}"),
    "a label before a character": ("'a: loop { f('a'); break 'a }", "'a: loop { f('b'); break 'a }"),
    "code between comments": ("/* a */ f(); /* b */", "/* a */ g(); /* b */"),
    "code after nested comments": ("/* /* */ */ f();", "/* /* */ */ g();"),
    "code after a comment that opens with */": ("/*/ a */ f();", "/*/ a */ g();"),
    "a comment that parts two words": ("a/**/b", "ab"),
    "a space that parts two operators": ("a & & b", "a && b"),
    "code commented out": ("f(); g();", "f(); // g();"),
    "a doc comment in a macro call": ("m! { /// a\n struct X; }", "m! { /// b\n struct X; }"),
    "a doc comment in macro_rules!": ("macro_rules! m { () => { /** a */ fn f() {} } }",
                                      "macro_rules! m { () => { /** b */ fn f() {} } }"),
    "a doc comment in a raw-named macro": ("macro_rules! r#m { () => { /// a\n fn f() {} } }",
                                           "macro_rules! r#m { () => { /// b\n fn f() {} } }"),
    "a doc comment in a macro named by a keyword": ("r#if! { /// a\n x }", "r#if! { /// b\n x }"),
    "a test in a macro call": ("m! { #[test] fn f() { a() } }", "m! { #[test] fn f() { b() } }"),
    "a test module in macro_rules!": ("macro_rules! m { () => { #[cfg(test)] mod t { a!(); } } }",
                                      "macro_rules! m { () => { #[cfg(test)] mod t { b!(); } } }"),
    "any(test, ...)": ("#[cfg(any(test, unix))] fn f() { a() }", "#[cfg(any(test, unix))] fn f() { b() }"),
    "any(...) in all(...)": ("#[cfg(all(any(test, unix)))] fn f() { a() }", "#[cfg(all(any(test, unix)))] fn f() { b() }"),
    "not(test)": ("#[cfg(not(test))] fn f() { a() }", "#[cfg(not(test))] fn f() { b() }"),
    "not(all(test, ...))": ("#[cfg(not(all(test, unix)))] fn f() { a() }", "#[cfg(not(all(test, unix)))] fn f() { b() }"),
    "a feature named test": ('#[cfg(feature = "test")] fn f() { a() }', '#[cfg(feature = "test")] fn f() { b() }'),
    "cfg_attr": ("#[cfg_attr(test, inline)] fn f() { a() }", "#[cfg_attr(test, inline)] fn f() { b() }"),
    "another attribute of that name": ("#[a::test] fn f() { a() }", "#[a::test] fn f() { b() }"),
    "cfg!(test)": ("let a = if cfg!(test) { 1 } else { 2 };", "let a = if cfg!(test) { 1 } else { 3 };"),
    "a test-only attribute gone": ("#[cfg(test)] fn f() {}", "fn f() {}"),
    "a test-only field": ("struct S { #[cfg(test)] a: u8, b: u8 }", "struct S { #[cfg(test)] a: u8, b: u16 }"),
    "a field after a test-only one": ("S { #[cfg(test)] a: 1, b: 2 }", "S { #[cfg(test)] a: 1, b: 3 }"),
    "a test-only block": ("fn f() { #[cfg(test)] { a() } b() }", "fn f() { #[cfg(test)] { a() } c() }"),
    "a test-only statement": ("fn f() { #[cfg(test)] let a = 1; b() }", "fn f() { #[cfg(test)] let a = 1; c() }"),
    "a test-only arm": ("match x { #[cfg(test)] A => a(), B => b() }", "match x { #[cfg(test)] A => a(), B => c() }"),
    "a test-only constant parameter": ("struct S<#[cfg(test)] const N: u8, T> { a: T } const A: u8 = 1;",
                                       "struct S<#[cfg(test)] const N: u8, T> { a: T } const A: u8 = 2;"),
    "a test-only parameter": ("fn f(#[cfg(test)] a: u8, b: u8) {}", "fn f(#[cfg(test)] a: u8, b: u16) {}"),
    "code after a test module": ("#[cfg(test)] mod t { } fn f() { a() }", "#[cfg(test)] mod t { } fn f() { b() }"),
    "code after a test-only constant": ("#[cfg(test)] const A: u8 = { 1; 2 }; const B: u8 = 1;",
                                        "#[cfg(test)] const A: u8 = { 1; 2 }; const B: u8 = 2;"),
    "code after a tuple struct": ("#[cfg(test)] struct A(u8); struct B { a: u8 }", "#[cfg(test)] struct A(u8); struct B { a: u16 }"),
    "code after a block in a type": ("#[cfg(test)] fn a() -> A<{ 1 }> { } fn f() { a() }",
                                     "#[cfg(test)] fn a() -> A<{ 1 }> { } fn f() { b() }"),
    "code after a shift in a type": ("#[cfg(test)] fn a(x: [u8; 1 << 3]) -> A<B<C>> { } fn f() { a() }",
                                     "#[cfg(test)] fn a(x: [u8; 1 << 3]) -> A<B<C>> { } fn f() { b() }"),
    "code after a function without a body": ("trait T { #[cfg(test)] fn a(); fn f() { a() } }", "trait T { #[cfg(test)] fn a(); fn f() { b() } }"),
    "code after a test-only macro": ("#[cfg(test)] macro_rules! m { () => {} } fn f() { a() }",
                                     "#[cfg(test)] macro_rules! m { () => {} } fn f() { b() }"),
    "a string like a test": ('let a = "#[cfg(test)] mod t {"; f();', 'let a = "#[cfg(test)] mod t {"; g();'),
    "an attribute's text": ('#[deprecated(note = "a")] fn f() {}', '#[deprecated(note = "b")] fn f() {}'),
    "a trailing comma": ("f(a, b)", "f(\n    a,\n    b,\n)"),
}
BAD = {
    "a comment with no end": "fn f() {} /* a /* b */", "a string with no end": 'let a = "x;', "a raw string with no end": 'r#"a"',
    "a character with no end": "let a = '", "a character of two": "let a = 'ab';", "a bracket with no end": "fn f() {",
    "brackets that cross": "f([)]", "a closing one alone": "}", "a #! line": "#!/usr/bin/env x\nfn f() {}\n", "a control character": "a \x01 b",
}


class Reader(unittest.TestCase):
    def test_comments_and_test_items_are_left_out(self):
        for around in AROUND:
            want = shipped(around.replace("@", ""))
            self.assertIsNotNone(want)
            for what, text in LEFT_OUT.items():
                with self.subTest(what, around=around):
                    self.assertEqual(shipped(around.replace("@", text)), want)

    def test_all_else_counts(self):
        for what, (old, new) in COUNTS.items():
            with self.subTest(what):
                self.assertIsNotNone(shipped(old))
                self.assertNotEqual(shipped(old), shipped(new))

    def test_what_cannot_be_read_is_not_guessed(self):
        for what, text in BAD.items():
            with self.subTest(what):
                self.assertIsNone(shipped(text))
        self.assertIsNone(rustcode.shipped(b"// caf\xe9\n"))

    def test_the_view_reads_as_the_file_does(self):
        """What is left is Rust still, with the same tokens: its own view is itself."""
        for text in [a.replace("@", t) for a in AROUND for t in LEFT_OUT.values()] + [x for p in COUNTS.values() for x in p]:
            with self.subTest(text):
                self.assertEqual(shipped(shipped(text)), shipped(text))


def crate(files, toml=TOML):
    data = {"holt/Cargo.toml": toml, "holt/LICENSE": "GPL\n", **{"holt/" + p: t for p, t in files.items()}}
    return rustcode.Crate(sorted(data), lambda p: data[p].encode())


BASE = {
    "src/lib.rs": "pub mod a;\nmod b { fn f() {} }\n#[cfg(test)]\nmod scenarios;\n"
                  "#[cfg(test)] #[path = \"../tests/common/skip.rs\"] pub(crate) mod skip;\n#[path = \"odd.rs\"]\npub(crate) mod even;\n",
    "src/a.rs": "mod sub;\n#[cfg(test)]\nmod tests;\nconst W: &str = include_str!(\"words.txt\");\n",
    "src/a/sub/mod.rs": "mod deep;\n", "src/a/sub/deep.rs": "fn f() {}\n", "src/a/tests.rs": "use super::*;\n",
    "src/words.txt": "a\nb\n", "src/odd.rs": "mod even_deeper;\n", "src/even_deeper.rs": "fn f() {}\n",
    "src/scenarios.rs": "mod debian;\nmod a;\nconst T: &str = include_str!(\"scenarios/debian.rs\");\nfn f() { dbg!(line!()); }\n",
    "src/scenarios/debian.rs": "mod luks;\n", "src/scenarios/debian/luks.rs": "", "src/scenarios/a.rs": "",
    "src/lost.rs": "", "src/main.rs": "use bko_holt::a;\nfn main() {}\n", "src/bin/words.rs": "fn main() {}\n",
    "tests/common/skip.rs": "",
}


class Files(unittest.TestCase):
    def test_only_what_test_code_alone_reaches_is_test_code(self):
        c = crate(BASE)
        self.assertIsNone(c.whole)
        kinds = {p: c.kind("holt/" + p) for p in BASE}
        self.assertEqual({p for p, k in kinds.items() if k == "test"},
                         {"src/a/tests.rs", "src/scenarios.rs", "src/scenarios/debian.rs", "src/scenarios/debian/luks.rs",
                          "src/scenarios/a.rs", "tests/common/skip.rs"})
        # what isn't Rust and what nothing names: their bytes count
        self.assertEqual({p for p, k in kinds.items() if k == "whole"}, {"src/words.txt", "src/lost.rs"})
        self.assertEqual((c.kind("holt/LICENSE"), c.kind("holt/Cargo.toml"), c.kind("holt/src/none.rs")), ("whole", "whole", "gone"))
        # a file that test code and shipped code name is shipped
        c = crate({**BASE, "src/lib.rs": BASE["src/lib.rs"] + "#[path = \"scenarios/debian.rs\"] mod d;\n"})
        self.assertIsNone(c.whole)
        self.assertEqual([c.kind("holt/src/scenarios/" + p) for p in ("debian.rs", "debian/luks.rs", "a.rs")], ["code", "code", "test"])

    def test_what_makes_every_file_count(self):
        self.assertIsNone(crate({"src/lib.rs": "mod a;\n", "src/a.rs": ""}).whole)
        for what, toml in {
                "a dependency": TOML + "[dependencies]\nserde = \"1\"\n", "a test's": TOML + "[dev-dependencies]\nx = \"1\"\n",
                "a build script's": TOML + "[build-dependencies]\nx = \"1\"\n",
                "a platform's": TOML + "[target.'cfg(unix)'.dependencies]\nlibc = \"1\"\n",
                "a build script": TOML + "build = \"make.rs\"\n", "a macro library": TOML + "[lib]\nproc-macro = true\n",
                "a bad Cargo.toml": "[package\n"}.items():
            with self.subTest(what):
                self.assertTrue(crate({"src/lib.rs": ""}, toml).whole)
        self.assertTrue(crate({"src/lib.rs": "", "build.rs": "fn main() {}\n"}).whole)
        self.assertTrue(crate({"src/other.rs": ""}).whole)
        for text in ('fn f() { p(line!()) }', 'fn f() { p(column ! ()) }', 'fn f() { dbg!(1); }', 'fn f() { m!(std::line!()) }',
                     'fn f() { p(line/* x */!()) }', 'fn f() { p(line // x\n // y\n !()) }', 'use std::{line as l};', 'use std::panic::Location;', '#[track_caller] fn f() {}',
                     'use std::{fmt, panic::{self, Location}};', 'fn f() { p(std::panic::Location::caller()) }', 'use std::panic as p; use p::Location as L;',
                     'use x::*; fn f() { p(Location :: caller()) }',
                     '#![feature(macro_attr)]', 'include!("a.rs");', 'macro_rules! m { ($n:ident) => { $n!() } }',
                     'macro_rules! m { derive() ($($t:tt)*) => {} }', 'macro_rules! m { () => {}; attr(x) ($($t:tt)*) => {} }',
                     'mod gone;', 'mod /* x */ gone;', 'm! { mod a; }', 'macro_rules! m { ($n:ident) => { mod $n; } }',
                     'mod b { mod a; }', '#[path = "x"] mod b { mod a; }', '#[path = "a\\u{2e}rs"] mod a;',
                     '#[path = "a.rs"] unsafe mod a;', '#[cfg_attr(unix, path = "a.rs")] mod a;', 'const A: &str = include_str!("a.rs");',
                     'm!(include_bytes!(r#"a.rs"#));', 'const A: &str = include_str!("a\\u{2e}rs");',
                     'const A: &str = include_str!(concat!("a", ".rs"));', 'use std::include_bytes as i;', 'mod a; /*'):
            for name in ("lib.rs", "main.rs"):
                with self.subTest(text, file=name):
                    files = {"src/lib.rs": "mod a;\n", "src/a.rs": "mod b;\n", "src/a/b.rs": ""}
                    self.assertTrue(crate({**files, "src/" + name: text}).whole)
                    # test code may do as it likes
                    self.assertIsNone(crate({**files, "src/main.rs": "#[cfg(test)] mod t;\n", "src/t.rs": text}).whole)

    def test_what_only_looks_like_it(self):
        for text in ("fn f() { if line != 3 { g(line as usize) } }", "fn feature(line: u8) { column(line); }", "// line!() Location\n",
                     'const A: &str = "include!(x) dbg!() mod x;";', "#[cfg(test)] mod t { fn f() { dbg!(1); include!(\"x\"); } }",
                     "use std::panic; use x::Location; enum Step { Location } fn f() -> Step { Step::Location }",
                     "#[derive(Debug)] struct S; macro_rules! m { () => { #[derive(Debug)] struct T; } }", "mod t { fn include() {} }"):
            with self.subTest(text):
                self.assertIsNone(crate({"src/lib.rs": text}).whole)

    def test_the_files_an_edit_leaves_as_they_were(self):
        old = crate(BASE)
        edits = {
            "src/a.rs": "// new\n" + BASE["src/a.rs"], "src/a/tests.rs": "fn g() {}\n", "src/scenarios/debian.rs": None,
            "src/scenarios/new.rs": "", "src/scenarios.rs": BASE["src/scenarios.rs"] + "mod new;\n",
            "src/words.txt": "a\n", "src/lost.rs": "// changed\n", "src/odd.rs": "mod even_deeper; fn f() {}\n",
            "src/main.rs": "use bko_holt::a;\n#[cfg(test)]\nmod tests { }\nfn main() {}\n", "src/even_deeper.rs": "fn f() {} /*"}
        new = crate({p: t for p, t in {**BASE, **edits}.items() if t is not None})
        paths = ["holt/" + p for p in edits] + ["holt/Cargo.toml"]
        self.assertEqual({p[len("holt/src/"):]: w for p, w in rustcode.unshipped(old, new, paths).items()},
                         {"a.rs": "comments or test code", "main.rs": "comments or test code", "a/tests.rs": "test code",
                          "scenarios.rs": "test code", "scenarios/debian.rs": "test code", "scenarios/new.rs": "test code"})
        # a change that settles it for the caller ends it, whichever file it is in, a new one too
        for p in ("src/odd.rs", "src/more.rs"):
            seen = crate({**{p: t for p, t in {**BASE, **edits}.items() if t is not None},
                          "src/main.rs": "mod more;\nfn main() {}\n", "src/more.rs": "fn f() {}\n"})
            self.assertEqual(rustcode.unshipped(old, seen, paths, ["holt/" + p]), {})
        self.assertEqual(len(rustcode.unshipped(old, new, paths, ["holt/src/a.rs", "holt/src/scenarios.rs"])), 6)
        # a test file that becomes shipped counts, and so does the file that names it
        new = crate({**BASE, "src/a.rs": BASE["src/a.rs"].replace("#[cfg(test)]\n", ""), "src/a/tests.rs": "// new\n"})
        self.assertIsNone(new.whole)
        self.assertEqual(rustcode.unshipped(old, new, ["holt/src/a.rs", "holt/src/a/tests.rs"]), {})
        # two files that can't be read say nothing of each other
        odd = [crate({**BASE, "src/even_deeper.rs": t}) for t in ("fn f() {} /*", "fn g() {} /*")]
        self.assertEqual((odd[0].whole, rustcode.unshipped(*odd, ["holt/src/even_deeper.rs"])), (None, {}))
        # and nothing is left out once either side has code that sees all of it
        for files in (BASE, {**BASE, "src/a/tests.rs": "fn g() {}\n"}):
            seen = crate({**files, "src/bin/words.rs": "fn main() { p(line!()) }\n"})
            self.assertEqual(seen.whole, "holt/src/bin/words.rs: line!")
            self.assertEqual((seen.kind("holt/src/a.rs"), seen.kind("holt/src/a/tests.rs")), ("code", "test"))
            self.assertEqual((rustcode.unshipped(old, seen, paths), rustcode.unshipped(seen, old, paths)), ({}, {}))
        gone = rustcode.Crate(["holt/Cargo.toml", "holt/src/lib.rs"], lambda p: TOML.encode() if p.endswith("toml") else None)
        self.assertEqual(gone.whole, "holt/src/lib.rs: not UTF-8")

    def test_holt_as_it_is(self):
        src = keys.TreeSource(REPO, scope=("holt",))
        c = rustcode.Crate(src.files(), src.read)
        self.assertIsNone(c.whole, "from now on every edit of holt/ re-runs HoltTest2, a comment too")
        rs = [p for p in keys.holt_code_paths(src.files()) if p.endswith(".rs")]
        self.assertEqual([p for p in rs if c.kind(p) == "whole"], [])
        self.assertEqual({p: c.kind(p) for p in ("holt/src/main.rs", "holt/src/bin/bko-recovery-words.rs", "holt/src/load/commands.rs",
                                                 "holt/src/load/commands/tests.rs", "holt/src/scenarios.rs", "holt/src/testutil.rs")},
                         {"holt/src/main.rs": "code", "holt/src/bin/bko-recovery-words.rs": "code", "holt/src/load/commands.rs": "code",
                          "holt/src/load/commands/tests.rs": "test", "holt/src/scenarios.rs": "test", "holt/src/testutil.rs": "code"})
        for p in rs:
            if c.kind(p) == "code":
                self.assertIsNotNone(c.shipped(p), p)

    def test_rescue_as_it_is(self):
        """bko-rescue's sources, as plan.py's rescue_behind reads them."""
        src = keys.TreeSource(REPO, scope=keys.RESCUE_SCOPE)
        c = rustcode.Crate(src.files(), src.read, "rescue/", keys.RESCUE_SCOPE[1:])
        self.assertIsNone(c.whole, "from now on every edit of rescue/ counts as a change of bko-rescue, a test's too")
        rs = [p for p in keys.rescue_code_paths(src.files()) if p.endswith(".rs")]
        self.assertEqual([p for p in rs if c.kind(p) == "whole"], [])
        self.assertEqual({p: c.kind(p) for p in ("rescue/src/main.rs", "holt/src/json.rs", "rescue/src/testkit.rs", "rescue/src/app/tests.rs",
                                                 "rescue/src/app/tests/pipe.rs", "rescue/src/pipe/tests.rs", "rescue/src/bip39-english.txt")},
                         {"rescue/src/main.rs": "code", "holt/src/json.rs": "code", "rescue/src/testkit.rs": "code",
                          "rescue/src/app/tests.rs": "test", "rescue/src/app/tests/pipe.rs": "test", "rescue/src/pipe/tests.rs": "test",
                          "rescue/src/bip39-english.txt": "whole"})


HOLT = "HoltTest2 plan"
MAIN, EXEC, JSONOUT, COMMANDS, TESTS = ("holt/src/" + p for p in (
    "main.rs", "load/exec.rs", "load/jsonout.rs", "load/commands.rs", "load/commands/tests.rs"))


class Rule(unittest.TestCase):
    """plan.py's holt_code_rule, over the synthetic world of tests/fixtures/p2/world.py."""

    @classmethod
    def setUpClass(cls):
        cls.tmp = tempfile.mkdtemp(prefix="t2-rustcode-")
        cls.w = world.World(cls.tmp)
        for p, t in {MAIN: "mod load;\nfn main() {}\n", "holt/src/load.rs": "mod exec;\nmod commands;\nmod jsonout;\n",
                     EXEC: "fn exec() { a() }\n", JSONOUT: "fn event() { a() }\n",
                     COMMANDS: "fn plan() { a() }\n#[cfg(test)]\nmod tests;\n", TESTS: "#[test]\nfn t() {}\n"}.items():
            cls.w.edit(p, t)
        cls.w.edit("holt/README.md", "holt\n", commit=True)
        cls.base = cls.w.head()
        cls.rows = cls.w.seed(cls.w.plan(HOLT))
        cls.gate = cls.w.seed(cls.w.plan("GateTest2 plan"))

    @classmethod
    def tearDownClass(cls):
        shutil.rmtree(cls.tmp, ignore_errors=True)

    def tearDown(self):
        self.w.reset(self.base)

    def change(self, path, old, new, commit=True):
        text = self.w.read(path)
        self.assertIn(old, text)
        self.w.edit(path, text.replace(old, new), commit=commit)

    def rules(self, rows=None):
        """{(status, rule)} of the plain cells, and the plan."""
        p = self.w.plan(HOLT, self.rows if rows is None else rows)
        return {(c.status, c.rule) for c in p.cells if c.cell.startswith("holt:") and "+" not in c.cell}, p

    def bump(self):
        for f in ("holt/Cargo.toml", "holt/Cargo.lock"):
            self.change(f, "0.2.4", "0.2.5", commit=f.endswith("lock"))

    def test_comments_and_test_code_carry_every_cell(self):
        self.change(EXEC, "fn exec", "// what it does\nfn exec")
        self.change(TESTS, "fn t() {}", "fn t() { assert!(true); }")
        got, p = self.rules()
        self.assertEqual(got, {("carried", "carry:same-code")})
        self.assertEqual(p.due(), [])
        pc = p.cell("holt:debian13")
        self.assertEqual(pc.reasons, [f"holt: comments and test code only ({TESTS}, {EXEC})"])
        self.assertEqual(pc.via, next(r["id"] for r in self.rows if r["cell"] == "holt:debian13"))
        # CODE itself moved, and names the build a run would make
        was = next(r for r in self.rows if r["cell"] == "holt:debian13")["inputs"]["bin"]["linux/bko-holt"]
        self.assertNotEqual(pc.res["chopin"].inputs["bin"]["linux/bko-holt"], was)
        # beside a release bump, still carried, though not as version-only (which the image rule takes)
        self.bump()
        got, p = self.rules()
        self.assertEqual(got, {("carried", "carry:same-code")})
        self.assertIn("and version lines", p.cell("holt:debian13").reasons[0])

    def test_an_uncommitted_edit_too(self):
        self.change(EXEC, "fn exec", "// what it does\nfn exec", commit=False)
        self.assertEqual(self.rules()[0], {("carried", "carry:same-code")})
        self.change(EXEC, "a()", "b()", commit=False)
        self.assertEqual(self.rules()[0], {("due", "holt:code")})

    def test_a_change_of_the_program_is_due(self):
        load = "holt/src/load.rs"
        self.change(load, "mod exec;", "mod exec;\nfn more() {}")
        self.change(TESTS, "fn t() {}", "fn t() { assert!(true); }")
        got, p = self.rules()
        self.assertEqual(got, {("due", "holt:code")})
        self.assertEqual(p.cell("holt:debian13").reasons, [f"holt code changed: {load}, {TESTS}"])
        # (a protocol file of the +json cells among them: every file is read, and the test code not named)
        self.change(EXEC, "a()", "b()")
        got, p = self.rules()
        self.assertEqual(got, {("due", "holt:code")})
        self.assertEqual(p.cell("holt:debian13").reasons, [f"holt code changed: {load}, {EXEC}"])

    def test_comments_beside_a_plan_visible_change_leave_it_plan_visible(self):
        """(A comment in exec.rs made it a change of code no plan shows: every cell.)"""
        self.change(COMMANDS, "a()", "b()")
        self.change(EXEC, "fn exec", "// what it does\nfn exec")
        g = self.w.plan("GateTest2 plan", self.gate)
        gh = self.w.row(g.cell("gate:holt"), "chopin", plan_=g, extra={"plan_diff": {
            "v": 1, "corpus": 45, "invariants": {}, "differ": {"mint22": {"stages": ["format"], "lines_changed": 2}}}})
        got, p = self.rules(self.rows + self.gate + [gh])
        self.assertEqual(got, {("due", "holt:plan-diff"), ("carried", "carry:plan-diff")})
        self.assertEqual([c.cell for c in p.due() if "+" not in c.cell], ["holt:mint22"])

    def test_a_rescue_cell_is_due_by_the_program(self):
        """A comment alone carries it, as a plain cell."""
        self.change(JSONOUT, "fn event", "// what it says\nfn event")
        self.assertEqual(self.rules()[1].cell("holt:debian13+rescue").rule, "carry:same-code")
        self.change(EXEC, "a()", "b()")
        self.assertEqual(self.rules()[1].cell("holt:debian13+rescue").rule, "holt:pair")

    def test_a_json_cell_too(self):
        """(holt.json.protocol: exec.rs too)"""
        self.change("holt/src/load.rs", "mod exec;", "mod exec;\nfn more() {}")
        self.change(EXEC, "fn exec", "// what it does\nfn exec")
        got, p = self.rules()
        self.assertEqual((got, p.cell("holt:freebsd15-geli+json").status), ({("due", "holt:code")}, "soft-stale"))
        self.change(EXEC, "a()", "b()")
        p = self.rules()[1]
        self.assertEqual([p.cell(f"holt:{c}").rule for c in ("freebsd15-geli+json", "debian13-stack+json")], ["holt:protocol"] * 2)

    def test_where_nothing_can_be_left_out_the_plan_says_why(self):
        self.w.edit("holt/Cargo.toml", self.w.read("holt/Cargo.toml") + "\n[dependencies]\nserde = \"1\"\n", commit=True)
        rows = self.w.seed(self.w.plan(HOLT))
        self.change(EXEC, "fn exec", "// what it does\nfn exec")
        got, p = self.rules(rows)
        self.assertEqual(got, {("due", "holt:code")})
        self.assertIn("comments and tests count too: holt/Cargo.toml has dependencies", p.cell("holt:debian13").reasons[0])


if __name__ == "__main__":
    unittest.main()
