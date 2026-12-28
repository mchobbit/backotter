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

    fn values(g: &GrubFacts, key: &str) -> Vec<String> {
        let all = g.cmdline.iter().filter(|(k, _)| k == key);
        all.map(|(_, v)| v.clone().unwrap_or_default()).collect()
    }

    #[test]
    fn the_real_ones() {
        let g = real("deb", "boot/grub/grub.cfg");
        assert!(g.modules.contains("part_msdos") && !g.modules.contains("part_gpt"));
        assert_eq!(
            values(&g, "root"),
            ["UUID=5dac49a0-9320-405a-8aea-f90d880a43b0"]
        );
        let ids: Vec<_> = g.fs_uuids.iter().map(String::as_str).collect();
        // `/boot` alone: the root is only in `root=`.
        assert_eq!(ids, ["792b8695-24e4-43bf-8003-0151b424a789"]);
        assert_eq!(g.lang, None);

        let g = real("rlvm", "boot/grub2/grub.cfg");
        assert!(g.modules.contains("part_gpt"));
        assert_eq!(values(&g, "root"), ["/dev/mapper/rl_rocky10--lvm-root"]);
        assert_eq!(
            values(&g, "resume"),
            ["UUID=b045d99f-7cde-44c8-a429-cfdb710efa38"]
        );
        assert_eq!(g.lang, None);

        let g = real("ubuefi", "boot/grub/grub.cfg");
        assert_eq!(g.lang.as_deref(), Some("en_US"));
        let g = real("ubuefi", "boot/efi/EFI/ubuntu/grub.cfg");
        let ids: Vec<_> = g.fs_uuids.iter().map(String::as_str).collect();
        assert_eq!(ids, ["29c1c826-d4e3-460d-bc21-c0c1df419ae1"]);
    }

    #[test]
    fn the_kernels_are_those_of_this_system() {
        let g = real("ubuefi", "boot/grub/grub.cfg");
        let all: Vec<_> = g.kernels.iter().map(String::as_str).collect();
        assert_eq!(all, ["6.8.0-139-generic", "6.8.0-149-generic"]);
        let own = "linux /boot/vmlinuz-6.1.0-9 ro\n";
        let text = format!(
            "### BEGIN /etc/grub.d/10_linux ###\n{own}### END /etc/grub.d/10_linux ###\n\
             ### BEGIN /etc/grub.d/30_os-prober ###\nlinux /boot/vmlinuz-5.4.0-1 ro\n\
             ### END /etc/grub.d/30_os-prober ###\n"
        );
        for text in [&text[..], own] {
            let all = scan("x", text.as_bytes()).unwrap().kernels;
            assert_eq!(all.iter().collect::<Vec<_>>(), ["6.1.0-9"]);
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
        for (name, path) in [
            ("deb", "boot/grub/grub.cfg"),
            ("ubuefi", "boot/grub/grub.cfg"),
            ("rlvm", "boot/grub2/grub.cfg"),
        ] {
            let with = |change: &dyn Fn(&str) -> String| {
                let mut b = fixture::load(name);
                let Small::Bytes(old) = &b.files[path] else {
                    panic!("{name}");
                };
                let new = change(std::str::from_utf8(old).unwrap());
                b.files.insert(path.into(), Small::Bytes(new.into()));
                make::make(&facts::read(&b), &Answers::default())
            };
            let good = with(&|t| t.into()).unwrap();
            for entry in PROBED {
                let own = "### BEGIN /etc/grub.d/10_linux ###\n";
                let first = |t: &str| t.replacen(own, &format!("{}{own}", probed(entry)), 1);
                let last = |t: &str| format!("{t}{}", probed(entry));
                for change in [&first as &dyn Fn(&str) -> String, &last] {
                    let got = with(change).unwrap_or_else(|s| panic!("{name}: {entry}{:?}", s.why));
                    assert_eq!(got, good, "{name}: {entry}");
                }
                // By hand, where there are no entries of this one's, and
                // before the one for the firmware's settings.
                let end = "### END /etc/grub.d/10_linux ###\n";
                let by_hand = probed(entry).replace("30_os-prober", "15_mine");
                let custom = |t: &str| t.replacen(end, &format!("{end}{by_hand}"), 1);
                assert_eq!(with(&custom).unwrap(), good, "{name}: {entry}");
            }
            // Its own are read as ever, also after a script's part without its
            // end.
            for (module, code) in [("btrfs", "btrfs"), ("luks2", "luks"), ("zfs", "zfs")] {
                let own = |t: &str| {
                    let line = "### BEGIN /etc/grub.d/10_linux ###\n";
                    assert!(t.contains(line));
                    let new = t.replacen(line, &format!("{line}insmod {module}\n"), 1);
                    format!("{new}{}", probed(PROBED[1]))
                };
                assert_eq!(with(&own).unwrap_err().why.code, code, "{name}");
                let cut = |t: &str| {
                    let other = probed(PROBED[1]);
                    let other = other.trim_end().rsplit_once('\n').unwrap().0;
                    format!("{other}\n{}", own(t))
                };
                assert_eq!(with(&cut).unwrap_err().why.code, code, "{name}");
            }
        }
    }

    /// A menu in English doesn't say which language it is in.  One that is
    /// cut off, or whose line for it is damaged, doesn't either.
    #[test]
    fn a_language_that_is_missing_is_told_from_none() {
        for (text, lost) in [
            ("menuentry 'A' {\n}\n", false),
            ("blscfg\n", false),
            (
                "set lang=de_DE\ninsmod gettext\nmenuentry 'A' {\n}\n",
                false,
            ),
            ("insmod gettext\nmenuentry 'A' {\n}\n", true),
            ("insmod part_gpt\n", true),
        ] {
            let g = scan("x", text.as_bytes()).unwrap();
            assert_eq!(g.lang_lost(), lost, "{text}");
        }
    }

    #[test]
    fn only_up_to_the_end_of_the_first_entry() {
        let text = b"insmod part_gpt\nsearch --no-floppy --fs-uuid --set=root 11-22\n\
            submenu 'More' {\nmenuentry 'A' --class x {\n\tinsmod luks\n\
            \tsearch --fs-uuid --hint-bios=hd0 aa-bb --set root\n\
            \tlinux /vmlinuz root=UUID=aa 'x=a b' ro\n\tif x; then\n\tfi\n}\n\
            search --fs-uuid cc-dd\nmenuentry 'B' {\ninsmod zfs\nlinux /b root=/dev/b\n}\n}\n";
        let g = scan("x", text).unwrap();
        assert_eq!(g.modules.iter().collect::<Vec<_>>(), ["luks", "part_gpt"]);
        assert_eq!(g.fs_uuids.iter().collect::<Vec<_>>(), ["11-22", "aa-bb"]);
        let words: Vec<_> = g.cmdline.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(words, ["root", "x", "ro"]);
        assert_eq!(values(&g, "x"), ["a b"]);
        // But each further entry's own words, by its name.
        let own = |(name, line): &(String, Cmdline)| {
            let root = line.iter().find(|(k, _)| k == "root");
            (name.clone(), root.and_then(|(_, v)| v.clone()))
        };
        let all: Vec<_> = g.entries.iter().map(own).collect();
        let is = |a: &str, b: &str| (a.to_string(), Some(b.to_string()));
        assert_eq!(all, [is("B", "/dev/b")]);
        let g = scan("x", b"blscfg\nmenuentry 'A' {\nlinux /a root=/dev/a\n}\n").unwrap();
        assert_eq!(
            g.entries.iter().map(own).collect::<Vec<_>>(),
            [is("A", "/dev/a")]
        );
        let g = scan("x", probed(PROBED[0]).as_bytes()).unwrap();
        assert_eq!(g.entries, []);
        // Without its `}` the next one ends it.
        let g = scan(
            "x",
            b"menuentry 'A' {\nlinux /a a\nmenuentry 'B' {\nlinux /b b\n}",
        )
        .unwrap();
        assert_eq!(g.cmdline, [("a".into(), None)]);
    }

    #[test]
    fn a_menu_with_too_many_words_is_refused() {
        let words = "a=b ".repeat(WORDS_MAX);
        let menu = |line: &str| format!("menuentry 'A' {{\n{line}\n}}\n");
        scan("x", menu(&format!("linux /b {words}")).as_bytes()).unwrap();
        let e = scan("x", menu(&format!("linux /b {words} c")).as_bytes()).unwrap_err();
        assert!(e.text.contains("too many words"));
        let module = |i| format!("insmod m{i}\n");
        let modules: Vec<String> = (0..=WORDS_MAX).map(module).collect();
        assert!(scan("x", menu(&modules.concat()).as_bytes()).is_err());
        let line = |n| "a ".repeat(n);
        assert!(super::super::conf::cmdline("x", line(WORDS_MAX).as_bytes()).is_ok());
        assert!(super::super::conf::cmdline("x", line(WORDS_MAX + 1).as_bytes()).is_err());
    }

    /// With the end of its line damaged, the line has the next one's words too.
    #[test]
    fn a_language_that_is_damaged_is_lost() {
        let menu = "menuentry 'A' {\n}\n";
        for (text, lost) in [
            ("set lang=en_US\ninsmod gettext\n", false),
            ("set lang=en_USJ  insmod gettext\n", true),
            ("insmod gettext\n", true),
            ("set root=x\n", false),
        ] {
            let g = scan("x", format!("{text}{menu}").as_bytes()).unwrap();
            assert_eq!(g.lang_lost(), lost, "{text}");
        }
    }

    #[test]
    fn what_is_no_uuid_or_language_is_left_out() {
        let g = scan(
            "x",
            b"search --fs-uuid --set=root $root\nsearch -n -u ab-1 --set\n\
            search --label x\nset lang=$x\nset lang=\"de_DE.UTF-8\"\nset lang=fr\n",
        )
        .unwrap();
        assert_eq!(g.fs_uuids.iter().collect::<Vec<_>>(), ["ab-1"]);
        // It isn't one of GRUB's: digits and a hyphen.
        assert_eq!(g.lang.as_deref(), Some("fr"));
        let long = format!("set lang={}\n", "a".repeat(33));
        assert_eq!(scan("x", long.as_bytes()).unwrap().lang, None);
        assert!(scan("x", b"a\n\xff\n").is_err());
        assert!(scan("x", b"# \xff\n").is_ok());
        assert!(scan("x", b"linux a\0b\n").is_err());
    }

    #[test]
    fn a_loader_entry() {
        let g = scan(
            "x",
            b"title A (1) 10\nversion 1\nlinux /vmlinuz-1\ninitrd /i $tuned\n\
            options root=/dev/a ro $kernelopts\n",
        )
        .unwrap();
        let words: Vec<_> = g.cmdline.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(words, ["root", "ro", "$kernelopts"]);
    }
}
