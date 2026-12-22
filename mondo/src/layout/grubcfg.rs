//! `grub.cfg`, the ESP's small one, and loader entries: words, not a
//! language.

use super::NotUnderstood;
use super::conf::{Cmdline, WORDS_MAX, kernel_word};
use super::tables::{bad, plain, rows};
use std::collections::BTreeSet;

/// From before the first `menuentry` and from that entry: later ones can be
/// other systems'.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GrubFacts {
    /// `insmod`.  Debian names the table's module (`part_msdos`) only in the
    /// entries.
    pub modules: BTreeSet<String>,
    pub fs_uuids: BTreeSet<String>,
    pub cmdline: Cmdline,
    /// The first `set lang=`, before the first entry.
    pub lang: Option<String>,
}

/// # Errors
///
/// It isn't text, or has too many words.
pub fn scan(what: &str, text: &[u8]) -> Result<GrubFacts, NotUnderstood> {
    let mut out = GrubFacts::default();
    // Until the first entry, in it, after it.
    let (mut before, mut inside) = (true, false);
    for row in rows(what, text) {
        let (n, line) = row?;
        let most = out.modules.len().max(out.fs_uuids.len());
        if most.max(out.cmdline.len()) > WORDS_MAX {
            return Err(bad(what, n, "it has too many words"));
        }
        let mut words = line.split_ascii_whitespace();
        let first = words.next().unwrap_or_default();
        match first {
            // `submenu` holds entries: the first is still to come, unless
            // there was one.
            "menuentry" if before => (before, inside) = (false, true),
            "menuentry" | "submenu" | "}" if !before => inside = false,
            _ => {}
        }
        if !before && !inside {
            break;
        }
        match first {
            "insmod" => out.modules.extend(words.next().map(unquoted)),
            "search" if line.contains("--fs-uuid") || words.clone().any(|w| w == "-u") => {
                // Its place among the options isn't fixed, and `--set` and
                // `--hint` can have a word of their own.
                let ids = words.filter(|w| !w.starts_with('-'));
                out.fs_uuids.extend(ids.filter_map(uuid).next_back());
            }
            "search.fs_uuid" => out.fs_uuids.extend(words.next().and_then(uuid)),
            // The kernel's own name first.
            "linux" | "linux16" | "linuxefi" => {
                out.cmdline
                    .extend(options(line.split_at(first.len()).1).into_iter().skip(1));
            }
            "options" => out.cmdline.extend(options(line.split_at(first.len()).1)),
            "set" => {
                let rest = line.split_at(first.len()).1.trim_ascii_start();
                if let Some(v) = rest.strip_prefix("kernelopts=") {
                    let v = v.trim_ascii();
                    let bare = v.strip_prefix('"').and_then(|v| v.strip_suffix('"'));
                    out.cmdline.extend(options(bare.unwrap_or(v)));
                } else if let (true, Some(v)) = (before, rest.strip_prefix("lang=")) {
                    if out.lang.is_none() {
                        out.lang = language(&unquoted(v.trim_ascii()));
                    }
                }
            }
            _ => {}
        }
    }
    Ok(out)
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
    use crate::layout::Small;
    use crate::layout::gather::fixture;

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
