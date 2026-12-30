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
    /// A path replaced wherever it appears: a key file's (`/etc/keyfile1.key`
    /// for /etc/alice.key), or a secret, a repository or password file given to
    /// load (`REDACTED1`).
    pub(super) fn path(&mut self, kind: Kind, orig: &str) {
        // autorewritten
        let is_known = |e: &Entry| e.kind == kind && e.original == orig;
        if self.r.entries.iter().any(is_known) {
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
            self.key_file_pseudonym(orig)
        } else {
            self.numbered("secret", |n| format!("REDACTED{n}"))
        };
        self.entry(kind, orig, &pseudo);
        self.sub(orig, &pseudo, Edge::Any);
        self.name_bin(orig, &pseudo);
    }

    /// The directory stays (it says where a key lives: in the restored tree,
    /// or on a stick), but for the names in it.  The file's name goes,
    /// wherever load puts the file, and keeps a short ending (.key) that is
    /// no name.
    fn key_file_pseudonym(&mut self, orig: &str) -> String {
        // autorewritten
        let (dir, base) = orig.rsplit_once('/').unwrap_or(("", orig));
        let dir = self.names.text(dir);
        let ending = base
            .rfind('.')
            .map(|dot| &base[dot..])
            .filter(|e| e.len() <= 5 && !self.ending_is_name(e))
            .unwrap_or_default();
        let file = self.numbered("keyfile", |n| format!("keyfile{n}{ending}"));
        // Not one of a character or two: too many paths end in `/a`.
        if base.len() >= 3 {
            self.sub(format!("/{base}"), format!("/{file}"), Edge::Right);
        }
        format!("{dir}/{file}")
    }

    /// Whether the ending EXT (`.ada`) is a name that is replaced, in any
    /// case, or holds a string to strip.
    fn ending_is_name(&self, ext: &str) -> bool {
        let name = ext[1..].to_lowercase();
        let is = |e: &Entry| e.original.to_lowercase() == name;
        self.names.entries.iter().any(is) || self.names.text(ext) != ext
    }

    /// A value too short to replace wherever it appears (an sftp folder,
    /// `/zelda`; a server's bare name, `//nas`; a login name, `amy@`),
    /// replaced in FORMS only: [before, the value as written there, after],
    /// each with the value's pseudonym between the same two.  A secret has
    /// the pseudonym it has as a path, when it has one.  A name that is
    /// replaced as a word already needs none of this.
    pub(super) fn keyed(&mut self, kind: Kind, orig: &str, forms: &[[String; 3]]) {
        // autorewritten
        let is_secret = !matches!(kind, Kind::Hostname | Kind::User);
        if kind == Kind::Hostname && self.generic_host(orig) {
            self.kept(kind, orig, "an installer's or the system's default");
            return;
        }
        let is_os_word = self.c.os_words.contains(&orig.to_ascii_lowercase());
        if !is_secret && (is_os_word || self.word_sub(orig)) {
            return;
        }
        let pseudo = self.keyed_pseudonym(kind, orig);
        if is_secret {
            for [before, value, after] in forms {
                let [from, to] = [value, &pseudo].map(|v| format!("{before}{v}{after}"));
                self.sub(from, to, Edge::Right);
            }
            return;
        }
        // The way back is the pseudonym alone, so each form is a
        // `text_form`: that of " by user1" would take " by user10" with it.
        self.whole(kind, orig, &pseudo);
        for [before, value, after] in forms {
            let (after, edge) = name_edge(before, after);
            let [from, to] = [value, &pseudo].map(|v| format!("{before}{v}{after}"));
            self.text_form(from, to, edge);
        }
    }

    /// The pseudonym ORIG has as this KIND, or a new one.
    fn keyed_pseudonym(&mut self, kind: Kind, orig: &str) -> String {
        // autorewritten
        let is_known = |e: &&Entry| e.kind == kind && e.original == orig;
        if let Some(known) = self.r.entries.iter().find(is_known) {
            return known.pseudonym.clone();
        }
        let (tag, word) = match kind {
            Kind::Hostname => ("host", "host"),
            Kind::User => ("user", "user"),
            _ => ("secret", "REDACTED"),
        };
        let pseudo = self.numbered(tag, |n| format!("{word}{n}"));
        self.entry(kind, orig, &pseudo);
        pseudo
    }

    /// An IP address with the words mount.cifs prints right after it.
    pub(super) fn unspaced(&mut self, ip: &str) {
        // An e-mail address is a `Kind::Address` too.
        if ip.contains('@') {
            return;
        }
        if let Some(e) = self.r.entries.iter().find(|e| e.original == ip) {
            let to = format!("{}{UNABLE}", e.pseudonym);
            self.sub(format!("{ip}{UNABLE}"), to, Edge::Left);
        }
    }

    /// A string to strip: `stripped1`, `stripped2`... anywhere it appears,
    /// inside words as well, even where it is a name that is replaced as a
    /// word.
    pub(super) fn strip(&mut self, orig: &str) {
        // autorewritten
        let pseudo = self.numbered("stripped", |n| format!("stripped{n}"));
        self.entry(Kind::Id, orig, &pseudo);
        self.r.stripped.push(pseudo.clone());
        self.name_bin(orig, &pseudo);
        let is_replaced = |s: &Sub| s.from == orig && s.edge == Edge::Any;
        if self.r.subs.iter().any(is_replaced) {
            return;
        }
        // Not by `sub`, which goes for object keys too: bko-holt's keys are
        // its own words, not the user's.
        self.r.subs.push(Sub {
            from: orig.to_string(),
            to: pseudo,
            edge: Edge::Any,
            in_keys: false,
            maps_back: true,
        });
    }

    /// `next` for a pseudonym of one form.
    fn numbered(&mut self, tag: &'static str, form: impl Fn(u64) -> String) -> String {
        self.next(tag, |n| vec![form(n)]).swap_remove(0)
    }
}

/// What of the text AFTER belongs to the form of a server's or a login name
/// that stands between BEFORE and AFTER, and where that form may match.
fn name_edge<'a>(before: &str, after: &'a str) -> (&'a str, Edge) {
    // autorewritten
    match (before, after) {
        // `amy@nas`: each side's form leaves the '@' to the other.
        ("", "@") | ("@", "") => ("", Edge::Login),
        // `nas:/export`, but not `/data:/data`.
        ("", ":/") => (after, Edge::Login),
        // One of several servers: the ',' is left to the next one's form.
        ("", ",") => ("", Edge::List),
        // A folder there may be named after the user too, with more after
        // it (`/media/amy-old`).
        ("/media/", "") => ("", Edge::Right),
        (_, "") => ("", Edge::Name),
        _ => (after, Edge::Left),
    }
}

#[cfg(test)]
mod tests {
    use super::super::seal::Sealer;
    use super::super::{Collector, Edge, Kind};

    const HOST: (Kind, &str) = (Kind::Hostname, "host");
    const LABEL: (Kind, &str) = (Kind::Label, "label");
    const SERIAL: (Kind, &str) = (Kind::Serial, "serial");
    const USER: (Kind, &str) = (Kind::User, "user");

    /// A `Sealer` for a dump whose text is TEXT, with a key "data", made by the
    /// system "void".
    fn sealer(text: &str) -> Sealer {
        let mut c = Collector::new();
        c.corpus = text.to_string();
        c.vocab.insert("data".into());
        c.os_words.insert("void".into());
        Sealer::new(c)
    }

    /// A `Sealer` that has been given NAMES.
    fn named(names: &[((Kind, &'static str), &str)]) -> Sealer {
        let mut s = sealer("");
        for &((kind, tag), orig) in names {
            s.name(kind, orig, tag);
        }
        s
    }

    /// EXPECTED: all that is in S, a line or a part between two | each, tabs as
    /// ^I and newlines as ^J.  A form with a ~ isn't mapped back.  Of a name's
    /// forms in a blob only the one as given, in UTF-8: the other cases and
    /// UTF-16 are `name_bin`'s doing.
    #[track_caller]
    fn holds(s: &Sealer, expected: &str) {
        let (r, mut out) = (&s.r, Vec::new());
        for e in &r.entries {
            out.push(format!("{:?} {} = {}", e.kind, e.original, e.pseudonym));
        }
        let kept = r.kept.iter();
        out.extend(kept.map(|(k, what, why)| format!("kept {k:?} {what}: {why}")));
        let whole = r.whole_subs.iter();
        out.extend(whole.map(|(k, from, to)| format!("whole {k:?} {from} > {to}")));
        for x in &r.subs {
            let back = if x.maps_back { "" } else { " ~" };
            let keys = if x.in_keys { "" } else { " (not in keys)" };
            out.push(format!("{:?} {} > {}{back}{keys}", x.edge, x.from, x.to));
        }
        let mut blobs = Vec::new();
        for (from, to, _) in r.bin.iter().filter(|(from, ..)| !from.contains(&0)) {
            let [f, t] = [from, to].map(|b| String::from_utf8_lossy(b));
            let edge = r.bin_edges.get(from).map(|(e, _)| format!(" {e:?}"));
            blobs.push(format!("blob {f} > {t}{}", edge.unwrap_or_default()));
        }
        blobs.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        out.append(&mut blobs);
        let nodes = s.nodes.iter();
        out.extend(nodes.map(|(from, to, label)| format!("node {from} > {to} of {label}")));
        let plain = |l: String| l.replace('\t', "^I").replace('\n', "^J");
        let out = out.into_iter().map(plain).collect::<Vec<_>>().join("\n");
        let expected: Vec<&str> = expected.trim().split(['\n', '|']).map(str::trim).collect();
        assert!(out == expected.join("\n"), "it holds:\n{out}");
    }

    #[test]
    fn a_pseudonym_is_like_its_name() {
        for (name, orig, pseudonym) in [
            (LABEL, "PHOTOS 2", "LABEL1"),
            (LABEL, "2024", "label1"),
            (LABEL, "my-photos", "label-1"),
            (LABEL, "Say \"hi\"", "label1\""),
            (LABEL, "\u{c9}T\u{c9}-X", "LABEL-1\u{e9}"),
            (LABEL, "\u{e8}\\", "label1\u{e9}\""),
            (LABEL, "\u{e8}\u{fffd}\"", "label1\u{fffd}\""),
            (HOST, "z\u{fc}rich", "host1"),
            (SERIAL, "AB\"C\\D-9", "SERIAL-1"),
            (SERIAL, "0042", "serial1"),
        ] {
            assert_eq!(named(&[(name, orig)]).r.entries[0].pseudonym, pseudonym);
        }
        // A number the dump has is passed over; each tag counts for itself.
        let mut s = sealer("Label1 LABEL-2 host2");
        s.name(Kind::Label, "photos", "label");
        s.name(Kind::Label, "my-photos", "label");
        s.name(Kind::Hostname, "tower", "host");
        let names: Vec<_> = s.r.entries.iter().map(|e| &*e.pseudonym).collect();
        assert_eq!(names, ["label2", "label-3", "host1"]);
    }

    #[test]
    fn a_word_or_only_a_whole_value() {
        for (name, word, whole) in [
            (HOST, "nas", "nb"),
            (HOST, "\u{fc}x", "Void"),
            (USER, "zoey", "zoe"),
            (LABEL, "abcd", "abc"),
            // A key of the dump, but only as it is.
            (LABEL, "DATA", "data"),
        ] {
            let s = named(&[(name, word), (name, whole)]);
            assert!(s.word_sub(word) && !s.word_sub(whole), "{word}, {whole}");
            let left: Vec<_> = s.r.whole_subs.iter().map(|w| (w.0, &*w.1)).collect();
            assert_eq!(left, [(name.0, whole)]);
        }
    }

    #[test]
    fn a_labels_forms() {
        let mut s = named(&[(LABEL, "T's\t/\\ \nb")]);
        s.nodes.clear();
        let expected = r#"
        Label T's^I/\ ^Jb = label1" | Word T's^I/\ ^Jb > label1"
        Word LABEL=T's^I/\ ^Jb > LABEL=label1" | Any LABEL="T's^I/\ ^Jb" > LABEL="label1""
        Word PARTLABEL=T's^I/\ ^Jb > PARTLABEL=label1"
        Any PARTLABEL="T's^I/\ ^Jb" > PARTLABEL="label1""
        Word by-label/T\x27s\x09\x2f\x5c\x20\x0ab > by-label/label1\x22
        Any by-label/"T\x27s\x09\x2f\x5c\x20\x0ab" > by-label/"label1\x22"
        Word by-label/T's^I\x2f\x5c\x20^Jb > by-label/label1"
        Any by-label/"T's^I\x2f\x5c\x20^Jb" > by-label/"label1""
        Word by-partlabel/T\x27s\x09\x2f\x5c\x20\x0ab > by-partlabel/label1\x22
        Any by-partlabel/"T\x27s\x09\x2f\x5c\x20\x0ab" > by-partlabel/"label1\x22"
        Word by-partlabel/T's^I\x2f\x5c\x20^Jb > by-partlabel/label1"
        Any by-partlabel/"T's^I\x2f\x5c\x20^Jb" > by-partlabel/"label1""
        Word label=T's^I/\ ^Jb > label=label1" | Any label="T's^I/\ ^Jb" > label="label1""
        Word partlabel=T's^I/\ ^Jb > partlabel=label1"
        Any partlabel="T's^I/\ ^Jb" > partlabel="label1"" | Word T's\t/\\ \nb > label1\" ~
        Word 'T'\''s^I/\ ^Jb' > 'label1"' ~ | Word T's\011/\134\040\012b > label1" ~
        Word T\x27s\x09\x2f\x5c\x20\x0ab > label1\x22 ~ | blob T's^I/\ ^Jb > Label1"xx
        blob T\x27s\x09\x2f\x5c\x20\x0ab > Label1\x22xxxxxxxxxxxxxxxxx"#;
        holds(&s, expected);
        // Too short for a word: in a blob only after what says it is a label.
        let mut s = named(&[(LABEL, "1")]);
        s.r.subs.clear();
        let expected = r#"
        Label 1 = label1 | whole Label 1 > label1 | blob LABEL=1 > LABEL=x Word
        blob LABEL="1 > LABEL="x Right | blob PARTLABEL=1 > PARTLABEL=x Word
        blob PARTLABEL="1 > PARTLABEL="x Right | blob by-label/1 > by-label/x Word
        blob by-label/"1 > by-label/"x Right | blob by-partlabel/1 > by-partlabel/x Word
        blob by-partlabel/"1 > by-partlabel/"x Right | blob label=1 > label=x Word
        blob label="1 > label="x Right | blob partlabel=1 > partlabel=x Word
        blob partlabel="1 > partlabel="x Right"#;
        holds(&s, expected);
    }

    #[test]
    fn geom_nodes_that_are_not_the_plain_name() {
        let long = "x".repeat(60);
        let labels = ["plain", " a/b c", "Quux\\ly", " \t ", "a/../b c", &long];
        let mut s = named(&labels.map(|l| (LABEL, l)));
        std::mem::take(&mut s.r);
        let expected = r"
        node gpt_a_b%20c > gpt_label2 of  a/b c | node gpt/a/b%20c > gpt/label2 of  a/b c
        node label/a/b%20c > label/label2 of  a/b c | node ufs/a/b%20c > ufs/label2 of  a/b c
        node gpt_Quux\ly > gpt_label3%22 of Quux\ly | node gpt/Quux\ly > gpt/label3%22 of Quux\ly
        node label/Quux\ly > label/label3%22 of Quux\ly
        node ufs/Quux\ly > ufs/label3%22 of Quux\ly";
        holds(&s, expected);
    }

    #[test]
    fn hosts_and_users() {
        // The second amy adds nothing; another kind has its own.
        let mut s = named(&[(HOST, "a-pc"), (HOST, "a-"), (USER, "zoey"), (USER, "amy")]);
        s.name(Kind::User, "amy", "user");
        s.name(Kind::Hostname, "zoey", "host");
        let expected = r"
        Hostname a-pc = host-1 | Hostname a- = host-2 | User zoey = user1 | User amy = user2
        Hostname zoey = host3 | whole Hostname a- > host-2 | whole User amy > user2 | Word a-pc > host-1
        Word a--pc > host--1 | Word zoey > user1 | Right /home/zoey > /home/user1
        Right @home/zoey > @home/user1 | Right /media/zoey > /media/user1
        Any USERDATA/zoey_ > USERDATA/user1_ | Right /home/amy > /home/user2
        Right @home/amy > @home/user2 | Right /media/amy > /media/user2
        Any USERDATA/amy_ > USERDATA/user2_ | Word zoey > host3 | blob a-pc > xxx1 Word | blob a--pc > xxxx2 Word
        blob zoey > xxx3 Word | blob /home/amy > /home/xx4 Right";
        holds(&s, expected);
    }

    #[test]
    fn serials() {
        let expected = r"
        Serial  WD  12 34-5  = SERIAL-1 | Word  WD  12 34-5  > SERIAL-1
        Word WD  12 34-5 > SERIAL-1 | Left WD  12 34-5 > SERIAL-1 | Word WD_12_34-5 > XXXXXXXXX1
        Word WD__12_34-5 > XXXXXXXXXX2 | Word WD 12 34-5 > SERIAL-1XX
        Word  WD  12 34--5  > SERIAL--1 | blob  WD  12 34-5  > SERIAL-1XXXXX
        blob WD  12 34-5 > SERIAL-1XXX | blob WD 12 34-5 > SERIAL-1XX | blob WD_12_34-5 > XXXXXXXXX1
        blob WD__12_34-5 > XXXXXXXXXX2 | blob  WD  12 34--5  > SERIAL--1XXXXX";
        holds(&named(&[(SERIAL, " WD  12 34-5 ")]), expected);
        let mut s = named(&[(SERIAL, " 123 "), (SERIAL, "qm 001")]);
        s.r.bin.clear();
        let expected = r"
        Serial qm 001 = serial1 | kept Serial  123 : too short to identify anything
        Word qm 001 > serial1 | Left qm 001 > serial1 | Word qm_001 > xxxxx2";
        holds(&s, expected);
    }

    #[test]
    fn labels_kept_or_named_through_a_host() {
        let md_default = "an md array named after a default hostname";
        for (labels, expected) in [
            // Replaced through a host in it ("nb" is too short to be a word).
            (
                "tower:0 | tower: | rl_tower | debian:0 | oldbox:my_tower",
                "",
            ),
            ("towers | swaps | Tank | nb:0", "label1"),
            ("EFI | swap12* | GRUB2 | Void3", "a default name"),
            ("gnomeos_usr_5 | Fedora-44-arm64", "a default name"),
            ("tank", "a ZFS pool's name, part of the layout"),
            ("Debian:127 | void:0 | :7", md_default),
            // md's host and name, each with its own pseudonym or kept.
            ("oldbox:media", "host4:label1"),
            ("my-box:a_b.c-d", "host-4:label-1"),
            ("oldbox:boot", "host4:boot"),
            ("localhost.a:pv00", "localhost.a:label1"),
            // Not two such parts: as any other label.
            ("oldbox: | oldbox:12 | oldbox:nb | oldbox:a:b", "label1"),
            ("oldbox:my media | old_box:x | 9box:x | :x", "label1"),
        ] {
            for label in labels.split(" | ") {
                let hosts = ["tower", "debian", "nb"];
                let mut s = named(&hosts.map(|h| (HOST, h)));
                s.c.pool_labels.insert("tank".into());
                s.c.md_labels.insert(label.to_string());
                s.label(label, &hosts.map(str::to_string));
                let whole = s.r.whole_subs.iter().find(|w| w.1 == label);
                let entry = s.r.entries.iter().find(|e| e.original == label);
                let kept = s.r.kept.iter().find(|k| k.1 == label).map(|k| &k.2);
                let got = whole.map(|w| &w.2).or(entry.map(|e| &e.pseudonym));
                assert_eq!(got.or(kept).map_or("", |s| s), expected, "{label}");
            }
        }
    }

    #[test]
    fn key_files_and_secrets() {
        for (orig, pseudonym) in [
            ("/home/Amy/a.b.bin", "/home/user1/keyfile1.bin"),
            ("/etc/x.ABCD", "/etc/keyfile1.ABCD"),
            ("/etc/x.abcde", "/etc/keyfile1"),
            ("/etc/x.", "/etc/keyfile1."),
            // A name as the ending, in any case, or a string to strip in it.
            ("/etc/x.AMY", "/etc/keyfile1"),
            ("/etc/x.qzq1", "/etc/keyfile1"),
            ("bare", "/keyfile1"),
        ] {
            let mut names = named(&[(USER, "Amy")]);
            names.strip("qzq");
            names.r.index();
            let mut s = sealer("");
            s.names = names.r;
            s.path(Kind::KeyFile, orig);
            assert_eq!(s.r.entries[0].pseudonym, pseudonym, "{orig}");
        }
        let mut s = sealer("");
        for key in ["/etc/k.x", "/etc/k.x", "/k2", "/run/keystore/a.key"] {
            s.path(Kind::KeyFile, key);
        }
        s.path(Kind::Secret, "/run/keystore/x");
        let expected = r"
        KeyFile /etc/k.x = /etc/keyfile1.x | KeyFile /k2 = /keyfile2
        Secret /run/keystore/x = REDACTED1
        kept KeyFile /run/keystore/a.key: Ubuntu's ZFS keystore, the same on every install
        Right /k.x > /keyfile1.x | Any /etc/k.x > /etc/keyfile1.x | Any /k2 > /keyfile2
        Any /run/keystore/x > REDACTED1 | blob /etc/k.x > xxxxxxx1
        blob /run/keystore/x > redacted1xxxxxx";
        holds(&s, expected);
    }

    /// `keyed` for NAME in FORMS, where _ stands for it.
    fn keyed(s: &mut Sealer, kind: Kind, name: &str, forms: &[&str]) {
        let around = forms.iter().filter_map(|form| form.split_once('_'));
        let forms = around.map(|(before, after)| [before, name, after].map(str::to_string));
        s.keyed(kind, name, &forms.collect::<Vec<_>>());
    }

    #[test]
    fn values_where_their_context_says_so() {
        let mut s = sealer("");
        let forms = "_@ @_ _:/ /media/_ //_ //_/ nbd:_: _:3300 @_@";
        let forms: Vec<_> = forms.split(' ').collect();
        keyed(&mut s, Kind::Hostname, "nas", &forms);
        keyed(&mut s, Kind::User, "amy", &["_,"]);
        // Written otherwise there than it was learned.
        s.keyed(Kind::User, "Bo", &[["by ", "BO", ""].map(str::to_string)]);
        // A secret's forms are taken as they are, and map back.
        s.path(Kind::Secret, "/zelda");
        s.r.bin.clear();
        keyed(&mut s, Kind::Secret, "/zelda", &["nas:_", "_:/"]);
        keyed(&mut s, Kind::Secret, "/bko", &["sftp:_"]);
        let expected = r"
        Hostname nas = host1 | User amy = user1 | User Bo = user2 | Secret /zelda = REDACTED1
        Secret /bko = REDACTED2 | whole Hostname nas > host1 | whole User amy > user1
        whole User Bo > user2 | Login nas > host1 ~ | Login @nas > @host1 ~
        Login nas:/ > host1:/ ~ | Right /media/nas > /media/host1 ~ | Name //nas > //host1 ~
        Left //nas/ > //host1/ ~ | Left nbd:nas: > nbd:host1: ~ | Left nas:3300 > host1:3300 ~
        Left @nas@ > @host1@ ~ | List amy > user1 ~ | Name by BO > by user2 ~
        Any /zelda > REDACTED1 | Right nas:/zelda > nas:REDACTED1 | Right /zelda:/ > REDACTED1:/
        Right sftp:/bko > sftp:REDACTED2";
        holds(&s, expected);
        // Replaced as a word already, known already, kept.
        let mut s = named(&[(HOST, "tower"), (HOST, "nb")]);
        s.r.bin.clear();
        for host in ["tower", "nb", "LocalHost"] {
            keyed(&mut s, Kind::Hostname, host, &["//_"]);
        }
        keyed(&mut s, Kind::User, "VOID", &["//_"]);
        keyed(&mut s, Kind::User, "localhost", &["//_"]);
        let expected = r"
        Hostname tower = host1 | Hostname nb = host2 | User localhost = user1
        kept Hostname LocalHost: an installer's or the system's default | whole Hostname nb > host2
        whole User localhost > user1 | Word tower > host1 | Name //nb > //host2 ~
        Name //localhost > //user1 ~";
        holds(&s, expected);
    }

    #[test]
    fn an_address_and_strings_to_strip() {
        let mut s = sealer("stripped1");
        s.entry(Kind::Address, "192.0.2.7", "address1");
        s.entry(Kind::Address, "amy@example.org", "address2");
        for address in ["192.0.2.7", "amy@example.org", "192.0.2.8"] {
            s.unspaced(address);
        }
        s.sub("sesame", "label1", Edge::Word);
        s.sub("mellon", "label2", Edge::Any);
        s.strip("sesame");
        s.strip("mellon");
        let expected = r"
        Address 192.0.2.7 = address1 | Address amy@example.org = address2 | Id sesame = stripped2
        Id mellon = stripped3 | Left 192.0.2.7Unable to find > address1Unable to find
        Word sesame > label1 | Any mellon > label2 | Any sesame > stripped2 (not in keys)
        blob sesame > xxxxx1 Word | blob mellon > xxxxx2 Word";
        holds(&s, expected);
        assert_eq!(s.r.stripped, ["stripped2", "stripped3"]);
    }
}
