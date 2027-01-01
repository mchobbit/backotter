//! `grub.cfg`, the ESP's small one, and loader entries: words, not a
//! language.

use super::NotUnderstood;
use super::conf::{Cmdline, WORDS_MAX, kernel_word};
use super::fs::is_kernel;
use super::tables::{bad, plain, rows};
use std::collections::BTreeSet;
use std::ops::Range;

/// From before the first `menuentry` and from that entry: later ones can be
/// other systems'.  `blscfg` is one too, though its entries are in files of
/// their own; and what `os-prober` found is never this system's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GrubFacts {
    /// `insmod`.  Debian names the table's module (`part_msdos`) only in the
    /// entries.
    pub modules: BTreeSet<String>,
    pub fs_uuids: BTreeSet<String>,
    pub cmdline: Cmdline,
    /// The first `set lang=` that can be used, before the first entry.
    pub lang: Option<String>,
    /// There is such a line, but none whose language can be used.
    pub lang_odd: bool,
    /// It has a menu, or loads one: what stands before that was read whole.
    pub menu: bool,
    /// Its menu is made of the files in `/boot/loader/entries`.
    pub bls: bool,
    /// The versions of this system's own kernels, of all its entries.
    pub kernels: BTreeSet<String>,
    /// The entries after the first, but those of `os-prober`: the name of each, and its
    /// command line.  One can be another system's all the same.
    pub entries: Vec<(String, Cmdline)>,
}

impl GrubFacts {
    /// Its menu has a language, but the line with it isn't there or can't be
    /// used; or the file is cut off before its menu.
    pub(super) fn lang_lost(&self) -> bool {
        let named = self.lang_odd || self.modules.contains("gettext");
        self.lang.is_none() && (named || !self.menu)
    }

    fn too_long(&self) -> bool {
        let sizes = [self.modules.len(), self.fs_uuids.len(), self.cmdline.len()];
        sizes.iter().any(|&n| n > WORDS_MAX)
    }
}

/// # Errors
///
/// It isn't text, or has too many words.
pub fn scan(what: &str, text: &[u8]) -> Result<GrubFacts, NotUnderstood> {
    // autorewritten
    let mut out = GrubFacts::default();
    let others = section(text, "os-prober");
    let mut in_entry = false;
    for row in rows(what, text) {
        let (n, line) = row?;
        if others.contains(&n) {
            continue;
        }
        if out.too_long() {
            return Err(bad(what, n, "it has too many words"));
        }
        let (command, args) = line.split_once([' ', '\t']).unwrap_or((line, ""));
        let mut words = args.split_ascii_whitespace();
        match command {
            // The end of the first entry, also if its `}` is lost.
            "menuentry" | "submenu" | "}" if in_entry => break,
            // A `submenu` before it only holds entries: the first is still to
            // come.
            "menuentry" => (in_entry, out.menu) = (true, true),
            "blscfg" => {
                (out.menu, out.bls) = (true, true);
                if !in_entry {
                    break;
                }
            }
            "insmod" => out.modules.extend(words.next().map(unquoted)),
            // The command of that module.
            "cryptomount" => out.modules.extend([String::from("cryptodisk")]),
            "search" if args.contains("--fs-uuid") || words.clone().any(|w| w == "-u") => {
                // Its place among the options isn't fixed, and `--set` and
                // `--hint` can have a word of their own.
                let ids = words.filter(|w| !w.starts_with('-'));
                out.fs_uuids.extend(ids.filter_map(uuid).next_back());
            }
            "search.fs_uuid" => out.fs_uuids.extend(words.next().and_then(uuid)),
            // The kernel's own name first.
            "linux" | "linux16" | "linuxefi" => {
                out.cmdline.extend(options(args).into_iter().skip(1));
            }
            "options" => out.cmdline.extend(options(args)),
            "set" => match args.trim_ascii_start().split_once('=') {
                Some(("kernelopts", v)) => {
                    let v = v.trim_ascii();
                    let bare = v.strip_prefix('"').and_then(|v| v.strip_suffix('"'));
                    out.cmdline.extend(options(bare.unwrap_or(v)));
                }
                Some(("lang", v)) if !in_entry && out.lang.is_none() => {
                    out.lang = language(&unquoted(v.trim_ascii()));
                    out.lang_odd = out.lang.is_none();
                }
                _ => {}
            },
            _ => {}
        }
    }
    out.kernels = kernels(text);
    out.entries = entries(text, &others);
    if in_entry {
        // `cmdline` has this one's words.  It is there: `entries` finds every
        // `menuentry` that is found here.
        out.entries.remove(0);
    }
    Ok(out)
}

/// The script of `/etc/grub.d` that LINE names, if it is grub-mkconfig's
/// comment at the start or the end (WORD) of what a script wrote.
fn mark(line: &str, word: &str) -> Option<String> {
    let script = line.strip_prefix("### ")?.strip_prefix(word)?;
    Some(script.trim().strip_suffix(" ###")?.into())
}

/// The lines of TEXT, numbered as `rows` does, that the script with SUFFIX
/// wrote.
fn section(text: &[u8], suffix: &str) -> Range<u32> {
    // autorewritten
    let lines = text.split(|&b| b == b'\n').map(String::from_utf8_lossy);
    let mut lines = (1..).zip(lines);
    let start = lines.find(|(_, l)| mark(l, "BEGIN ").is_some_and(|s| s.ends_with(suffix)));
    let Some((start, _)) = start else {
        return 0..0;
    };
    // Its own end can be lost: the next script's start is one too.
    let end = lines.find(|(_, l)| mark(l, "END ").or_else(|| mark(l, "BEGIN ")).is_some());
    start..end.map_or(u32::MAX, |(n, _)| n)
}

/// Lossy: damage behind the first entry is no reason to refuse the file.
fn lossy_lines(text: &[u8]) -> impl Iterator<Item = std::borrow::Cow<'_, str>> {
    text.split(|&b| b == b'\n').map(String::from_utf8_lossy)
}

/// The versions of the kernels on the lines `linux` of TEXT.  In a file that
/// grub-mkconfig made only `10_linux` has this system's: another's, which
/// `30_os-prober` finds, aren't in the backup.
fn kernels(text: &[u8]) -> BTreeSet<String> {
    // autorewritten
    let mut all = BTreeSet::new();
    let mut own = !lossy_lines(text).any(|l| mark(&l, "BEGIN ").is_some());
    for l in lossy_lines(text) {
        if let Some(script) = mark(&l, "BEGIN ") {
            own = script.ends_with("/10_linux");
        } else if mark(&l, "END ").is_some() {
            own = false;
        } else if own && all.len() < WORDS_MAX {
            all.extend(version(&l));
        }
    }
    all
}

/// The version of the kernel that LINE loads, by the name of its file.
fn version(line: &str) -> Option<String> {
    let mut words = line.split_ascii_whitespace();
    let ("linux" | "linux16" | "linuxefi") = words.next()? else {
        return None;
    };
    let image = unquoted(words.next()?);
    let version = image.rsplit('/').next()?.strip_prefix("vmlinuz-")?;
    (plain(version) && is_kernel(version)).then(|| version.into())
}

/// The entries of TEXT that aren't on the lines OTHERS.
fn entries(text: &[u8], others: &Range<u32>) -> Vec<(String, Cmdline)> {
    // autorewritten
    let mut all: Vec<(String, Cmdline)> = Vec::new();
    for (n, l) in (1..).zip(lossy_lines(text)) {
        if others.contains(&n) {
            continue;
        }
        let l = l.trim();
        let (first, rest) = l.split_once([' ', '\t']).unwrap_or((l, ""));
        match first {
            "menuentry" if all.len() < WORDS_MAX => {
                all.push((name(rest.trim_start()).into(), Cmdline::new()));
            }
            "linux" | "linux16" | "linuxefi" => {
                // An entry has one such line; the first with words counts.
                if let Some((_, words)) = all.last_mut().filter(|(_, words)| words.is_empty()) {
                    // The kernel's own name first.
                    words.extend(options(rest).into_iter().skip(1).take(WORDS_MAX));
                }
            }
            _ => {}
        }
    }
    all
}

/// An entry's name, which REST starts with, in quotes or without.
fn name(rest: &str) -> &str {
    let name = match rest.chars().next() {
        Some(quote @ ('\'' | '"')) => rest[1..].split(quote).next(),
        _ => rest.split_ascii_whitespace().next(),
    };
    name.unwrap_or_default()
}

/// The words of a kernel's command line, with GRUB's quotes: `'`, `"` and a
/// backslash.  Variables stay as text.
fn options(line: &str) -> Cmdline {
    // autoreviewed: original kept
    let (mut out, mut word, mut some) = (Cmdline::new(), String::new(), false);
    let mut quote = None;
    let mut it = line.chars();
    while let Some(c) = it.next() {
        match (quote, c) {
            (None, ' ' | '\t') => {
                if std::mem::take(&mut some) {
                    out.extend(kernel_word(&std::mem::take(&mut word)));
                }
                continue;
            }
            (None, '\'' | '"') => quote = Some(c),
            (Some(q), _) if q == c => quote = None,
            (None | Some('"'), '\\') => word.extend(it.next()),
            _ => word.push(c),
        }
        some = true;
    }
    if some {
        out.extend(kernel_word(&word));
    }
    out
}

fn unquoted(word: &str) -> String {
    word.trim_matches(['"', '\'']).into()
}

/// WORD, if it can be the UUID of a file system: a variable isn't.
fn uuid(word: &str) -> Option<String> {
    let word = unquoted(word);
    let ok = |b: u8| b.is_ascii_hexdigit() || b == b'-';
    (!word.is_empty() && word.bytes().all(ok)).then_some(word)
}

/// What GRUB takes for a language, and `load` puts into the new menu.
fn language(text: &str) -> Option<String> {
    let ok = |c: char| c.is_ascii_alphabetic() || matches!(c, '_' | '@' | '.');
    (plain(text) && (1..=32).contains(&text.len()) && text.chars().all(ok)).then(|| text.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::gather::fixture;
    use crate::layout::{Answers, Small, facts, make};

    fn real(name: &str, path: &str) -> GrubFacts {
        match &fixture::load(name).files[path] {
            Small::Bytes(b) => scan(path, b).unwrap(),
            other => panic!("{path}: {other:?}"),
        }
    }

    fn facts_of(text: &str) -> GrubFacts {
        scan("x", text.as_bytes()).unwrap_or_else(|e| panic!("{text}: {e:?}"))
    }

    /// The line and the text of the error.
    fn error_of(text: &[u8]) -> (u32, String) {
        let e = scan("x", text).unwrap_err();
        assert_eq!(e.what, "x");
        (e.line, e.text)
    }

    fn sorted(set: &BTreeSet<String>) -> Vec<&str> {
        set.iter().map(String::as_str).collect()
    }

    /// Each word in brackets: `[root=/dev/a][ro]`.
    fn shown(line: &Cmdline) -> String {
        let word = |(key, value): &(String, Option<String>)| match value {
            Some(value) => format!("[{key}={value}]"),
            None => format!("[{key}]"),
        };
        line.iter().map(word).collect()
    }

    /// Each entry as `NAME: [word][word]`.
    fn shown_entries(g: &GrubFacts) -> Vec<String> {
        let entry = |(name, line): &(String, Cmdline)| format!("{name}: {}", shown(line));
        g.entries.iter().map(entry).collect()
    }

    /// What LINE makes of each number below N.
    fn joined(n: usize, line: impl Fn(usize) -> String) -> String {
        (0..n).map(line).collect()
    }

    #[test]
    fn the_real_ones() {
        // autorewritten
        let all_of = |g: &GrubFacts, key: &str| {
            let words = g.cmdline.iter().filter(|(k, _)| k == key);
            shown(&words.cloned().collect())
        };

        let g = real("deb", "boot/grub/grub.cfg");
        assert!(g.modules.contains("part_msdos") && !g.modules.contains("part_gpt"));
        assert_eq!(
            all_of(&g, "root"),
            "[root=UUID=5dac49a0-9320-405a-8aea-f90d880a43b0]"
        );
        // `/boot` alone: the root is only in `root=`.
        assert_eq!(
            sorted(&g.fs_uuids),
            ["792b8695-24e4-43bf-8003-0151b424a789"]
        );
        assert_eq!(g.lang, None);

        let g = real("rlvm", "boot/grub2/grub.cfg");
        assert!(g.modules.contains("part_gpt"));
        assert_eq!(
            all_of(&g, "root"),
            "[root=/dev/mapper/rl_rocky10--lvm-root]"
        );
        assert_eq!(
            all_of(&g, "resume"),
            "[resume=UUID=b045d99f-7cde-44c8-a429-cfdb710efa38]"
        );
        assert_eq!(g.lang, None);

        let g = real("ubuefi", "boot/grub/grub.cfg");
        assert_eq!(g.lang.as_deref(), Some("en_US"));
        assert_eq!(
            sorted(&g.kernels),
            ["6.8.0-139-generic", "6.8.0-149-generic"]
        );
        let g = real("ubuefi", "boot/efi/EFI/ubuntu/grub.cfg");
        assert_eq!(
            sorted(&g.fs_uuids),
            ["29c1c826-d4e3-460d-bc21-c0c1df419ae1"]
        );
    }

    #[test]
    fn a_loader_entry() {
        let g = facts_of(
            "title A (1) 10\nversion 1\nlinux /vmlinuz-6.1-2\ninitrd /i $tuned\n\
             options root=/dev/a ro $kernelopts\n",
        );
        assert_eq!(shown(&g.cmdline), "[root=/dev/a][ro][$kernelopts]");
        assert_eq!(sorted(&g.kernels), ["6.1-2"]);
        assert_eq!((g.menu, g.bls), (false, false));
    }

    #[test]
    fn only_up_to_the_end_of_the_first_entry() {
        // autorewritten
        let g = facts_of(
            "insmod part_gpt\nsearch --no-floppy --fs-uuid --set=root 11-22\n}\n\
             submenu 'More' {\nmenuentry 'A' --class x {\n\tinsmod luks\n\
             \tsearch --fs-uuid --hint-bios=hd0 aa-bb --set root\n\
             \tlinux /vmlinuz root=UUID=aa 'x=a b' ro\n\tif x; then\n\tfi\n}\n\
             search --fs-uuid cc-dd\nmenuentry 'B' {\ninsmod zfs\nlinux /b root=/dev/b\n}\n}\n",
        );
        assert_eq!(sorted(&g.modules), ["luks", "part_gpt"]);
        assert_eq!(sorted(&g.fs_uuids), ["11-22", "aa-bb"]);
        assert_eq!(shown(&g.cmdline), "[root=UUID=aa][x=a b][ro]");
        assert_eq!(shown_entries(&g), ["B: [root=/dev/b]"]);
        assert_eq!((g.menu, g.bls), (true, false));

        // Without its `}` the next one ends it, or what holds the next one.
        for end in ["}", "menuentry 'B' {", "submenu 'B' {"] {
            let g = facts_of(&format!("menuentry 'A' {{\n{end}\ninsmod zfs\n"));
            assert_eq!(sorted(&g.modules), [""; 0], "{end}");
        }
        // Damage behind it does no harm.
        assert!(scan("x", b"menuentry 'A' {\n}\n\xff\n").is_ok());
    }

    #[test]
    fn a_menu_in_files_of_its_own() {
        // autorewritten
        let g = facts_of("insmod a\nblscfg\ninsmod b\nmenuentry 'A' {\nlinux /a root=/dev/a\n}\n");
        assert_eq!((g.menu, g.bls), (true, true));
        assert_eq!(sorted(&g.modules), ["a"]);
        // None of the entries was read as the first.
        assert_eq!(shown(&g.cmdline), "");
        assert_eq!(shown_entries(&g), ["A: [root=/dev/a]"]);
        // In an entry it is no end.
        let g = facts_of("menuentry 'A' {\nblscfg\ninsmod b\n}\n");
        assert_eq!((g.bls, sorted(&g.modules)), (true, vec!["b"]));
    }

    #[test]
    fn modules() {
        // autorewritten
        for (line, all) in [
            ("insmod a b", &["a"][..]),
            ("insmod\t'a\"", &["a"]),
            ("insmod", &[]),
            ("insmodx a", &[]),
            ("cryptomount -u aa03", &["cryptodisk"]),
        ] {
            assert_eq!(sorted(&facts_of(line).modules), all, "{line}");
        }
    }

    #[test]
    fn uuids() {
        // autorewritten
        for (line, id) in [
            ("search -n -u ab-1 --set", Some("ab-1")),
            ("search --fs-uuid --set root 'AB-1'", Some("AB-1")),
            // `--set` can take a word that looks like one.
            ("search --fs-uuid --set aa bb", Some("bb")),
            // A lone `--` is an option too.
            ("search -u ab --", Some("ab")),
            ("search --fs-uuid --set=root $root", None),
            ("search --fs-uuid --set=root \"\"", None),
            ("search --label ab", None),
            ("search -f ab", None),
            ("search.fs_uuid ab-1 root hd0", Some("ab-1")),
            ("search.fs_uuid $x ab-1", None),
        ] {
            let g = facts_of(line);
            assert_eq!(sorted(&g.fs_uuids), Vec::from_iter(id), "{line}");
        }
    }

    #[test]
    fn languages() {
        // autorewritten
        let long = "a".repeat(32);
        for (value, lang) in [
            ("fr", Some("fr")),
            ("  \"sr_RS@latin\"", Some("sr_RS@latin")),
            (&long, Some(&long)),
            (&format!("{long}a"), None),
            ("", None),
            ("$x", None),
            // It isn't one of GRUB's: digits and a hyphen.
            ("\"de_DE.UTF-8\"", None),
            ("de1", None),
            ("de-", None),
            ("en_US ro", None),
        ] {
            let g = facts_of(&format!("set  lang={value}\n"));
            assert_eq!(g.lang.as_deref(), lang, "{value}");
            assert_eq!(g.lang_odd, lang.is_none(), "{value}");
        }
        // The first that can be used, before the first entry.
        let g = facts_of("set lang=$x\nset lang=fr\nset lang=de\nset lang=$x\n");
        assert_eq!((g.lang.as_deref(), g.lang_odd), (Some("fr"), false));
        let g = facts_of("menuentry 'A' {\nset lang=fr\nset lang=$x\n}\n");
        assert_eq!((g.lang, g.lang_odd), (None, false));
    }

    /// A menu in English doesn't say which language it is in.  One that is
    /// cut off, or whose line for it is damaged, doesn't either.
    #[test]
    fn a_language_that_is_lost_is_told_from_none() {
        // autorewritten
        let menu = "menuentry 'A' {\n}\n";
        for (text, lost) in [
            (menu, false),
            ("blscfg\n", false),
            ("insmod part_gpt\n", true),
            (&format!("set root=x\n{menu}"), false),
            (&format!("insmod gettext\n{menu}"), true),
            (&format!("set lang=en_US\ninsmod gettext\n{menu}"), false),
            // With the end of its line damaged, the line has the next one's
            // words too.
            (&format!("set lang=en_USJ  insmod gettext\n{menu}"), true),
        ] {
            assert_eq!(facts_of(text).lang_lost(), lost, "{text}");
        }
    }

    #[test]
    fn the_words_of_a_command_line() {
        // autorewritten
        for (line, words) in [
            // The kernel's own name isn't one.
            ("linux /k a b=c", "[a][b=c]"),
            ("linux16 /k a", "[a]"),
            ("linuxefi /k a", "[a]"),
            ("linux /k", ""),
            ("options a  b=\t c", "[a][b=][c]"),
            ("options 'a b=c d' e=\"f g\"h", "[a b=c d][e=f gh]"),
            ("options 'a\"b' \"c'd\"", "[a\"b][c'd]"),
            ("options '' \"\" =a b", "[b]"),
            // A backslash: outside quotes, in `"`, in `'`, and at the end.
            (r"options a\ b\\ c\d", r"[a b\][cd]"),
            (r#"options "a\"b \c""#, "[a\"b c]"),
            (r"options 'a\' b", r"[a\][b]"),
            (r"options a\", "[a]"),
            // Without the quote's end.
            ("options a 'b c", "[a][b c]"),
            // One pair of quotes is around all the words.
            ("set kernelopts=\"a b=c\"", "[a][b=c]"),
            ("set   kernelopts= a b", "[a][b]"),
            ("set kernelopts=\"a b\" c", "[a b][c]"),
            ("set other=a", ""),
        ] {
            assert_eq!(shown(&facts_of(line).cmdline), words, "{line}");
        }
        // Every line adds its own, in the entry too.
        let g = facts_of("set kernelopts=a\nmenuentry 'A' {\nlinux /k b\nset kernelopts=c\n}\n");
        assert_eq!(shown(&g.cmdline), "[a][b][c]");
    }

    #[test]
    fn the_entries_after_the_first() {
        // autorewritten
        for (text, all) in [
            ("menuentry 'B b' --class x {\nlinux /k b", &["B b: [b]"][..]),
            ("menuentry \"B's\" {\nlinux16 /k b", &["B's: [b]"]),
            ("menuentry B {\nlinuxefi /k b", &["B: [b]"]),
            ("menuentry\t'open {\n", &["open {: "]),
            ("menuentry\n", &[": "]),
            ("menuentry'B' {\nsubmenu 'C' {\n", &[]),
            // The first line with words, wherever it is.
            (
                "menuentry 'B' {\nlinux /k\n}\nlinux /k b\nlinux /k c\n",
                &["B: [b]"],
            ),
            (
                "### BEGIN /e/30_os-prober ###\nmenuentry 'B' {\nlinux /k b\n}\n\
                 ### END /e/30_os-prober ###\nmenuentry 'C' {\nlinux /k c\n",
                &["C: [c]"],
            ),
            // Damage and strange blanks do no harm here.
            (
                "menuentry 'B\u{1b}' {\n\u{a0}linux /k b\n",
                &["B\u{1b}: [b]"],
            ),
        ] {
            let g = facts_of(&format!("menuentry 'A' {{\nlinux /k a\n}}\n{text}"));
            assert_eq!(shown_entries(&g), all, "{text}");
        }
        let g = scan("x", b"menuentry 'A' {\n}\nmenuentry '\xff' {\n").unwrap();
        assert_eq!(shown_entries(&g), ["\u{fffd}: "]);
    }

    /// The scripts of grub-mkconfig are told by their comments.
    #[test]
    fn the_kernels_are_those_of_this_system() {
        // autorewritten
        const OWN: &str = "### BEGIN /etc/grub.d/10_linux ###";
        const OWN_END: &str = "### END /etc/grub.d/10_linux ###";
        const OTHER: &str = "### BEGIN /etc/grub.d/30_os-prober ###";
        let (six, five) = ("linux /boot/vmlinuz-6.1.0-9 ro", "linux /vmlinuz-5.4.0-1");
        for (lines, all) in [
            (&[six][..], &["6.1.0-9"][..]),
            (&[six, OWN_END, five], &["6.1.0-9"]),
            (&["menuentry 'A' {", "}", six], &["6.1.0-9"]),
            (&[OWN, six, OWN_END, OTHER, five], &["6.1.0-9"]),
            (&[five, OWN, six, OWN_END, five], &["6.1.0-9"]),
            // Without its end.
            (&[OWN, six, OTHER, five], &["6.1.0-9"]),
            (&[OWN, six, OWN_END, OWN, five], &["5.4.0-1", "6.1.0-9"]),
            (&["### BEGIN /etc/grub.d/x10_linux ###", six], &[]),
            (&["linux16 'vmlinuz-6.2'"], &["6.2"]),
            (&["linuxefi \"/a/vmlinuz-6.2\""], &["6.2"]),
            (&["initrd /vmlinuz-6.2"], &[]),
            (&["linux /vmlinux-6.2"], &[]),
            (&["linux /vmlinuz-6.2/x"], &[]),
            (&["linux /vmlinuz-6-1", "linux /vmlinuz-old"], &[]),
        ] {
            let g = facts_of(&lines.join("\n"));
            assert_eq!(sorted(&g.kernels), all, "{lines:?}");
        }
        // One that could do harm when it is printed.
        let g = scan("x", b"blscfg\nlinux /vmlinuz-6.2\x1b\n").unwrap();
        assert_eq!(sorted(&g.kernels), [""; 0]);
    }

    #[test]
    fn where_the_part_of_os_prober_is() {
        // autorewritten
        const OTHER: &str = "### BEGIN /etc/grub.d/30_os-prober ###";
        for (lines, all) in [
            (&[OTHER, "", "insmod a"][..], &[][..]),
            (&[OTHER, "insmod a", "### END x ###", "insmod b"], &["b"]),
            // Its end can be lost.
            (&[OTHER, "insmod a", "### BEGIN x ###", "insmod b"], &["b"]),
            (&["", "# x", "insmod a", OTHER, "insmod b"], &["a"]),
            // Only the first is one.
            (&[OTHER, "### END x ###", OTHER, "insmod a"], &["a"]),
            // With blanks behind its mark, but not before it.
            (&[&format!("{OTHER} \t\r"), "insmod a"], &[]),
            (&[&format!(" {OTHER}"), "insmod a"], &["a"]),
            (&["### BEGIN /etc/grub.d/30_os-prober", "insmod a"], &["a"]),
            (&["### BEGIN /etc/grub.d/10_linux ###", "insmod a"], &["a"]),
        ] {
            let g = facts_of(&lines.join("\n"));
            assert_eq!(sorted(&g.modules), all, "{lines:?}");
        }
    }

    /// Three systems beside this one, as `os-prober` finds them.
    const PROBED: [&str; 3] = [
        "\tinsmod part_gpt\n\tinsmod btrfs\n\tsearch --no-floppy --fs-uuid --set=root aa-01\n\
         \tlinux /root/boot/vmlinuz-6.8.5-1.fc44.x86_64 root=UUID=aa-01 ro rootflags=subvol=root\n",
        "\tinsmod part_gpt\n\tinsmod ext2\n\tsearch --no-floppy --fs-uuid --set=root aa-02\n\
         \tlinux /boot/vmlinuz-6.12.9-amd64 root=UUID=aa-02 ro quiet\n",
        "\tinsmod cryptodisk\n\tinsmod luks2\n\tcryptomount -u aa03\n\
         \tlinux /vmlinuz-6.8.0-1-generic root=/dev/mapper/vgubuntu-root ro\n",
    ];

    fn probed(entry: &str) -> String {
        format!(
            "### BEGIN /etc/grub.d/30_os-prober ###\n\
             menuentry 'Other (on /dev/sda2)' --class gnu-linux {{\n{entry}}}\n\
             submenu 'More' {{\nmenuentry 'Other, once more' {{\n{entry}}}\n}}\n\
             ### END /etc/grub.d/30_os-prober ###\n"
        )
    }

    /// Another system on the disk is no sign of anything in this one.  In
    /// Red Hat's family this one's entries aren't in the file; and who wants
    /// the other one at the top gives the script a lower number.
    #[test]
    fn what_os_prober_finds_is_not_this_systems() {
        // autorewritten
        const OWN: &str = "### BEGIN /etc/grub.d/10_linux ###\n";
        const OWN_END: &str = "### END /etc/grub.d/10_linux ###\n";
        assert_eq!(facts_of(&probed(PROBED[0])), GrubFacts::default());
        for (name, path) in [
            ("deb", "boot/grub/grub.cfg"),
            ("ubuefi", "boot/grub/grub.cfg"),
            ("rlvm", "boot/grub2/grub.cfg"),
        ] {
            let backup = fixture::load(name);
            let Small::Bytes(old) = &backup.files[path] else {
                panic!("{name}");
            };
            let old = std::str::from_utf8(old).unwrap();
            assert!(old.contains(OWN) && old.contains(OWN_END), "{name}");
            let layout = |menu: String| {
                let mut b = fixture::load(name);
                b.files.insert(path.into(), Small::Bytes(menu.into()));
                make::make(&facts::read(&b), &Answers::default())
            };
            let good = layout(old.into()).unwrap();
            for entry in PROBED {
                let other = probed(entry);
                // By hand, where there are no entries of this one's, and
                // before the one for the firmware's settings.
                let by_hand = other.replace("30_os-prober", "15_mine");
                for menu in [
                    old.replacen(OWN, &format!("{other}{OWN}"), 1),
                    format!("{old}{other}"),
                    old.replacen(OWN_END, &format!("{OWN_END}{by_hand}"), 1),
                ] {
                    let got = layout(menu).unwrap_or_else(|s| panic!("{name}: {entry}{:?}", s.why));
                    assert_eq!(got, good, "{name}: {entry}");
                }
            }
            // Its own are read as ever, also after a script's part without its
            // end.
            let other = probed(PROBED[1]);
            let cut = other.trim_end().rsplit_once('\n').unwrap().0;
            for (module, code) in [("btrfs", "btrfs"), ("luks2", "luks"), ("zfs", "zfs")] {
                let own = old.replacen(OWN, &format!("{OWN}insmod {module}\n"), 1);
                for menu in [format!("{own}{other}"), format!("{cut}\n{own}{other}")] {
                    assert_eq!(layout(menu).unwrap_err().why.code, code, "{name}");
                }
            }
        }
    }

    #[test]
    fn what_is_no_text_is_refused() {
        assert_eq!(error_of(b"a\n\xff\n"), (2, "\u{fffd}".into()));
        assert_eq!(error_of(b"\n# x\nlinux a\0b\n"), (3, "linux a\0b".into()));
        assert!(scan("x", b"# \xff\n").is_ok());
        // Also in the part of os-prober.
        let other = b"### BEGIN /etc/grub.d/30_os-prober ###\n\xff\n";
        assert_eq!(error_of(other).0, 2);
    }

    #[test]
    fn a_menu_with_too_many_words_is_refused() {
        // autorewritten
        const MANY: &str = "it has too many words";
        type Text = fn(usize) -> String;
        let kinds: [Text; 3] = [
            |n| format!("linux /b {}\n", "a=b ".repeat(n)),
            |n| joined(n, |i| format!("insmod m{i}\n")),
            |n| joined(n, |i| format!("search -u {i}\n")),
        ];
        for text in kinds {
            let menu = |n| format!("menuentry 'A' {{\n{}", text(n));
            facts_of(&format!("{}}}\n", menu(WORDS_MAX)));
            // The next line that counts is the one that is refused.
            let more = menu(WORDS_MAX + 1);
            let next = u32::try_from(more.lines().count()).unwrap() + 1;
            let other = "### BEGIN /etc/grub.d/30_os-prober ###\nx\n### END x ###\n";
            facts_of(&format!("{more}\n# x\n{other}"));
            assert_eq!(
                error_of(format!("{more}}}\n").as_bytes()),
                (next, MANY.into())
            );
            let after = format!("{more}\n# x\n{other}x\n");
            assert_eq!(error_of(after.as_bytes()), (next + 5, MANY.into()));
            // Unless it is no text.
            let harm = format!("{more}\0\n");
            assert_eq!(error_of(harm.as_bytes()), (next, "\0".into()));
        }
        // A file of command lines has the same limit.
        let line = |n| "a ".repeat(n);
        assert!(super::super::conf::cmdline("x", line(WORDS_MAX).as_bytes()).is_ok());
        assert!(super::super::conf::cmdline("x", line(WORDS_MAX + 1).as_bytes()).is_err());
    }

    /// Behind the first entry there is no error: the rest is left out.
    #[test]
    fn too_many_kernels_and_entries_are_cut() {
        // autorewritten
        let kernels = joined(WORDS_MAX + 1, |i| format!("linux /vmlinuz-6.{i}\n"));
        let g = facts_of(&format!("blscfg\n{kernels}"));
        assert_eq!(g.kernels.len(), WORDS_MAX);
        assert!(!g.kernels.contains(&format!("6.{WORDS_MAX}")));

        // The first one is among them, but it isn't in `entries`.
        let entries = joined(WORDS_MAX + 1, |i| format!("menuentry '{i}' {{\n}}\n"));
        let g = facts_of(&entries);
        assert_eq!(g.entries.len(), WORDS_MAX - 1);
        assert_eq!(g.entries[0].0, "1");

        let words = "a ".repeat(WORDS_MAX + 1);
        let g = facts_of(&format!("blscfg\nmenuentry 'A' {{\nlinux /k {words}"));
        assert_eq!(g.entries[0].1.len(), WORDS_MAX);
    }
}
