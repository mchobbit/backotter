use super::redactor::Redactor;
use super::scrub::contains_word;
use super::seal::Sealer;
use super::shapes::UNABLE;
use super::spans::is_alnum;
use super::tables::{GENERIC_LABELS, release_label, sysupdate_slot_label};
use super::{Edge, Entry, Kind, Sub};
use crate::report::udev_encode;

impl Sealer {
    pub(super) fn label(&mut self, l: &str, hosts: &[String]) {
        let low = l.to_ascii_lowercase();
        let stem = low.trim_end_matches(|c: char| c.is_ascii_digit() || c == '*');
        // md's array name, "host:0": named through its host.
        let host_part = l
            .rsplit_once(':')
            .filter(|(_, n)| n.bytes().all(|c| c.is_ascii_digit()))
            .map(|(h, _)| h);
        if let Some(h) = host_part {
            if hosts.iter().any(|x| x == h) && self.word_sub(h) {
                return;
            }
            if self.generic_host(h) {
                self.kept(Kind::Label, l, "an md array named after a default hostname");
                return;
            }
        }
        // md's array name, "host:name" with a name that isn't a number
        // (Anaconda's localhost.localdomain:pv00): load gives md the two
        // parts apart (--homehost, --name), so the pseudonym keeps them
        // apart.  The name after the host is a label like any other.
        let parts = l
            .split_once(':')
            .filter(|_| self.c.md_labels.contains(l))
            .filter(|(h, n)| {
                let host_like = h.bytes().next().is_some_and(|c| c.is_ascii_alphabetic())
                    && h.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'));
                let name_like = !n.is_empty()
                    && n.bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'-'));
                host_like
                    && name_like
                    && !n.bytes().all(|c| c.is_ascii_digit())
                    && !hosts.iter().any(|x| contains_word(n, x))
            });
        if let Some((h, n)) = parts {
            if !self.generic_host(h) {
                self.name(Kind::Hostname, h, "host");
            }
            self.label(n, hosts);
            let pseudo = |r: &Redactor, k: Kind, o: &str| {
                r.entries
                    .iter()
                    .find(|e| e.kind == k && e.original == o)
                    .map_or(o.to_string(), |e| e.pseudonym.clone())
            };
            let to = format!(
                "{}:{}",
                pseudo(&self.r, Kind::Hostname, h),
                pseudo(&self.r, Kind::Label, n)
            );
            self.whole(Kind::Label, l, &to);
            return;
        }
        if hosts
            .iter()
            .any(|h| contains_word(l, h) && self.word_sub(h))
        {
            return;
        }
        if GENERIC_LABELS.contains(&stem)
            || GENERIC_LABELS.contains(&low.as_str())
            || self.c.os_words.contains(stem)
            || release_label(&low)
            || sysupdate_slot_label(&low)
        {
            self.kept(Kind::Label, l, "a default name");
            return;
        }
        if self.c.pool_labels.contains(l) {
            self.kept(Kind::Label, l, "a ZFS pool's name, part of the layout");
            return;
        }
        self.name(Kind::Label, l, "label");
    }

    /// Whether the name ORIG is replaced wherever it is a word (`name`).
    fn wordy(&self, kind: Kind, orig: &str) -> bool {
        let min = if kind == Kind::Hostname { 3 } else { 4 };
        orig.len() >= min
            && !self.c.vocab.contains(orig)
            && !self.c.os_words.contains(&orig.to_ascii_lowercase())
    }

    /// A name: hostname, label, user or serial.  As a word where it's long
    /// enough to be safe and isn't a word the dump uses for itself; else
    /// only as a whole value and in the places such names go (LABEL=,
    /// by-label/, /home/).
    pub(super) fn name(&mut self, kind: Kind, orig: &str, tag: &'static str) {
        if self
            .r
            .entries
            .iter()
            .any(|e| e.kind == kind && e.original == orig)
        {
            return;
        }
        if kind == Kind::Serial && orig.trim().len() < 4 {
            self.kept(kind, orig, "too short to identify anything");
            return;
        }
        let upper = !orig.bytes().any(|c| c.is_ascii_lowercase())
            && orig.bytes().any(|c| c.is_ascii_uppercase());
        let dash = orig.contains('-');
        // A label with a double quote or a backslash keeps a double quote
        // in its pseudonym: as a GPT name, load sets it after the sfdisk
        // script, which can't hold it (OG4 H-1), and the redacted dump's
        // plan must be the original's (bugreport::check_plan).
        let quote = kind == Kind::Label && orig.contains(['"', '\\']);
        // So does a label's text that isn't ASCII, or was read with U+FFFD
        // for bytes that aren't UTF-8: load refuses such a FAT label, and
        // such a label that fstab names (load/misread.rs), so the redacted
        // dump's plan must have one too.
        let odd = match kind {
            Kind::Label if orig.contains('\u{fffd}') => Some('\u{fffd}'),
            Kind::Label if !orig.is_ascii() => Some('\u{e9}'),
            _ => None,
        };
        let p = self.next(tag, |n| {
            let base = if dash {
                format!("{tag}-{n}")
            } else {
                format!("{tag}{n}")
            };
            let base = if upper {
                base.to_ascii_uppercase()
            } else {
                base
            };
            let base = match odd {
                Some(c) => format!("{base}{c}"),
                None => base,
            };
            vec![if quote { format!("{base}\"") } else { base }]
        });
        let pseudo = p[0].clone();
        self.entry(kind, orig, &pseudo);
        let wordy = self.wordy(kind, orig);
        if wordy {
            self.sub(orig, &pseudo, Edge::Word);
            self.name_bin(orig, &pseudo);
        } else {
            self.whole(kind, orig, &pseudo);
        }
        if kind == Kind::Serial && wordy {
            let trimmed = orig.trim();
            self.sub(trimmed, &pseudo, Edge::Word);
            self.sub(trimmed, &pseudo, Edge::Left);
            let collapsed = trimmed
                .split(' ')
                .filter(|w| !w.is_empty())
                .collect::<Vec<_>>();
            // In a blob as a firmware writes it: trimmed, its runs of
            // spaces as one (EDK2's BmEliminateExtraSpaces, in the
            // description of a disk's own boot entry), and as udev's
            // by-id link has it (a kernel command line in optional data).
            for f in [
                trimmed.to_string(),
                collapsed.join(" "),
                collapsed.join("_"),
                trimmed.replace(' ', "_"),
            ] {
                if f != orig {
                    self.name_bin(&f, &pseudo);
                }
            }
            if orig.contains(' ') {
                // In text as udev's by-id link has it: each run of spaces
                // as one _ (udev_replace_whitespace), and each space as
                // one; and with each run as one space, as a firmware's
                // boot entry has it (the dump's `description` of the
                // entry, beside its UTF-16 in the load option).  As its
                // stand-in in a blob (`name_bin` above), not the
                // pseudonym: that maps back to the serial with its
                // spaces, so the redacted dump wouldn't map back to the
                // form (`bugreport::check_plan`).
                let mut text_forms = vec![collapsed.join("_"), trimmed.replace(' ', "_")];
                if collapsed.join(" ") != trimmed {
                    text_forms.push(collapsed.join(" "));
                }
                for f in text_forms {
                    let t = self
                        .r
                        .bin_text
                        .iter()
                        .find(|(x, _)| *x == f)
                        .map_or_else(|| pseudo.replace(' ', "_"), |(_, t)| t.clone());
                    self.sub(f, t, Edge::Word);
                }
            }
        }
        if dash && wordy {
            // device-mapper doubles a name's dashes: vg-name--x becomes vg--name--x.
            self.sub(
                orig.replace('-', "--"),
                pseudo.replace('-', "--"),
                Edge::Word,
            );
            // A kernel command line's /dev/mapper/ path in a load option.
            self.name_bin(&orig.replace('-', "--"), &pseudo.replace('-', "--"));
        }
        match kind {
            Kind::Label => {
                // A /dev/disk/by-label or by-partlabel link's name: udev's
                // encoding first (where unredact takes a link back to), then
                // the space, slash and backslash alone, as before.
                let esc = |s: &str| {
                    s.replace('\\', "\\x5c")
                        .replace(' ', "\\x20")
                        .replace('/', "\\x2f")
                };
                for pre in [
                    "LABEL=",
                    "PARTLABEL=",
                    "by-label/",
                    "by-partlabel/",
                    "label=",
                    "partlabel=",
                ] {
                    let forms = if pre.starts_with("by-") {
                        vec![
                            (udev_encode(orig), udev_encode(&pseudo)),
                            (esc(orig), esc(&pseudo)),
                        ]
                    } else {
                        vec![(orig.to_string(), pseudo.clone())]
                    };
                    for (f, t) in forms {
                        self.sub(format!("{pre}{f}"), format!("{pre}{t}"), Edge::Word);
                        self.sub(format!("{pre}\"{f}\""), format!("{pre}\"{t}\""), Edge::Any);
                        // In a blob (root=LABEL= in a load option's
                        // optional data): a wordy name's own forms have
                        // it there (`name_bin`, and the udev form below),
                        // a short one has it only here.
                        if !wordy {
                            self.name_bin_after(pre, &f, &t, Some(Edge::Word));
                            self.name_bin_after(&format!("{pre}\""), &f, &t, Some(Edge::Right));
                        }
                    }
                }
                if wordy && udev_encode(orig) != orig {
                    self.name_bin(&udev_encode(orig), &udev_encode(&pseudo));
                }
                // FreeBSD's /dev/gpt/, /dev/label/ and /dev/ufs/ nodes of
                // it, as GEOM mangles it (my%20disk): fstab's specs and
                // geli's names hold that form, which isn't the name.  Also
                // where only the pseudonym's node isn't the plain name
                // (`Quuxly\data` is gpt/Quuxly\data, its pseudonym
                // `label2"` gpt/label2%22).  `run` adds them once every
                // label is known (`Sealer::nodes`).
                let gpt = crate::other::freebsd::gpt_node;
                let geom = crate::other::freebsd::glabel_node;
                for pre in ["gpt/", "label/", "ufs/"] {
                    let node = |n: &str| {
                        if pre == "gpt/" {
                            gpt(n)
                        } else {
                            geom(pre, n.as_bytes())
                        }
                    };
                    if let (Some(f), Some(t)) = (node(orig), node(&pseudo)) {
                        if f != format!("{pre}{orig}") || t != format!("{pre}{pseudo}") {
                            // A GELI metadata backup's name of a gpt/
                            // node (geli init -B's gpt_NODE.eli), as load's
                            // boot stage names it.
                            if pre == "gpt/" {
                                self.nodes.push((f.replace('/', "_"), t.replace('/', "_"), orig.to_string()));
                            }
                            self.nodes.push((f, t, orig.to_string()));
                        }
                    }
                }
                // Report-bug's free text names a label in other forms too:
                // in a JSON string, shell-quoted (a plan's or a log's
                // command), as fstab and mountinfo escape it, as udev
                // encodes it.  Only where the form is another string.
                // Each becomes the pseudonym in the same form (the
                // pseudonym itself, unless it has a double quote).
                if wordy {
                    let json = |s: &str| {
                        let mut j = String::new();
                        crate::json::escape(s, &mut j);
                        j[1..j.len() - 1].to_string()
                    };
                    let forms: [fn(&str) -> String; 3] =
                        [crate::load::shell_quote, octal_escape, udev_encode];
                    let pairs: Vec<(String, String)> = std::iter::once((json(orig), json(&pseudo)))
                        .chain(forms.iter().map(|f| (f(orig), f(&pseudo))))
                        .collect();
                    for (f, t) in pairs {
                        if f != orig {
                            self.text_form(f, t, Edge::Word);
                        }
                    }
                }
            }
            Kind::User => {
                // Edge::Right: a home directory inside another path too (a
                // ZFS dataset rpool/home/USER or zroot/home/USER, FreeBSD's
                // /usr/home/USER), where a name too short to be wordy has
                // no other sub (RustAudit1 H5-02).
                self.sub(
                    format!("/home/{orig}"),
                    format!("/home/{pseudo}"),
                    Edge::Right,
                );
                // The same in a btrfs subvolume's path and in udisks' mount
                // points.
                for pre in ["@home/", "/media/"] {
                    self.sub(
                        format!("{pre}{orig}"),
                        format!("{pre}{pseudo}"),
                        Edge::Right,
                    );
                }
                if !wordy {
                    self.name_bin_after("/home/", orig, &pseudo, Some(Edge::Right));
                }
                self.sub(
                    format!("USERDATA/{orig}_"),
                    format!("USERDATA/{pseudo}_"),
                    Edge::Any,
                );
            }
            _ => {}
        }
    }

    pub(super) fn path(&mut self, kind: Kind, orig: &str) {
        if self
            .r
            .entries
            .iter()
            .any(|e| e.kind == kind && e.original == orig)
        {
            return;
        }
        if kind == Kind::KeyFile && orig.starts_with("/run/keystore/") {
            self.kept(
                kind,
                orig,
                "Ubuntu's ZFS keystore, the same on every install",
            );
            return;
        }
        let pseudo = if kind == Kind::KeyFile {
            // The directory stays (it says where a key lives: in the
            // restored tree, or on a stick); the file's name goes, wherever
            // load puts the file.
            let (dir, base) = orig.rsplit_once('/').unwrap_or(("", orig));
            let ext = base
                .rsplit_once('.')
                .map(|(_, e)| format!(".{e}"))
                .filter(|e| e.len() <= 5)
                .unwrap_or_default();
            let p = self.next("keyfile", |n| vec![format!("keyfile{n}{ext}")]);
            if base.len() >= 3 {
                self.sub(format!("/{base}"), format!("/{}", p[0]), Edge::Right);
            }
            format!("{dir}/{}", p[0])
        } else {
            self.next("secret", |n| vec![format!("REDACTED{n}")])[0].clone()
        };
        self.entry(kind, orig, &pseudo);
        // `part`, a repository, isn't in `partition`.
        let edge = if orig.bytes().all(is_alnum) {
            Edge::Word
        } else {
            Edge::Any
        };
        self.sub(orig, &pseudo, edge);
        self.quoted(orig, &pseudo, edge);
        self.name_bin(orig, &pseudo);
    }

    /// `sub` for ORIG as it is between a shell's single quotes and in a
    /// JSON string (or `{:?}`'s, or in one that holds one), where a quote or
    /// a backslash in it is written another way: how a report has load's
    /// arguments.
    fn quoted(&mut self, orig: &str, pseudo: &str, edge: Edge) {
        let json = |s: &str| {
            let mut j = String::new();
            crate::json::escape(s, &mut j);
            j[1..j.len() - 1].to_string()
        };
        let shell = |s: &str| s.replace('\'', "'\\''");
        self.text_form(shell(orig), shell(pseudo), edge);
        self.text_form(json(orig), json(pseudo), edge);
        self.text_form(json(&json(orig)), json(&json(pseudo)), edge);
    }

    /// A value too short to replace wherever it appears (an sftp folder,
    /// `/zelda`), replaced in FORMS only: [before, the value as written
    /// there, after], each with the value's pseudonym (a secret's, the
    /// one it has as a path when it has one) between the same two.  A
    /// server's bare name (`//nas`, `nas:/`) and a login name (`amy@`) alike,
    /// unless it is replaced as a word already.
    pub(super) fn keyed(&mut self, kind: Kind, orig: &str, forms: &[[String; 3]]) {
        let tag = match kind {
            Kind::Hostname => "host",
            Kind::User => "user",
            _ => "secret",
        };
        if tag != "secret" {
            if kind == Kind::Hostname && self.generic_host(orig) {
                self.kept(kind, orig, "an installer's or the system's default");
                return;
            }
            if self.word_sub(orig) || self.c.os_words.contains(&orig.to_ascii_lowercase()) {
                return;
            }
        }
        let pseudo = match self
            .r
            .entries
            .iter()
            .find(|e| e.kind == kind && e.original == orig)
        {
            Some(e) => e.pseudonym.clone(),
            None => {
                let p = self.next(tag, |n| {
                    vec![if tag == "secret" {
                        format!("REDACTED{n}")
                    } else {
                        format!("{tag}{n}")
                    }]
                })[0]
                    .clone();
                self.entry(kind, orig, &p);
                p
            }
        };
        if tag != "secret" {
            // A name's way back is its pseudonym alone: that of " by user1"
            // would take " by user10" with it.
            self.whole(kind, orig, &pseudo);
        }
        for [before, value, after] in forms {
            // `amy@nas`: each side's form leaves the '@' to the other.
            let (after, edge) = match (before.as_str(), after.as_str()) {
                (_, a) if tag == "secret" => (a, Edge::Right),
                ("", "@") | ("@", "") => ("", Edge::Login),
                ("", ":/") => (":/", Edge::Login),
                ("", ",") => ("", Edge::List),
                // A folder there may be named after the user too.
                ("/media/", "") => ("", Edge::Right),
                (_, "") => ("", Edge::Name),
                (_, a) => (a, Edge::Left),
            };
            let from = format!("{before}{value}{after}");
            let to = format!("{before}{pseudo}{after}");
            if tag == "secret" {
                self.sub(from, to, edge);
            } else {
                self.text_form(from, to, edge);
            }
        }
    }

    /// An IP address with the words mount.cifs prints right after it.
    pub(super) fn unspaced(&mut self, ip: &str) {
        if ip.contains('@') {
            return;
        }
        let entry = self.r.entries.iter().find(|e| e.original == ip);
        if let Some(p) = entry.map(|e| e.pseudonym.clone()) {
            let (from, to) = (format!("{ip}{UNABLE}"), format!("{p}{UNABLE}"));
            self.sub(from, to, Edge::Left);
        }
    }

    /// A repository's login name or server ORIG where it stands as one,
    /// with the pseudonym `name` gave it, or a new one (one of bko-holt's
    /// own words has no `Ident::Name`); one kept everywhere has none.
    /// ANYWHERE: such a word also wherever `Edge::Own` fits, but in no JSON
    /// key.
    pub(super) fn login(&mut self, kind: Kind, orig: &str, anywhere: bool) {
        if self.r.kept.iter().any(|(k, w, _)| *k == kind && w == orig) {
            return;
        }
        let (edge, tag) = if kind == Kind::User {
            (Edge::User, "user")
        } else {
            (Edge::Server, "host")
        };
        let entry = |e: &&Entry| e.kind == kind && e.original == orig;
        let known = self.r.entries.iter().find(entry);
        let p = if let Some(e) = known {
            e.pseudonym.clone()
        } else {
            let p = self.next(tag, |n| vec![format!("{tag}{n}")])[0].clone();
            self.entry(kind, orig, &p);
            p
        };
        self.sub(orig, &p, edge);
        if anywhere && self.wordy(kind, orig) {
            self.r.subs.push(Sub {
                from: orig.to_string(),
                to: p.clone(),
                edge: Edge::Own,
                in_keys: false,
                maps_back: false,
            });
        }
        // `HYRULE\zelda` is no word, wherever it stands.
        let edge = if orig.contains('\\') {
            Edge::Word
        } else {
            edge
        };
        self.quoted(orig, &p, edge);
        // Nor is its start a server's name, as a text's URL is read
        // (`Collector::learn_text`): `//HYRULE` begins before it.
        if kind == Kind::User && orig.contains(['\\', '%']) {
            self.quoted(&format!("//{orig}"), &format!("//{p}"), Edge::Word);
        }
    }

    /// A string to strip: `stripped1`, `stripped2`... anywhere it appears.
    pub(super) fn strip(&mut self, orig: &str) {
        let p = self.next("stripped", |n| vec![format!("stripped{n}")])[0].clone();
        self.entry(Kind::Id, orig, &p);
        self.r.stripped.push(p.clone());
        self.name_bin(orig, &p);
        // A key file's folder holds it: the file's name alone is replaced
        // then (`path`), not the whole path, which keeps the folder.
        self.r
            .subs
            .retain(|s| !(s.edge == Edge::Any && s.to.contains("/keyfile") && s.to.contains(orig)));
        // In values and text wherever it is, but never in an object key:
        // bko-holt's keys are its own words, not the user's.  Inside words
        // as well where it is a name that is replaced as a word.
        let any = |s: &Sub| s.from == orig && s.edge == Edge::Any;
        if !self.r.subs.iter().any(any) {
            self.r.subs.push(Sub {
                from: orig.to_string(),
                to: p,
                edge: Edge::Any,
                in_keys: false,
                maps_back: true,
            });
        }
    }
}

/// A name as fstab and the kernel's mountinfo escape it: space, tab,
/// newline and backslash as octal.
fn octal_escape(s: &str) -> String {
    s.replace('\\', "\\134")
        .replace(' ', "\\040")
        .replace('\t', "\\011")
        .replace('\n', "\\012")
}
