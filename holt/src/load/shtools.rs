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
    "blockdev",
    "btrfs",
    "cat",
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
    "fdisk",
    "find",
    "findmnt",
    "flock",
    "fstat",
    "geli",
    "gpart",
    "grep",
    "grub-bios-setup",
    "gzip",
    "head",
    "installboot",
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
    "readlink",
    "realpath",
    "redoxfs",
    "rm",
    "rmdir",
    "sed",
    "sfdisk",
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
];

/// The other words in a command's place: the restored system's ld.so
/// (transactional.rs), and bko-holt as the key steps and the btrfs snapshots'
/// call it.
#[cfg(debug_assertions)]
const VARIABLES: &[&str] = &["$l", "\"$l\"", "\"${BKO_HOLT:-bko-holt}\"", "\"$holt\""];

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

    fn of(script: &str) -> Vec<String> {
        programs(&Cmd::new(&["sh", "-c", script]))
    }

    #[test]
    fn a_scripts_commands() {
        for (script, want) in [
            ("a 'b; c' \"d; e\" f\\;g", "a"),
            ("a | b && c || d; e & f\ng", "a b c d e f g"),
            ("X=1 Y=$(a b) c x=$(d)", "a c d"),
            ("[ \"$(a x | b)\" = \"$((c - 1))\" ] || { d; }", "[ a b d"),
            (
                "if a; then b; elif ! c; then d; else e; fi; f",
                "a b c d e f",
            ),
            (
                "until a; b; do c; done <\"$f\" >&2 2>/dev/null; d",
                "a b c d",
            ),
            ("for i in a \"$(b)\" 'c'; do d; done", "b d"),
            (
                "case $(a) in x|y) b;; 'z z') c ;; *) d; esac; e",
                "a b c d e",
            ),
            ("f() { a; }; f; b", "a b"),
            ("trap 'a \"$x\"' EXIT; exec b", "a trap b"),
            ("a <<E\nb\nE\nc # d; e", "a c"),
            ("a <(b | c) > d; (e; f)", "a b c e f"),
            ("a \"${x:-$(b)}\" ${y#*$'\\t'} \"it's\"; c", "a b c"),
            ("chroot /t sh -c 'a; b' && c", "chroot c"),
            (
                "'a' b; \"$l\" c; /usr/gnu/bin/stat d",
                "a \"$l\" /usr/gnu/bin/stat",
            ),
        ] {
            assert_eq!(of(script).join(" "), want, "{script}");
        }
        // Text no shell takes is read to its end all the same.
        for odd in ["'", "\"$(", "case x in", "${", "a <<", ")", "for", "\\"] {
            of(odd);
        }
    }

    #[test]
    fn a_scripts_arguments() {
        let c = Cmd::script(
            "d=$1; shift; blockdev \"$d\"; \"$@\"",
            &["/dev/vda", "chroot", "/t", "grub-install"],
        );
        assert_eq!(programs(&c), ["shift", "blockdev", "chroot"]);
        let c = Cmd::script("\"$@\" 2>e; cat e", &["rustic-bko", "restore"]);
        assert_eq!(programs(&c), ["rustic-bko", "cat"]);
        // Behind another program, and in the restored system.
        let c = Cmd::new(&[
            "unshare",
            "--mount",
            "sh",
            "-c",
            "mount x && exec chroot /t a",
        ]);
        assert_eq!(programs(&c), ["mount", "chroot"]);
        let c = Cmd::new(&["chroot", "/t", "sh", "-c", "a; b"]);
        assert!(programs(&c).is_empty());
        assert!(programs(&Cmd::new(&["cp", "sh", "-c"])).is_empty());
    }

    #[test]
    fn needed_tools() {
        let c = Cmd::new(&[
            "sh",
            "-c",
            "flock 9; modprobe zfs; zpool list; zpool create x",
        ]);
        assert_eq!(needed(&c), ["flock", "modprobe", "zpool"]);
        assert_eq!(needed(&c.may_lack(&["flock", "modprobe"])), ["zpool"]);
    }

    /// A script too long for an argument, in a file: read as the others are.
    #[test]
    fn a_written_scripts_tools() {
        let script = format!("blockdev x; {}gzip y", ": z\n".repeat(40_000));
        let mut out = Vec::new();
        let c = Cmd::sh(&script, &mut out);
        assert_eq!(c.argv.len(), 2);
        out.push(c);
        let found: Vec<_> = out.iter().flat_map(needed).collect();
        assert_eq!(found, ["blockdev", "gzip"]);
    }

    /// What every test that plans a step does: a tool nobody named in
    /// `TOOLS` stops it.
    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "`newtool` in a step's script")]
    fn a_tool_nobody_declared() {
        let ok = Cmd::new(&["sh", "-c", "dd if=/x; rustic-bko dump; \"$l\" y"]);
        assert_declared(&ok, "rustic-bko");
        assert_declared(
            &Cmd::new(&["sh", "-c", "dd if=/x && newtool -f"]),
            "rustic-bko",
        );
    }
}
