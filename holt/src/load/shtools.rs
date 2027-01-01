//! The programs a step's `sh -c` text runs, for the plan's tool check
//! (plan.rs `missing_tools`): one that isn't installed showed only when its
//! step ran, once the disks were erased (audit A-MAJ-14).
//!
//! The text itself is read (`Reader`), so no step lists what it runs.  A
//! command in it must be one of `BUILTINS` or `TOOLS`, bko-holt, the
//! archiver or a function of its own: a debug build (every test) stops at a
//! step with any other (`assert_declared`).  So a new tool gets its name in
//! `TOOLS`, and a step that does without one says so (`Cmd::may_lack`).

use super::commands::Cmd;

/// What load's shells have themselves (dash, bash, ash, the BSDs' and
/// illumos's sh).
#[cfg(debug_assertions)]
const BUILTINS: &[&str] = &[
    ".", ":", "[", "break", "cd", "command", "continue", "echo", "exit", "false", "printf", "pwd",
    "read", "return", "set", "shift", "test", "trap", "true", "umask",
];

/// The programs load's scripts run on this system.
pub(crate) const TOOLS: &[&str] = &[
    "/usr/gnu/bin/stat",
    "/usr/gnu/bin/touch",
    "awk",
    "basename",
    "bioctl",
    "blkid",
    "blockdev",
    "btrfs",
    "cat",
    "chflags",
    "chmod",
    "chroot",
    "cmp",
    "comm",
    "cp",
    "cryptsetup",
    "cut",
    "dd",
    "dirname",
    "disklabel",
    "diskinfo",
    "dkctl",
    "dmsetup",
    "efibootmgr",
    "fdisk",
    "find",
    "findmnt",
    "flock",
    "fstat",
    "fsync",
    "geli",
    "gpart",
    "grep",
    "grub-bios-setup",
    "gzip",
    "head",
    "installboot",
    "kldload",
    "ln",
    "ls",
    "lvchange",
    "lvcreate",
    "lvresize",
    "lvs",
    "mdadm",
    "mkdir",
    "mktemp",
    "modprobe",
    "mount",
    "mountpoint",
    "mv",
    "nsenter",
    "od",
    "pvs",
    "readlink",
    "realpath",
    "redoxfs",
    "rm",
    "rmdir",
    "sed",
    "sfdisk",
    "sh",
    "sha256sum",
    "sleep",
    "sort",
    "stat",
    "stty",
    "sync",
    "sysctl",
    "tail",
    "touch",
    "tr",
    "truncate",
    "udevadm",
    "umount",
    "vgcfgrestore",
    "vgchange",
    "vgs",
    "wc",
    "zfs",
    "zpool",
    "zdb",
];

/// The other words in a command's place: the restored system's ld.so
/// (transactional.rs), and bko-holt as the key steps and the btrfs snapshots'
/// call it; and the command that a function was given (other/flags.rs).
#[cfg(debug_assertions)]
const VARIABLES: &[&str] = &["$l", "\"$l\"", "\"${BKO_HOLT:-bko-holt}\"", "\"$holt\"", "\"${@}\""];

/// A script's own arguments, as a command of it.
const ARGS: &str = "\"$@\"";

/// What stands before the command that a script runs as its `"$@"`, once it has
/// taken its own arguments off, and this with them.
pub(crate) const RUN: &str = "--run";

/// The tools C's scripts can't do without, each once.
pub(crate) fn needed(c: &Cmd) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for p in programs(c) {
        let name = p.as_str();
        if TOOLS.contains(&name) && !c.may_lack.contains(&name) && !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

/// Stops at a step whose script runs what `TOOLS` doesn't name.
#[cfg(debug_assertions)]
pub(crate) fn assert_declared(c: &Cmd, archiver: &str) {
    // autorewritten
    let exe = std::env::current_exe().unwrap_or_default();
    let declared = |p: &str| {
        [BUILTINS, TOOLS, VARIABLES].iter().any(|k| k.contains(&p))
            || p == archiver
            || exe == std::path::Path::new(p)
    };
    for p in programs(c) {
        assert!(
            declared(&p),
            "`{p}` in a step's script: name it in load/shtools.rs TOOLS, so that a plan says when it isn't installed: {:?}",
            c.argv
        );
    }
}

/// The commands of the scripts C gives a shell on this system, in the order
/// they stand there, and not C's own program.  A script too long for an
/// argument is the step's that writes it (`Cmd::sh`).
fn programs(c: &Cmd) -> Vec<String> {
    match c.written_script() {
        Some(script) => in_script(script, &[]),
        None => in_argv(&c.argv),
    }
}

/// The commands of the script ARGV gives a shell, itself or behind its own
/// program (`unshare ... sh -c TEXT`).  What stands behind a `chroot` runs in
/// the restored system, so it isn't looked at.
fn in_argv(argv: &[String]) -> Vec<String> {
    // autorewritten
    let here = argv.split(|a| a == "chroot").next().unwrap_or_default();
    let shell = here.windows(2).position(|w| {
        matches!(w[1].as_str(), "-c" | "-ec") && matches!(w[0].as_str(), "sh" | "bash" | "/bin/sh")
    });
    let Some(at) = shell else {
        return Vec::new();
    };
    let script = argv.get(at + 2).map_or("", String::as_str);
    // Its arguments begin behind its `$0`.
    in_script(script, argv.get(at + 4..).unwrap_or_default())
}

/// The commands of SCRIPT, and those of the command it runs as its `"$@"`,
/// which is in ARGS.
fn in_script(script: &str, args: &[String]) -> Vec<String> {
    // autorewritten
    let mut r = Reader::default();
    r.read(script);
    let mut out = Vec::new();
    for w in r.words {
        if w == ARGS {
            let run = run_by(args);
            out.extend(run.first().cloned());
            out.extend(in_argv(run));
        } else if !r.functions.contains(&w) {
            out.push(w);
        }
    }
    out
}

/// The command a script runs as its `"$@"`, out of its ARGS.  What stands
/// before it (a disk, the target) the script takes off first: `RUN` says
/// where it begins, and without one only a `chroot` has anything before it.
fn run_by(args: &[String]) -> &[String] {
    let find = |word: &str| args.iter().position(|a| a == word);
    let from = find(RUN).map(|i| i + 1).or_else(|| find("chroot"));
    &args[from.unwrap_or(0)..]
}

/// Reads a script for the words in a command's place, as much of the
/// shell's grammar as load's scripts have.  Anything odd ends the reading or
/// gives a word that no script may name, never a panic.
#[derive(Default)]
struct Reader {
    text: Vec<char>,
    /// The next character's place; past the text's end once something is
    /// left open there.
    at: usize,
    /// The words in a command's place, the script's own functions with them:
    /// one may be used before the reader comes to its definition.
    words: Vec<String>,
    functions: Vec<String>,
    /// The here-documents begun on this line: their end's words.
    here: Vec<String>,
}

impl Reader {
    /// Reads SCRIPT.  The one it stands in (a trap's code does) goes on
    /// where it was.
    fn read(&mut self, script: &str) {
        let text = std::mem::replace(&mut self.text, script.chars().collect());
        let at = std::mem::take(&mut self.at);
        self.list();
        (self.text, self.at) = (text, at);
    }

    /// The character N behind the next one; NUL past the end.  A script may
    /// hold a NUL too, so only `at` tells whether the text is over.
    fn peek(&self, n: usize) -> char {
        self.text.get(self.at + n).copied().unwrap_or('\0')
    }

    fn on(&self, s: &str) -> bool {
        s.chars().enumerate().all(|(n, c)| self.peek(n) == c)
    }

    /// Whether a character comes next that is none of ENDS.
    fn before(&self, ends: &str) -> bool {
        self.text.get(self.at).is_some_and(|c| !ends.contains(*c))
    }

    /// Past the characters that come next, as long as IS holds for them.
    fn skip_while(&mut self, is: impl Fn(char) -> bool) {
        let rest = self.text.iter().skip(self.at);
        self.at += rest.take_while(|c| is(**c)).count();
    }

    fn blanks(&mut self) {
        self.skip_while(|c| matches!(c, ' ' | '\t' | '\n'));
    }

    /// Past the here-documents the line just ended began.
    fn skip_here(&mut self) {
        // autorewritten
        for end in std::mem::take(&mut self.here) {
            while self.at < self.text.len() {
                let from = self.at;
                self.skip_while(|c| c != '\n');
                let line = self.text[from..self.at].iter().copied();
                self.at += 1;
                // Tabs before the end's word are `<<-`'s.
                if line.skip_while(|c| *c == '\t').eq(end.chars()) {
                    break;
                }
            }
        }
    }

    /// Commands up to the text's end, or past the `)` that ends them.
    fn list(&mut self) {
        // autorewritten
        // Whether the next word is a command's, and whether it is a
        // redirection's file.
        let (mut command, mut file) = (true, false);
        while self.at < self.text.len() {
            match self.peek(0) {
                ' ' | '\t' => self.at += 1,
                '#' => {
                    while self.before("\n") {
                        self.at += 1;
                    }
                }
                '\n' => {
                    self.at += 1;
                    self.skip_here();
                    command = true;
                }
                ';' if self.on(";;") => {
                    self.at += 2;
                    command = self.pattern();
                }
                ';' | '&' | '|' => {
                    self.at += 1;
                    command = true;
                }
                ')' => {
                    self.at += 1;
                    return;
                }
                '(' => {
                    self.at += 1;
                    self.list();
                    command = false;
                }
                // `<(...)` is a word, or a redirection's file.
                '<' | '>' if self.peek(1) == '(' => {
                    self.at += 2;
                    self.list();
                    file = false;
                }
                '<' if self.on("<<") => {
                    self.at += 2;
                    self.here_document();
                }
                '<' | '>' => {
                    while matches!(self.peek(0), '<' | '>' | '&' | '|') {
                        self.at += 1;
                    }
                    file = true;
                }
                _ => {
                    let word = self.word();
                    let descriptor = matches!(self.peek(0), '<' | '>')
                        && word.chars().all(|c| c.is_ascii_digit());
                    if descriptor {
                        // The `2` of `2>file`: part of the redirection.
                    } else if file {
                        file = false;
                    } else if command {
                        command = self.command(word);
                    }
                }
            }
        }
    }

    /// Past the end's word of a here-document, which begins on the next line.
    fn here_document(&mut self) {
        while matches!(self.peek(0), '-' | ' ') {
            self.at += 1;
        }
        let end = self.word();
        self.here.push(literal(&end).unwrap_or(end));
    }

    /// W, in a command's place: whether the next word is in one still.
    fn command(&mut self, w: String) -> bool {
        // autorewritten
        if self.on("()") {
            self.at += 2;
            self.functions.push(w);
            return true;
        }
        match w.as_str() {
            "if" | "then" | "else" | "elif" | "while" | "until" | "do" | "!" | "{" | "exec" => true,
            "fi" | "done" | "esac" | "}" => false,
            "for" => {
                // `word` gets past a blank too.
                while self.before(";\n") {
                    self.word();
                }
                false
            }
            "case" => {
                // `case WORD in`
                for _ in 0..2 {
                    self.blanks();
                    self.word();
                }
                self.pattern()
            }
            "trap" => {
                self.blanks();
                let code = self.word();
                if let Some(quote @ ('"' | '\'')) = code.chars().next() {
                    self.read(&code.trim_matches(quote).replace("\\\"", "\""));
                }
                self.words.push(w);
                false
            }
            _ if assignment(&w) => true,
            _ => {
                self.words.push(literal(&w).unwrap_or(w));
                false
            }
        }
    }

    /// Past a case's next pattern and its `)` (true), or its `esac`.
    fn pattern(&mut self) -> bool {
        // autorewritten
        self.blanks();
        if self.on("esac") {
            self.at += 4;
            return false;
        }
        // `word` gets past what stands between words too: a blank, `|`, `(`.
        while self.before(")") {
            self.word();
        }
        self.at += 1;
        true
    }

    /// The next word as it is written, its quotes with it; the commands of
    /// its `$(...)`s are read.
    fn word(&mut self) -> String {
        // autorewritten
        let from = self.at;
        while self.at < self.text.len() {
            match self.peek(0) {
                ' ' | '\t' | '\n' | ';' | '&' | '|' | '(' | ')' | '<' | '>' => break,
                '\'' => self.single(),
                '"' => self.double(),
                _ => self.expansion(),
            }
        }
        // Never a word of nothing where it began: the reading goes on.
        if self.at == from {
            self.at += 1;
        }
        self.text.iter().take(self.at).skip(from).collect()
    }

    /// Past a '...'.
    fn single(&mut self) {
        self.at += 1;
        while self.before("'") {
            self.at += 1;
        }
        self.at += 1;
    }

    /// Past a "...", where a `'` is a character like any other.
    fn double(&mut self) {
        self.at += 1;
        while self.before("\"") {
            self.expansion();
        }
        self.at += 1;
    }

    /// Past one character, an escaped one, or a whole `$(...)`, `$((...))` or
    /// `${...}`.  (A `$'...'` is a `$` with a '...' behind it.)
    fn expansion(&mut self) {
        // autorewritten
        match (self.peek(0), self.peek(1)) {
            ('\\', _) => self.at += 2,
            ('$', '(') if self.peek(2) == '(' => {
                self.at += 3;
                self.arithmetic();
            }
            ('$', '(') => {
                self.at += 2;
                self.list();
            }
            ('$', '{') => {
                self.at += 2;
                while self.before("}") {
                    // A `"` is a character like any other here.
                    match self.peek(0) {
                        '\'' => self.single(),
                        _ => self.expansion(),
                    }
                }
                self.at += 1;
            }
            _ => self.at += 1,
        }
    }

    /// Past the rest of a `$((...))`: its brackets are counted, no more.
    fn arithmetic(&mut self) {
        // autorewritten
        let mut open = 2;
        while open > 0 && self.at < self.text.len() {
            match self.peek(0) {
                '(' => open += 1,
                ')' => open -= 1,
                _ => {}
            }
            self.at += 1;
        }
    }
}

/// Whether W is `NAME=...`.
fn assignment(w: &str) -> bool {
    w.split_once('=').is_some_and(|(name, _)| {
        !name.starts_with(|c: char| c.is_ascii_digit())
            && !name.is_empty()
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// The word W as the shell passes it on, its quotes gone; None when that
/// depends on a variable or a command.
fn literal(w: &str) -> Option<String> {
    // autorewritten
    let mut out = String::new();
    let (mut single, mut double) = (false, false);
    let mut chars = w.chars();
    while let Some(c) = chars.next() {
        match c {
            '\'' if !double => single = !single,
            _ if single => out.push(c),
            '"' => double = !double,
            '$' | '`' => return None,
            '\\' => out.extend(chars.next()),
            _ => out.push(c),
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a step with this argv runs, in one line.
    fn step(argv: &[&str]) -> String {
        programs(&Cmd::new(argv)).join(" ")
    }

    /// Each script, and the commands found in it.  Cut off anywhere, it is no
    /// script a shell takes, and is read to its end all the same.
    fn check(scripts: &[(&str, &str)]) {
        for (script, want) in scripts {
            assert_eq!(step(&["sh", "-c", script]), *want, "{script}");
            for (cut, _) in script.char_indices() {
                step(&["sh", "-c", &script[..cut]]);
            }
        }
    }

    #[test]
    fn commands_and_what_ends_them() {
        // autorewritten
        check(&[
            ("", ""),
            ("a b\tc", "a"),
            ("a | b && c || d; e & f\ng", "a b c d e f g"),
            ("a|b&&c&d;e\tf;\tg<h>i", "a b c d e g"),
            ("a # b; c\nd#e; f $# g; h", "a d#e f h"),
            ("(a; b) c; d", "a b d"),
            ("a ) b", "a"),
            // Assignments stand before a command, or alone.
            ("X=1 Y=$(a b) c x=$(d)", "a c d"),
            ("_a1='b c' d; e=; f", "d f"),
            ("1a=b; =c; a+=d; a-b=e; é=f", "1a=b =c a+=d a-b=e é=f"),
        ]);
    }

    #[test]
    fn compound_commands() {
        // autorewritten
        check(&[
            (
                "if a; then b; elif ! c; then d; else e; fi; f",
                "a b c d e f",
            ),
            ("while a; do b; done; until c; d; do e; done", "a b c d e"),
            ("{ a; } b; exec c d; 'if' e", "a c if"),
            ("if a; then b; fi c; done d; e", "a b e"),
            ("for i in a \"$(b)\" 'c'; do d; done", "b d"),
            ("for i in a b\ndo c; done", "c"),
            (
                "case $(a) in x|y) b;; 'z z') c ;; *) d; esac; e",
                "a b c d e",
            ),
            (
                "case x in\n  (a | b) c;;\n  $(d)) e\n;;\n\tesac f; g",
                "c d e g",
            ),
            ("case x\tin\n\ty)a;;\t*)b;;esac; c", "a b c"),
            ("case x in esac; a", "a"),
        ]);
    }

    /// A script's own functions are no programs, wherever they are defined.
    #[test]
    fn functions() {
        check(&[
            ("f() { a; }; f; b", "a b"),
            ("f; f() { a; }; g", "a g"),
            ("a $(f() { b; }); f", "a b"),
            ("f()ab; c", "ab c"),
            // Load's scripts have no blank there: with one, `f` is a command.
            ("f () { a; }; f", "f f"),
        ]);
    }

    /// A trap's code is a script in the script.
    #[test]
    fn traps() {
        check(&[
            ("trap 'a \"$x\"' EXIT; exec b", "a trap b"),
            ("trap \"a \\\"b c\\\"; d\" EXIT; e", "a d trap e"),
            ("trap '' INT; trap - EXIT; trap a EXIT", "trap trap trap"),
            ("trap 'f() { a; }' EXIT; f; b", "a trap b"),
            // `a` is run now, and what it prints is the trap's code.
            ("trap \"$(a)\" EXIT", "a a $(a) trap"),
        ]);
    }

    #[test]
    fn redirections() {
        // autorewritten
        check(&[
            ("a <\"$f\" >&2 2>/dev/null b; c", "a c"),
            (">a b; 2>c d; 0<e f; >>g h; </i j", "b d f h j"),
            ("a >|b c", "a"),
            ("> a2 b; > 2>c d", "b d"),
            // The 2 stands alone, so it's no descriptor.
            ("2 >a b", "2"),
            ("a <(b | c) > d; (e; f)", "a b c e f"),
            ("> >(a); b < <(c); d", "a b c d"),
            ("> <(a); b", "a b"),
        ]);
    }

    #[test]
    fn here_documents() {
        // autorewritten
        check(&[
            ("a <<E\nb\nE\nc # d; e", "a c"),
            ("a <<E; b\nc\nE\nd", "a b d"),
            ("a <<'E' <<\"F\"\nb\nF\nE\nc\nF\nd", "a d"),
            ("a <<- E\nb\n\t\tE\nc", "a c"),
            // Not quite the end.
            ("a <<E\nE \n E\nEE\nb\nE\nc", "a c"),
            ("a <<$E\nE\nb\n$E\nc", "a c"),
            ("a <<E\nb", "a"),
            ("a $(b <<E\nc\nE\nd); e", "a b d e"),
        ]);
    }

    #[test]
    fn words() {
        // autorewritten
        check(&[
            ("a 'b; c' \"d; e\" f\\;g", "a"),
            // A command is named as the shell sees it, or as it is written
            // where that depends on a variable.
            ("'a' b; \"c\"d e; f\\ 'g'; \"h\\\"'\"", "a cd f g h\"'"),
            (
                "\"$l\" c; $m; ${n}/o; '$p'; \\$q; \"`r`\"",
                "\"$l\" $m ${n}/o $p $q \"`r`\"",
            ),
            // What a word runs comes before the command it belongs to.
            ("\"$(a b)\" c; $(d)/e", "a \"$(a b)\" d $(d)/e"),
            ("[ \"$(a x | b)\" = \"$((c - 1))\" ] || { d; }", "[ a b d"),
            ("a $((b * (c + 1) )) d; e", "a e"),
            ("a $( (b); c) d; e", "a b c e"),
            ("a \"${x:-$(b)}\" ${y#*$'\\t'} \"it's\"; c", "a b c"),
            ("a ${x#'}; b'} \"$'; c\"; d", "a d"),
            ("a ${x:-\\}; b} '\\'; c", "a c"),
            ("a ${x:-${y}; b}; c \"$'\"; d $''; e", "a c d e"),
            ("a \"\\\"; b\" $'; c'; d", "a d"),
            ("a '$(b)' \\$(c)", "a c"),
        ]);
    }

    /// Text no shell takes: odd words, but it ends.
    #[test]
    fn odd_text() {
        // autorewritten
        check(&[
            ("'", ""),
            ("\\", ""),
            ("\"a; b", "a; b"),
            ("\"$(a", "a \"$(a"),
            ("${a; b", "${a; b"),
            ("$((a; b", "$((a; b"),
            ("a <<", "a"),
            (")", ""),
            ("for", ""),
            ("trap", "trap"),
            ("case x in", ""),
            ("case x in y", ""),
            ("a\0b; \0; c", "a\0b \0 c"),
        ]);
    }

    #[test]
    fn the_shell_of_a_step() {
        // autorewritten
        for sh in ["sh", "bash", "/bin/sh"] {
            for c in ["-c", "-ec"] {
                assert_eq!(step(&[sh, c, "a; b"]), "a b", "{sh} {c}");
            }
        }
        // Behind another program: only the script's commands.
        let c = "mount x && exec chroot /t a";
        assert_eq!(step(&["unshare", "--mount", "sh", "-c", c]), "mount chroot");
        // The first shell's script is the step's.
        assert_eq!(step(&["sh", "-c", "a", "sh", "-c", "b"]), "a");
        // What runs in the restored system isn't this one's.
        assert_eq!(
            step(&["sh", "-c", "chroot /t sh -c 'a; b' && c"]),
            "chroot c"
        );
        assert_eq!(step(&["chroot", "/t", "sh", "-c", "a; b"]), "");
        assert_eq!(step(&["a", "chroot", "sh", "-c", "b"]), "");
        // No shell, or no script.
        for argv in [
            &[][..],
            &["a"],
            &["a", "-c", "b"],
            &["sh", "a"],
            &["cp", "sh", "-c"],
        ] {
            assert_eq!(step(argv), "", "{argv:?}");
        }
    }

    #[test]
    fn a_scripts_arguments() {
        // autorewritten
        let run = |script, args: &[&str]| programs(&Cmd::script(script, args)).join(" ");
        assert_eq!(
            run("\"$@\" 2>e; cat e", &["rustic-bko", "restore"]),
            "rustic-bko cat"
        );
        assert_eq!(run("a \"$@\"; $@", &["b"]), "a $@");
        // Behind what the script takes off them first.
        let script = "d=$1; shift; blockdev \"$d\"; \"$@\"";
        assert_eq!(
            run(script, &["/dev/vda", "chroot", "/t", "grub-install"]),
            "shift blockdev chroot"
        );
        assert_eq!(run("\"$@\"", &["/dev/vda", RUN, "a", "b"]), "a");
        assert_eq!(run("\"$@\"", &["chroot", RUN, "a", "chroot"]), "a");
        // It may be a shell with a script of its own.
        assert_eq!(
            run("\"$@\"; a", &["sh", "-c", "b; \"$@\"", "sh", "c"]),
            "sh b c a"
        );
        // The outer script's functions are not the inner one's.
        assert_eq!(run("f() { a; }; \"$@\"; f", &["sh", "-c", "f"]), "a sh f");
        // None there.
        assert_eq!(run("\"$@\"; a", &[]), "a");
        assert_eq!(run("\"$@\"; a", &["b", RUN]), "a");
        assert_eq!(step(&["sh", "-c", "\"$@\"; a"]), "a");
    }

    #[test]
    fn needed_tools() {
        // autorewritten
        let c = Cmd::new(&[
            "sh",
            "-c",
            "flock 9; echo; modprobe zfs; newtool; zpool list; flock 8; zpool create x",
        ]);
        assert_eq!(needed(&c), ["flock", "modprobe", "zpool"]);
        assert_eq!(needed(&c.may_lack(&["flock", "modprobe"])), ["zpool"]);
        // Not the step's own program: the plan looks for that by itself.
        assert!(needed(&Cmd::new(&["mount", "x"])).is_empty());

        // Each of them, in this order.
        assert_eq!(needed(&Cmd::new(&["sh", "-c", &TOOLS.join("\n")])), TOOLS);
    }

    /// A script too long for an argument, in a file: read as the others are.
    #[test]
    fn a_written_scripts_tools() {
        // autorewritten
        let script = format!("blockdev x; {}gzip y; \"$@\"", ": z\n".repeat(40_000));
        let mut steps = Vec::new();
        let c = Cmd::sh(&script, &mut steps);
        assert_eq!(c.argv.len(), 2);
        steps.push(c);
        let found: Vec<_> = steps.iter().flat_map(needed).collect();
        assert_eq!(found, ["blockdev", "gzip"]);
        // Any other file's text is no script.
        assert!(needed(&Cmd::write_file("/etc/fstab", script)).is_empty());
    }

    #[cfg(debug_assertions)]
    #[test]
    fn declared_programs() {
        // autorewritten
        let exe = std::env::current_exe().unwrap();
        for script in [
            ". a; :; [ b ]; break; cd; command; continue; echo; exit; false; printf; pwd",
            "read a; return; set; shift; test; trap; true; umask",
            "dd if=/x; rustic-bko dump; f() { :; }; f",
            "$l a; \"$l\" a; \"${BKO_HOLT:-bko-holt}\" a; \"$holt\" a",
            &format!("'/{}' a", exe.display()),
        ] {
            assert_declared(&Cmd::new(&["sh", "-c", script]), "rustic-bko");
        }
        assert_declared(&Cmd::new(&["newtool"]), "rustic-bko");
    }

    /// What every test that plans a step does: a tool nobody named in
    /// `TOOLS` stops it, the first one there is.
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(
        expected = "`newtool` in a step's script: name it in load/shtools.rs TOOLS, so that a plan says when it isn't installed: [\"sh\", \"-c\", \"dd && newtool -f; newer\"]"
    )]
    fn a_tool_nobody_declared() {
        let c = Cmd::new(&["sh", "-c", "dd && newtool -f; newer"]);
        assert_declared(&c, "rustic-bko");
    }
}
