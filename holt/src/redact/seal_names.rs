//! The pseudonyms of names, and the forms each name is replaced in: labels,
//! hostnames, login names, serials, addresses, paths and strings to strip.
//! (`seal_ids.rs` has those of ids.)  `Sealer::run` calls these for each name
//! the `Collector` found.
//!
//! Each name gets one pseudonym, a word for its kind and a number N that counts
//! up, and an entry that says so; `Sealer::next` passes over a pseudonym that
//! the input holds already:
//! - `name`: hostN, labelN, userN, serialN, addressN, nameN, in the original's
//!   style (`numbered_like`)
//! - `path`: a key file's folder and keyfileN.EXT; REDACTEDN for a secret
//! - `keyed`: hostN, userN or REDACTEDN, only beside a text that says what the
//!   value is
//! - `strip`: strippedN
//!
//! A label that holds a hostname has none of its own.  A name that identifies
//! no one is `kept`, with a reason for the summary.
//!
//! A form is replaced
//! - in text, where its `Edge` fits (`sub`; `text_form` is one that `unredact`
//!   doesn't give back);
//! - only as the whole value of one of its kind's keys (`whole`);
//! - in a blob, by a stand-in of its own length (`name_bin`).

use super::scrub::contains_word;
use super::seal::Sealer;
use super::shapes::UNABLE;
use super::tables::{GENERIC_LABELS, release_label, sysupdate_slot_label};
use super::{Edge, Entry, Kind, Sub};
use crate::report::udev_encode;

impl Sealer {
    /// A label of a filesystem, a partition or an md array.  HOSTS: the
    /// hostnames that have a pseudonym; a label that holds one is replaced
    /// through it, where the hostname is replaced as a word.
    pub(super) fn label(&mut self, l: &str, hosts: &[String]) {
        // autorewritten
        // md's array name, "host:0": named through its host.
        let numbered = l
            .rsplit_once(':')
            .filter(|(_, number)| number.bytes().all(|c| c.is_ascii_digit()));
        if let Some((host, _)) = numbered {
            if hosts.iter().any(|h| h == host) && self.word_sub(host) {
                return;
            }
            if self.generic_host(host) {
                self.kept(Kind::Label, l, "an md array named after a default hostname");
                return;
            }
        }
        if let Some((host, name)) = self.md_host_and_name(l, hosts) {
            self.md_label(l, host, name, hosts);
            return;
        }
        // Rocky's volume group "rl_HOST": the hostname is replaced in it.
        if hosts
            .iter()
            .any(|h| contains_word(l, h) && self.word_sub(h))
        {
            return;
        }
        match self.why_label_stays(l) {
            Some(why) => self.kept(Kind::Label, l, why),
            None => self.name(Kind::Label, l, "label"),
        }
    }

    /// The two parts of L, md's array name "host:name" with a name that isn't
    /// a number (Anaconda's localhost.localdomain:pv00).  None for any other
    /// label (a colon outside md is part of the label), and where the name
    /// holds one of HOSTS, which is replaced in it where it is a word.
    fn md_host_and_name<'a>(&self, l: &'a str, hosts: &[String]) -> Option<(&'a str, &'a str)> {
        // autorewritten
        if !self.c.md_labels.contains(l) {
            return None;
        }
        let (host, name) = l.split_once(':')?;
        let only = |s: &str, marks: &[u8]| {
            s.bytes()
                .all(|c| c.is_ascii_alphanumeric() || marks.contains(&c))
        };
        let host_like = host.starts_with(|c: char| c.is_ascii_alphabetic()) && only(host, b".-");
        // An empty name counts as a number here.
        let number = name.bytes().all(|c| c.is_ascii_digit());
        let name_like = only(name, b"_.-") && !number;
        (host_like && name_like && !hosts.iter().any(|h| contains_word(name, h)))
            .then_some((host, name))
    }

    /// L, md's "HOST:NAME": load gives md the two parts apart (--homehost,
    /// --name), so the pseudonym keeps them apart.  The name after the host is
    /// a label like any other; a part that is kept stands for itself.
    fn md_label(&mut self, l: &str, host: &str, name: &str, hosts: &[String]) {
        // autorewritten
        if !self.generic_host(host) {
            self.name(Kind::Hostname, host, "host");
        }
        self.label(name, hosts);
        let now = |kind: Kind, part: &str| {
            let mut entries = self.r.entries.iter();
            entries
                .find(|e| e.kind == kind && e.original == part)
                .map_or_else(|| part.to_string(), |e| e.pseudonym.clone())
        };
        let to = format!("{}:{}", now(Kind::Hostname, host), now(Kind::Label, name));
        self.whole(Kind::Label, l, &to);
    }

    /// Why the label L is kept: it identifies no one, or is a pool's name.
    fn why_label_stays(&self, l: &str) -> Option<&'static str> {
        // autorewritten
        let low = l.to_ascii_lowercase();
        // swap0, EFI*: `GENERIC_LABELS` has them without the end.
        let stem = low.trim_end_matches(|c: char| c.is_ascii_digit() || c == '*');
        if GENERIC_LABELS.contains(&stem)
            || GENERIC_LABELS.contains(&low.as_str())
            || self.c.os_words.contains(stem)
            || release_label(&low)
            || sysupdate_slot_label(&low)
        {
            Some("a default name")
        } else if self.c.pool_labels.contains(l) {
            Some("a ZFS pool's name, part of the layout")
        } else {
            None
        }
    }
}

impl Sealer {
    /// A name: hostname, label, login name, serial or address; its pseudonym
    /// is TAG and a number (`numbered_like`).  Where it is safe as a word
    /// (`is_safe_word`) it is replaced as one, everywhere, and in the forms
    /// other programs give it; else only as a whole value and in the places
    /// such names go (LABEL=, by-label/, /home/).
    pub(super) fn name(&mut self, kind: Kind, orig: &str, tag: &'static str) {
        // autorewritten
        let is_known = |e: &Entry| e.kind == kind && e.original == orig;
        if self.r.entries.iter().any(is_known) {
            return;
        }
        if kind == Kind::Serial && orig.trim().len() < 4 {
            self.kept(kind, orig, "too short to identify anything");
            return;
        }
        let pseudo = &self.next(tag, |n| vec![numbered_like(kind, orig, tag, n)])[0];
        self.entry(kind, orig, pseudo);

        let word = self.is_safe_word(kind, orig);
        if word {
            self.sub(orig, pseudo, Edge::Word);
            self.name_bin(orig, pseudo);
            if kind == Kind::Serial {
                self.serial_forms(orig, pseudo);
            }
            if orig.contains('-') {
                // device-mapper doubles a name's dashes: vg-data is vg--data.
                // In a blob: a kernel command line's /dev/mapper/ path in a
                // load option.
                let (from, to) = (orig.replace('-', "--"), pseudo.replace('-', "--"));
                self.name_bin(&from, &to);
                self.sub(from, to, Edge::Word);
            }
        } else {
            self.whole(kind, orig, pseudo);
        }
        match kind {
            Kind::Label => {
                self.label_places(orig, pseudo, word);
                if word {
                    self.label_encodings(orig, pseudo);
                }
                self.geom_nodes(orig, pseudo);
            }
            Kind::User => self.user_places(orig, pseudo, word),
            _ => {}
        }
    }

    /// Whether ORIG can be replaced wherever it is a word: long enough, and
    /// no word the dump uses for itself (its keys, its system's name).
    fn is_safe_word(&self, kind: Kind, orig: &str) -> bool {
        let shortest = if kind == Kind::Hostname { 3 } else { 4 };
        orig.len() >= shortest
            && !self.c.vocab.contains(orig)
            && !self.c.os_words.contains(&orig.to_ascii_lowercase())
    }

    /// The other forms of a serial that is replaced as a word: trimmed, and
    /// with its spaces as firmware and udev write them.
    fn serial_forms(&mut self, orig: &str, pseudo: &str) {
        // autorewritten
        let trimmed = orig.trim();
        self.sub(trimmed, pseudo, Edge::Word);
        // FreeBSD's DISK-SERIALp2.
        self.sub(trimmed, pseudo, Edge::Left);

        let words: Vec<&str> = trimmed.split(' ').filter(|w| !w.is_empty()).collect();
        // A firmware's boot entry: runs of spaces as one (EDK2's
        // BmEliminateExtraSpaces, in the description of a disk's own entry).
        let firmware = words.join(" ");
        // udev's by-id link: each run of spaces as one _
        // (udev_replace_whitespace), and each space as one.
        let link = words.join("_");
        let link_each = trimmed.replace(' ', "_");

        // In a blob: the description itself, and the link on a kernel command
        // line in a load option's optional data.
        for form in [trimmed, &firmware, &link, &link_each] {
            if form != orig {
                self.name_bin(form, pseudo);
            }
        }
        if !orig.contains(' ') {
            return;
        }
        // In text: links, and the dump's `description` of a boot entry, beside
        // its UTF-16 in the load option.  As the form's stand-in in a blob, not
        // the pseudonym: that maps back to the serial with its spaces, so the
        // redacted dump wouldn't map back to the form
        // (`bugreport::check_plan`).
        let mut in_text = vec![link, link_each];
        if firmware != trimmed {
            in_text.push(firmware);
        }
        for form in in_text {
            let mut standins = self.r.bin_text.iter();
            let to = standins
                .find(|(from, _)| *from == form)
                .map_or(pseudo, |(_, to)| to)
                .to_string();
            self.sub(form, to, Edge::Word);
        }
    }

    /// A label where something before it says it is one: in a spec, bare or in
    /// double quotes, and as a /dev/disk/by-label or by-partlabel link's name.
    fn label_places(&mut self, orig: &str, pseudo: &str, word: bool) {
        // autorewritten
        let places = [
            "LABEL=",
            "PARTLABEL=",
            "by-label/",
            "by-partlabel/",
            "label=",
            "partlabel=",
        ];
        for before in places {
            // A link's name in udev's encoding first (where unredact takes a
            // link back to), then with only its space, slash and backslash
            // escaped.
            let written: &[fn(&str) -> String] = if before.starts_with("by-") {
                &[udev_encode, link_escape]
            } else {
                &[str::to_string]
            };
            let quoted = format!("{before}\"");
            for write in written {
                let (from, to) = (&write(orig), &write(pseudo));
                self.sub_between(before, [from, to], "", Edge::Word);
                self.sub_between(&quoted, [from, to], "\"", Edge::Any);
                // In a blob (root=LABEL= in a load option's optional data) a
                // word is replaced wherever it is (`name`,
                // `label_encodings`), any other label only here.
                if !word {
                    self.name_bin_after(before, from, to, Some(Edge::Word));
                    self.name_bin_after(&quoted, from, to, Some(Edge::Right));
                }
            }
        }
    }

    /// A label that is replaced as a word, in the other forms report-bug's
    /// free text has it in: in a JSON string, shell-quoted (a plan's or a
    /// log's command), as fstab and mountinfo escape it, as udev encodes it
    /// (in a blob too).  Only where the form is another string.  Each becomes
    /// the pseudonym in the same form (the pseudonym itself, unless it has a
    /// double quote or isn't ASCII).
    fn label_encodings(&mut self, orig: &str, pseudo: &str) {
        // autorewritten
        let link = udev_encode(orig);
        if link != orig {
            self.name_bin(&link, &udev_encode(pseudo));
        }
        let encodings: [fn(&str) -> String; 4] = [
            json_escape,
            crate::load::shell_quote,
            octal_escape,
            udev_encode,
        ];
        for encode in encodings {
            let from = encode(orig);
            if from != orig {
                self.text_form(from, encode(pseudo), Edge::Word);
            }
        }
    }

    /// FreeBSD's /dev/gpt/, /dev/label/ and /dev/ufs/ nodes of a label, as
    /// GEOM mangles it (my%20disk): fstab's specs and geli's names hold that
    /// form, which isn't the name.  Also where only the pseudonym's node isn't
    /// the plain name (`Quuxly\data` is gpt/Quuxly\data, its pseudonym
    /// `label2"` gpt/label2%22).  `run` adds them once every label is known
    /// (`Sealer::nodes`).
    fn geom_nodes(&mut self, orig: &str, pseudo: &str) {
        // autorewritten
        use crate::other::freebsd::{glabel_node, gpt_node};
        for before in ["gpt/", "label/", "ufs/"] {
            let gpt = before == "gpt/";
            let node = |name: &str| {
                if gpt {
                    gpt_node(name)
                } else {
                    glabel_node(before, name.as_bytes())
                }
            };
            let (Some(from), Some(to)) = (node(orig), node(pseudo)) else {
                continue;
            };
            if from == format!("{before}{orig}") && to == format!("{before}{pseudo}") {
                continue;
            }
            if gpt {
                // A GELI metadata backup's name of a gpt/ node (geli init
                // -B's gpt_NODE.eli), as load's boot stage names it.
                let backup = |node: &str| node.replace('/', "_");
                self.nodes
                    .push((backup(&from), backup(&to), orig.to_string()));
            }
            self.nodes.push((from, to, orig.to_string()));
        }
    }

    /// A login name where a path or a dataset is named after it: one that
    /// isn't safe as a word has no other sub in text (`RustAudit1` H5-02).
    fn user_places(&mut self, orig: &str, pseudo: &str, word: bool) {
        // autorewritten
        let places = [
            // Edge::Right: inside another path too (a ZFS dataset
            // rpool/home/USER or zroot/home/USER, FreeBSD's /usr/home/USER).
            ("/home/", "", Edge::Right),
            // A btrfs subvolume's path.
            ("@home/", "", Edge::Right),
            // udisks' mount points.
            ("/media/", "", Edge::Right),
            // Ubuntu's dataset for a home, USERDATA/USER_ID.
            ("USERDATA/", "_", Edge::Any),
        ];
        for (before, after, edge) in places {
            self.sub_between(before, [orig, pseudo], after, edge);
        }
        if !word {
            self.name_bin_after("/home/", orig, pseudo, Some(Edge::Right));
        }
    }

    /// `sub` of FROM by TO, only between BEFORE and AFTER, which stay.
    fn sub_between(&mut self, before: &str, [from, to]: [&str; 2], after: &str, edge: Edge) {
        self.sub(
            format!("{before}{from}{after}"),
            format!("{before}{to}{after}"),
            edge,
        );
    }
}

/// The Nth pseudonym for ORIG: TAG and N, with a dash between them where ORIG
/// has one, in upper case where ORIG is.  A label's keeps what load refuses or
/// treats apart, so that the redacted dump's plan is the original's
/// (`bugreport::check_plan`).
fn numbered_like(kind: Kind, orig: &str, tag: &str, n: u64) -> String {
    // autorewritten
    let dash = if orig.contains('-') { "-" } else { "" };
    let mut p = format!("{tag}{dash}{n}");
    let lower = orig.bytes().any(|c| c.is_ascii_lowercase());
    let upper = orig.bytes().any(|c| c.is_ascii_uppercase());
    if upper && !lower {
        p.make_ascii_uppercase();
    }
    if kind == Kind::Label {
        // load refuses a FAT label that isn't ASCII, and a label that fstab
        // names and that was read with U+FFFD for bytes that aren't UTF-8
        // (load/misread.rs).
        if orig.contains('\u{fffd}') {
            p.push('\u{fffd}');
        } else if !orig.is_ascii() {
            p.push('\u{e9}');
        }
        // load sets a GPT name with a double quote or a backslash after the
        // sfdisk script, which can't hold it (OG4 H-1).
        if orig.contains(['"', '\\']) {
            p.push('"');
        }
    }
    p
}

/// A link's name with only the space, slash and backslash as udev has them.
fn link_escape(s: &str) -> String {
    s.replace('\\', "\\x5c")
        .replace(' ', "\\x20")
        .replace('/', "\\x2f")
}

/// A name as it is inside a JSON string.
fn json_escape(s: &str) -> String {
    let mut quoted = String::new();
    crate::json::escape(s, &mut quoted);
    quoted[1..quoted.len() - 1].to_string()
}

/// A name as fstab and the kernel's mountinfo escape it: space, tab,
/// newline and backslash as octal.
fn octal_escape(s: &str) -> String {
    s.replace('\\', "\\134")
        .replace(' ', "\\040")
        .replace('\t', "\\011")
        .replace('\n', "\\012")
}

impl Sealer {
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
            // restored tree, or on a stick), but for the names in it; the
            // file's name goes, wherever load puts the file.
            let (dir, base) = orig.rsplit_once('/').unwrap_or(("", orig));
            let dir = self.names.text(dir);
            let ext = base
                .rsplit_once('.')
                .map(|(_, e)| format!(".{e}"))
                .filter(|e| e.len() <= 5)
                .filter(|e| !self.is_name(e))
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
        self.sub(orig, &pseudo, Edge::Any);
        self.name_bin(orig, &pseudo);
    }

    /// Whether the ending EXT (`.ada`) is a name that is replaced, in any
    /// case, or holds a string to strip.
    fn is_name(&self, ext: &str) -> bool {
        let name = ext[1..].to_lowercase();
        let is = |e: &Entry| e.original.to_lowercase() == name;
        self.names.entries.iter().any(is) || self.names.text(ext) != ext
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

    /// A string to strip: `stripped1`, `stripped2`... anywhere it appears.
    pub(super) fn strip(&mut self, orig: &str) {
        let p = self.next("stripped", |n| vec![format!("stripped{n}")])[0].clone();
        self.entry(Kind::Id, orig, &p);
        self.r.stripped.push(p.clone());
        self.name_bin(orig, &p);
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
