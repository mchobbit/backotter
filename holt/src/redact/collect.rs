use crate::json::Value;
use crate::load::plan::text_repo_redacted_all;
use std::collections::BTreeSet;
use std::net::IpAddr;

use super::passwords::Passwords;
use super::redactor::Redactor;
use super::scrub::{is_network_mount, mount_entry, scrub_passwords, scrub_value};
use super::seal::Sealer;
use super::shapes::{
    Login, SAID_BEFORE, ip_param_host, ip_spans, iqn_spans, json_names, mail_spans, media_users,
    mount_logins, opened, path_logins, private_host, raw_logins, text_logins, word_logins,
};
use super::spans::{
    hex_bytes, is_alnum, is_hex, link_serials, load_option_macs, lvm_spans, mac_spans, md_spans,
    pattern_spans, user_like, uuid_spans,
};
use super::tables::{
    GENERIC_HOSTS, GENERIC_USERS, GUID_KEYS, HEX_KEYS, HOST_KEYS, LABEL_KEYS, SERIAL_KEYS,
    STRIP_MIN, TYPE_KEYS, generic_login, generic_qube, is_b64_key, is_blob_key, is_mbr_partuuid,
};
use super::{Ident, Kind};

/// Learns what to redact.
#[derive(Default)]
pub struct Collector {
    pub(super) idents: Vec<Ident>,
    /// UUID-shaped values that name a type (partition types, EFI vendors).
    pub(super) types: BTreeSet<String>,
    /// Lower-case words the OS calls itself: never pseudonyms.
    pub(super) os_words: BTreeSet<String>,
    /// Every object key and its '_'/'-' parts: a name that is also one of
    /// these can't be replaced as a word.
    pub(super) vocab: BTreeSet<String>,
    /// `zfs_member` labels: pool names, part of the topology.
    pub(super) pool_labels: BTreeSet<String>,
    /// md's array names, "host:name": the labels whose colon is md's.
    pub(super) md_labels: BTreeSet<String>,
    pub(super) corpus: String,
    /// Every blob's bytes (`_hex`, `_b64` values): a name's stand-in in
    /// binary must not be in one already (`Sealer::standin`).
    pub(super) blobs: Vec<Vec<u8>>,
    /// bko-holt's own words, lower case (`own_words`).
    own: BTreeSet<String>,
    pub(super) passwords: Passwords,
    /// What the summary never prints (`learn_unlisted`).
    pub(super) unlisted: BTreeSet<String>,
}

impl Collector {
    pub fn new() -> Self {
        Self::default()
    }

    fn add(&mut self, id: Ident) {
        if !self.idents.contains(&id) {
            self.idents.push(id);
        }
    }

    /// Everything in `v` that identifies the machine.
    pub fn learn(&mut self, v: &Value) {
        self.corpus.push_str(&v.compact());
        self.corpus.push('\n');
        if let Some(os) = v.get("os") {
            for k in ["id", "id_like", "name", "version_codename", "variant_id"] {
                if let Some(s) = os.get(k).and_then(Value::as_str) {
                    for w in s.split(|c: char| !c.is_ascii_alphanumeric() && c != '-') {
                        self.os_words.insert(w.to_ascii_lowercase());
                        for part in w.split('-') {
                            self.os_words.insert(part.to_ascii_lowercase());
                        }
                    }
                }
            }
        }
        self.walk(v, "", "");
        self.shapes(&scrub_value(v), "", "");
    }

    /// bko-holt's own words, from TEXT (its usage), without its examples of
    /// an address: a repository's login name, server or folder that is one
    /// is replaced only where it is that (`restic-bko` and `--repo` stay).
    pub fn own_words(&mut self, text: &str) {
        let words = text
            .split_whitespace()
            .filter(|w| !w.contains("://") && !w.contains('@'))
            .flat_map(|w| w.split(|c: char| !c.is_ascii_alphabetic()))
            .filter(|w| w.len() >= 3);
        self.own.extend(words.map(str::to_ascii_lowercase));
    }

    /// Whether W is one of them, or a word of a dump's.
    pub fn own_word(&self, w: &str) -> bool {
        let l = w.to_ascii_lowercase();
        self.own.contains(&l) || self.vocab.contains(w) || self.os_words.contains(&l)
    }

    /// Whether V is a whole value in a dump (a mount point).
    pub fn dump_value(&self, v: &str) -> bool {
        self.corpus.contains(&Value::Str(v.to_string()).compact())
    }

    /// The repositories' passwords, to add one to or to hide in a text.
    pub fn passwords(&mut self) -> &mut Passwords {
        &mut self.passwords
    }

    /// LEARN, but the summary never prints what it learns: it may be a part
    /// of a password.
    pub fn learn_unlisted(&mut self, learn: impl FnOnce(&mut Self)) {
        let known = self.idents.len();
        learn(self);
        for id in &self.idents[known..] {
            if let Ident::Name(_, s)
            | Ident::Path(_, s)
            | Ident::Keyed(_, s, _)
            | Ident::Login(_, s, _) = id
            {
                self.unlisted.insert(s.clone());
            }
        }
    }

    /// A value given on the command line or found outside a dump (a
    /// repository URL, a password file): replaced wherever it appears.
    pub fn learn_secret(&mut self, s: &str) {
        if s.len() >= 3 {
            self.corpus.push_str(s);
            self.corpus.push('\n');
            self.add(Ident::Path(Kind::Secret, s.to_string()));
        }
    }

    /// A VALUE replaced only in FORMS ([before, the value as written there,
    /// after]), not wherever it appears: one too short for that (an sftp
    /// folder such as `/zelda`, which as `/bko` would take bko-holt's own
    /// paths with it), where its context says what it is.
    pub fn learn_keyed(&mut self, value: &str, forms: Vec<[String; 3]>) {
        if value.is_empty() || forms.is_empty() {
            return;
        }
        for f in &forms {
            self.see_text(&f.concat());
        }
        self.add(Ident::Keyed(Kind::Secret, value.to_string(), forms));
    }

    /// An sftp repository's server HOST and login name USER (crate::sftp:
    /// opendal's `OPENDAL_ENDPOINT` and `OPENDAL_USER` say them apart from
    /// the address): a hostname and a user name, as a dump's are, and one
    /// too short to be replaced as a word is where it stands as one
    /// (`Ident::Login`).  An IP address has no short name; root is kept.
    pub fn learn_login(&mut self, user: Option<&str>, host: Option<&str>) {
        self.logins(user, host, true);
    }

    /// `learn_login` for another repository's address, which nothing but
    /// the address says: one that is a word of bko-holt's own too is
    /// replaced only where it stands as one (`https://restic@home/`).
    pub fn learn_address_login(&mut self, user: Option<&str>, host: Option<&str>) {
        self.logins(user, host, false);
    }

    fn logins(&mut self, user: Option<&str>, host: Option<&str>, anywhere: bool) {
        if let Some(h) = host.map(str::trim).filter(|h| !h.is_empty()) {
            if h.contains(':') || h.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
                self.see_text(h);
                let url = format!("//{h}");
                self.addresses(&url, false);
                // One a text doesn't show to be an address: here it is one
                // (`fe80::b%eth0`).  A loopback address names no machine.
                let own = |a: IpAddr| a.is_loopback() || a.is_unspecified() || a.is_multicast();
                if ip_spans(&url, false).is_empty() && !h.parse().is_ok_and(own) {
                    self.learn_secret(h);
                }
            } else {
                self.repo_login(Kind::Hostname, h, anywhere);
                if let Some((short, _)) = h.split_once('.') {
                    self.repo_login(Kind::Hostname, short, anywhere);
                }
            }
        }
        if let Some(u) = user.map(str::trim).filter(|u| !u.is_empty() && *u != "root") {
            self.repo_login(Kind::User, u, anywhere);
        }
    }

    /// A repository's login name or server.  An account's purpose
    /// (`generic_login`: `backup`) is as one of bko-holt's own words: a word
    /// of the texts too.
    fn repo_login(&mut self, kind: Kind, name: &str, anywhere: bool) {
        self.see_text(name);
        let l = name.to_ascii_lowercase();
        // One kept wherever it is (`Sealer::run`) is kept there too.
        let kept = self.os_words.contains(&l) || GENERIC_HOSTS.contains(&l.as_str());
        let own = self.own.contains(&l) || kind == Kind::User && generic_login(&l);
        if kept || !own {
            self.add(Ident::Name(kind, name.to_string()));
        }
        self.add(Ident::Login(kind, name.to_string(), own && anywhere));
    }

    /// A key file named on the command line (--key-file NAME=FILE).
    pub fn learn_key_file(&mut self, path: &str) {
        self.key_path(path);
    }

    /// A key file named there by a relative PATH, which `learn_key_file`
    /// doesn't take: its name, as a word.
    pub fn learn_key_name(&mut self, path: &str) {
        let name = path.rsplit('/').next().unwrap_or_default();
        if !path.starts_with('/') && name.contains(char::is_alphanumeric) {
            self.see_text(name);
            self.add(Ident::Name(Kind::KeyFile, name.to_string()));
        }
    }

    /// A string to strip (report-bug's `--strip-file`: a password hint,
    /// a place's name the user typed): replaced wherever it appears, as an
    /// other identifier, its original never printed.  False for one under
    /// `STRIP_MIN` characters (after trimming), which is left as it is:
    /// replacing it everywhere would take it out of words.
    pub fn learn_strip(&mut self, s: &str) -> bool {
        let t = s.trim();
        if t.chars().count() < STRIP_MIN {
            return false;
        }
        self.see_text(t);
        self.add(Ident::Strip(t.to_string()));
        true
    }

    /// Text that will be redacted too: pseudonyms must not collide with it.
    pub fn see_text(&mut self, s: &str) {
        self.corpus.push_str(s);
        self.corpus.push('\n');
    }

    /// Free text that goes into a report (error output, a log, a path):
    /// `see_text`, and the identifiers a dump's strings are scanned for
    /// (user names in /home paths and USERDATA datasets, UUIDs, LVM and md
    /// UUIDs, MACs, by-id serials, e-mail and IP addresses), and the
    /// servers and login names of its URLs, mounts and of restic's and
    /// ssh's messages.  A bare name with nothing around it to say what it
    /// is stays as it is (`RustAudit1` H5-01).  A password is no name: the
    /// text is searched as `Redactor::text` shows it.
    pub fn learn_text(&mut self, s: &str) {
        self.see_text(s);
        self.addresses(&opened(&self.shown(s)), true);
        self.learn_cut(s);
    }

    /// The names of `learn_text`, without the addresses, from text that the
    /// report leaves out (the start of a long log): it may say of a word in
    /// the rest that it is a name.  An address is one wherever it is, and
    /// the thousands in a server's log would each cost a search.
    pub fn learn_cut(&mut self, s: &str) {
        let raw = self.shown(s);
        let s = &opened(&raw);
        self.scan(s);
        self.names(s);
        for l in text_logins(s).iter().chain(&raw_logins(&raw)) {
            self.login(l);
        }
        for l in json_names(&raw).into_iter().chain(json_names(s)) {
            // Not one whose first label is a word ("home", "backup.lan"),
            // nor a login name that is one.
            let word = |h: &str| generic_login(h.split('.').next().unwrap_or(h));
            let host = l.host.as_deref().filter(|h| !word(h));
            let user = l.user.as_deref().filter(|u| !generic_login(u));
            self.learn_login(user, host);
            self.login(&l);
        }
        self.mount_lines(s);
    }

    /// S as `Redactor::text` has it when it replaces the names, and after:
    /// no part of a password is taken for one.
    fn shown(&self, s: &str) -> String {
        let s = self.passwords.hide_all(s);
        text_repo_redacted_all(&scrub_passwords(&s)).into_owned()
    }

    /// The addresses in S (FREE: `ip_spans`) and its iSCSI names.
    fn addresses(&mut self, s: &str, free: bool) {
        for (a, b) in mail_spans(s).into_iter().chain(ip_spans(s, free)) {
            self.add(Ident::Name(Kind::Address, s[a..b].to_string()));
        }
        for (a, b) in iqn_spans(s) {
            self.add(Ident::Name(Kind::Id, s[a..b].to_string()));
        }
    }

    /// The servers and login names S names in a form that is theirs alone:
    /// USER@HOST:/PATH, a kernel command line's network root and `ip=`.
    fn names(&mut self, s: &str) {
        for l in path_logins(s) {
            self.login(&l);
        }
        for w in s.split(|c: char| c.is_whitespace() || "\"'".contains(c)) {
            for l in word_logins(w) {
                self.login(&l);
            }
            if let Some(h) = ip_param_host(w) {
                self.add(Ident::Name(Kind::Hostname, h.to_string()));
            }
        }
    }

    /// A server that something names, and its login name.  A server's name
    /// without a domain ("nas", "backup") is a word of the text too:
    /// replaced only where it is said to be a server, as a login name that
    /// is too short to be a word is.
    fn login(&mut self, l: &Login) {
        let mut user = l.user.as_deref();
        // CORP\zelda (in JSON CORP\\zelda): as it stands, and each alone.
        if let Some((domain, name)) = user.and_then(|u| u.rsplit_once('\\')) {
            self.add(Ident::Name(Kind::User, user.unwrap_or(name).to_string()));
            let domain = domain.trim_end_matches('\\');
            if user_like(domain) && !generic_login(domain) {
                self.add(Ident::Name(Kind::User, domain.to_string()));
            }
            user = Some(name);
        }
        if let Some(u) = user.filter(|u| user_like(u) && !generic_login(u)) {
            self.add(Ident::Name(Kind::User, u.to_string()));
            let forms = [
                ("", "@"),
                ("//", ":"),
                (" by ", ""),
                ("iscsi:", ":"),
                ("curlftpfs#", ":"),
                ("username=", ""),
                ("user=", ""),
                ("\"username\":\"", "\""),
                ("\"username\": \"", "\""),
            ];
            self.said(Kind::User, u, &forms);
        }
        let Some(h) = l.host.as_deref() else { return };
        if h.parse::<IpAddr>().is_ok() {
            self.addresses(&format!("//{h}"), false);
        } else if private_host(h) && h.contains(char::is_alphabetic) {
            if h.contains('.') {
                self.add(Ident::Name(Kind::Hostname, h.to_string()));
                return;
            }
            let mut forms = vec![
                ("//", ""),
                // The kernel's CIFS messages.
                ("\\\\", ""),
                ("@", ""),
                ("", ":/"),
                // Ceph's monitors.
                ("", ":6789"),
                ("", ":3300"),
                ("iscsi:", ":"),
                ("nbd:", ":"),
                ("sftp:", ":"),
                ("Connection to ", ""),
                (", not ", ""),
                ("\"hostname\":\"", "\""),
                ("\"hostname\": \"", "\""),
            ];
            forms.extend(SAID_BEFORE.map(|before| (before, "")));
            if l.said {
                forms.push((" on ", ""));
            }
            if l.list {
                forms.push(("", ","));
            }
            self.said(Kind::Hostname, h, &forms);
        }
    }

    /// A NAME replaced only between one of FORMS' two texts.
    fn said(&mut self, kind: Kind, name: &str, forms: &[(&str, &str)]) {
        let forms = forms
            .iter()
            .map(|(a, b)| [(*a).to_string(), name.to_string(), (*b).to_string()])
            .collect();
        self.add(Ident::Keyed(kind, name.to_string(), forms));
    }

    /// The servers in S's lines about a network mount (vfstab's, an
    /// attached fstab's, `mount.nfs: ... while mounting nas:/export`).
    fn mount_lines(&mut self, s: &str) {
        for line in s.lines() {
            let words: Vec<&str> = line
                .split_whitespace()
                .map(|w| w.trim_matches(|c: char| "#\"',;()".contains(c)))
                .collect();
            let network = words.iter().any(|w| {
                let t = w.trim_end_matches(':');
                let t = t.strip_prefix("mount.").unwrap_or(t);
                matches!(t, "nfs" | "nfs4") || is_network_mount(t, "")
            });
            if network {
                for l in words.iter().flat_map(|w| mount_logins(w, true)) {
                    self.login(&l);
                }
            }
        }
    }

    /// The addresses, servers and login names in V, a dump without its
    /// passwords (`scrub_value`), by their shape and by their key.
    fn shapes(&mut self, v: &Value, key: &str, parent: &str) {
        let s = match v {
            Value::Obj(kv) => {
                let net = mount_entry(kv);
                for (k, x) in kv {
                    if let (Some(net), "spec" | "source", Some(s)) = (net, k.as_str(), x.as_str()) {
                        for l in mount_logins(s, net) {
                            self.login(&l);
                        }
                    }
                    self.addresses(k, false);
                    self.names(k);
                    self.shapes(x, k, key);
                }
                return;
            }
            Value::Arr(a) => {
                for x in a {
                    self.shapes(x, key, parent);
                }
                return;
            }
            Value::Str(s) if !is_blob_key(key) && !TYPE_KEYS.contains(&key) => s,
            _ => return,
        };
        // As the report shows it, as in `learn_text`.
        let s = &self.shown(s);
        self.addresses(s, false);
        self.names(s);
        let key = if key == "value" { parent } else { key };
        match key {
            "vfstab" => self.mount_lines(s),
            // A key server's URL.
            "keylocation" => {
                for l in text_logins(s) {
                    self.login(&l);
                }
            }
            // An HTTP boot entry's Uri(): a name, for the load option's
            // bytes hold it too.
            "device_path" => {
                for h in text_logins(s).into_iter().filter_map(|l| l.host) {
                    if private_host(&h) && h.contains(char::is_alphabetic) && !h.contains(':') {
                        self.add(Ident::Name(Kind::Hostname, h));
                    }
                }
            }
            // mdadm.conf's: zelda, zelda@tower, Zelda <zelda@tower>.
            "mailaddr" | "mailfrom" => {
                for w in s.split(|c: char| c.is_whitespace() || "<>,\"".contains(c)) {
                    let (user, host) = w.split_once('@').map_or((w, None), |(u, h)| (u, Some(h)));
                    if host.is_none_or(|h| !h.contains('.')) {
                        self.login(&Login {
                            user: Some(user.to_string()),
                            host: host.map(str::to_string),
                            ..Login::default()
                        });
                    }
                }
            }
            // FreeBSD's: -maproot=root desktop laptop.example.org
            "sharenfs" if s.starts_with('-') => {
                for h in s.split_whitespace() {
                    // Options, and `-mask 0xffffff00`.
                    if h.starts_with('-') || h.starts_with("0x") {
                        continue;
                    }
                    let h = h.split('/').next().unwrap_or("");
                    let name = h.contains(char::is_alphabetic) && !h.contains(['.', ':']);
                    if name && !generic_login(h) {
                        self.said(Kind::Hostname, h, &[(" ", "")]);
                    }
                    self.login(&Login {
                        host: Some(h.to_string()),
                        ..Login::default()
                    });
                }
            }
            // rw=desktop:laptop.example.org:@192.168.1.0/24,root=desktop
            "sharenfs" => {
                let lists = s.split(',').filter_map(|i| i.split_once('='));
                for (_, l) in lists.filter(|(k, _)| ["rw", "ro", "root", "access"].contains(k)) {
                    for h in l.split(':') {
                        // *.example.org names the domain; *.lan no one.
                        let any = h.starts_with('*');
                        let h = h.trim_start_matches(['-', '@', '.', '*']);
                        let h = h.split('/').next().unwrap_or("");
                        let host = Some(h.to_string()).filter(|h| {
                            !h.is_empty() && !h.contains('*') && (!any || h.contains('.'))
                        });
                        if host.is_some() && !h.contains('.') && h.contains(char::is_alphabetic) {
                            self.said(Kind::Hostname, h, &[("=", ""), (":", "")]);
                        }
                        self.login(&Login {
                            host,
                            ..Login::default()
                        });
                    }
                }
            }
            _ => {}
        }
    }

    fn walk(&mut self, v: &Value, key: &str, parent: &str) {
        match v {
            Value::Obj(kv) => {
                // A GPT disk's protective MBR: its disk signature is only in
                // its entry's PARTUUID (SIGNATURE-01, which string() leaves
                // for a disk_signature key that a GPT dump hasn't), and load
                // writes it back (load::commands::pmbr_signature).  KIWI's
                // images have one (microos, docs/design/aeon.md M3).
                if key == "protective_mbr" {
                    if let Some(u) = v.at(&["entries", "0", "uuid"]).and_then(Value::as_str) {
                        if is_mbr_partuuid(u.trim()) {
                            self.hex(&u.trim()[..8], Kind::Id);
                        }
                    }
                }
                if v.get("type").and_then(Value::as_str) == Some("zfs_member") {
                    if let Some(l) = v.get("label").and_then(Value::as_str) {
                        self.pool_labels.insert(l.to_string());
                    }
                }
                if key == "md_arrays"
                    || v.get("type").and_then(Value::as_str) == Some("linux_raid_member")
                {
                    if let Some(l) = v.get("label").and_then(Value::as_str) {
                        self.md_labels.insert(l.to_string());
                    }
                }
                for (k, x) in kv {
                    // Not the topology's keys ("vda2 (partition, 1 GiB) ext4
                    // \"photos\""): those are text, holding names.
                    if !k.contains([' ', '"']) {
                        self.vocab.insert(k.clone());
                        for part in k.split(['_', '-', '.', ':', '/']) {
                            self.vocab.insert(part.to_string());
                        }
                    }
                    self.scan(k);
                    self.walk(x, k, key);
                }
            }
            Value::Arr(a) => {
                for x in a {
                    self.walk(x, key, parent);
                }
            }
            Value::Str(s) => self.string(s, key, parent),
            Value::UInt(n) => self.number(*n, key, parent),
            Value::Int(n) if *n > 0 => self.number(*n as u64, key, parent),
            _ => {}
        }
    }

    fn number(&mut self, n: u64, key: &str, parent: &str) {
        if key == "hostid" || (key == "value" && parent == "hostid") {
            if n != 0 {
                self.add(Ident::Dec(n, 8));
            }
        } else if (GUID_KEYS.contains(&key) || (key == "value" && GUID_KEYS.contains(&parent)))
            && n >= 10_000_000
        {
            self.add(Ident::Dec(n, 16));
        }
    }

    fn string(&mut self, s: &str, key: &str, parent: &str) {
        // A PXE entry names its NIC by a MAC() node in its device path,
        // which only some firmware also puts in the description (QEMU's
        // "MAC:5254..."; the Lenovo A100's says only "Realtek PCIe GBE
        // Family Controller"): learned from the load option itself.
        if key == "load_option_hex" {
            for d in load_option_macs(s) {
                if !self
                    .idents
                    .iter()
                    .any(|i| matches!(i, Ident::Hex(x, _, _) if *x == d))
                {
                    self.add(Ident::Hex(d.clone(), d, Kind::Mac));
                }
            }
        }
        if is_blob_key(key) {
            self.blob(key, s);
            return;
        }
        if TYPE_KEYS.contains(&key) {
            for (a, b) in uuid_spans(s) {
                self.types.insert(s[a..b].to_ascii_lowercase());
            }
            return;
        }
        self.scan(&self.shown(s));
        let t = s.trim();
        // An LVM UUID as the whole value of its own key, whatever its
        // letters: scan's lvm_spans wants a digit and a letter so that words
        // don't pass, and vanilla3's lvol0_pmspare had a UUID of letters only
        // (V8, docs/design/vanillaos.md).
        if (key == "id" || key.ends_with("uuid"))
            && pattern_spans(t, &[6, 4, 4, 4, 4, 4, 6], b'-', is_alnum) == [(0, t.len())]
        {
            self.add(Ident::Lvm(t.replace('-', "")));
        }
        // A qube the user named (storage.qubes): redacted as a hostname is,
        // in the LV names made from it too; the stock ones are kept.
        if key == "qube" && parent != "raw_volume" && !t.is_empty() && !generic_qube(t) {
            self.add(Ident::Name(Kind::Hostname, t.to_string()));
        }
        if HOST_KEYS.contains(&key) && !t.is_empty() {
            self.add(Ident::Name(Kind::Hostname, t.to_string()));
            if let Some((short, _)) = t.split_once('.') {
                self.add(Ident::Name(Kind::Hostname, short.to_string()));
            }
        } else if key == "machine_id" {
            if t.len() == 32 && t.bytes().all(is_hex) {
                if let Ok(arr) = <[u8; 16]>::try_from(hex_bytes(&t.to_ascii_lowercase())) {
                    self.add(Ident::Uuid(arr, Kind::MachineId));
                }
            }
        } else if SERIAL_KEYS.contains(&key) && !t.is_empty() {
            self.add(Ident::Name(Kind::Serial, t.to_string()));
            // naa.5002538e..., eui.0025...: the hex also names wwn-0x... links.
            if let Some((_, h)) = t.split_once('.') {
                if h.len() >= 8 && h.bytes().all(is_hex) {
                    self.hex(h, Kind::Id);
                }
            }
        } else if LABEL_KEYS.contains(&key) && !t.is_empty() {
            // md names its arrays "host:N" after the host that made them.
            if let Some((h, n)) = t.rsplit_once(':') {
                if !h.is_empty()
                    && !n.is_empty()
                    && n.bytes().all(|c| c.is_ascii_digit())
                    && !h.contains(['/', ' '])
                {
                    self.add(Ident::Name(Kind::Hostname, h.to_string()));
                }
            }
            self.add(Ident::Name(Kind::Label, s.to_string()));
        } else if ["key_file", "keyfile", "key", "keyfiles", crate::keylink::RESOLVED].contains(&key) {
            self.key_path(t);
        } else if key == "keylocation" || (key == "value" && parent == "keylocation") {
            if let Some(p) = t.strip_prefix("file://") {
                self.key_path(p);
            }
        } else if HEX_KEYS.contains(&key) || (key == "value" && HEX_KEYS.contains(&parent)) {
            let h = t.trim_start_matches("0x");
            if h.len() >= 8 && h.bytes().all(|c| is_hex(c) || c == b'-') {
                self.hex(h, Kind::Id);
            }
        } else if GUID_KEYS.contains(&key) || (key == "value" && GUID_KEYS.contains(&parent)) {
            if let Ok(n) = t.parse::<u64>() {
                self.number(n, key, parent);
            }
        } else if key.ends_with("uuid") || key.ends_with("guid") || key == "uuid" {
            // What isn't canonical (scan has those): FAT's 3051-B739, NTFS's
            // 16 digits, ZFS's decimal pool GUID.  Not an MBR PARTUUID
            // (signature-NN): the signature itself is learned.
            if t.len() >= 8 && t.bytes().all(|c| c.is_ascii_digit()) {
                if let Ok(n) = t.parse::<u64>() {
                    self.add(Ident::Dec(n, 16));
                }
            } else if t.bytes().all(|c| is_hex(c) || c == b'-')
                && t.bytes().filter(|&c| is_hex(c)).count() >= 8
                && uuid_spans(t).is_empty()
                && !is_mbr_partuuid(t)
            {
                self.hex(t, Kind::Id);
            }
        }
    }

    /// A blob's bytes, decoded as `Redactor::value` decodes them.
    fn blob(&mut self, key: &str, s: &str) {
        let b = if is_b64_key(key) {
            crate::bytes::unbase64(s)
        } else if s.len() % 2 == 0 && s.bytes().all(is_hex) {
            Some(hex_bytes(&s.to_ascii_lowercase()))
        } else {
            None
        };
        if let Some(b) = b.filter(|b| !b.is_empty()) {
            self.blobs.push(b);
        }
    }

    fn hex(&mut self, form: &str, kind: Kind) {
        let digits: String = form
            .chars()
            .filter(char::is_ascii_hexdigit)
            .collect::<String>()
            .to_ascii_lowercase();
        if digits.len() >= 8 && digits.bytes().any(|c| c != b'0') {
            let known = self.idents.iter_mut().find_map(|i| match i {
                Ident::Hex(d, f, k) if *d == digits => Some((f, *k)),
                _ => None,
            });
            match known {
                None => self.add(Ident::Hex(digits, form.to_string(), kind)),
                // A FAT on a whole disk has its volume ID as the disk
                // signature too (mkfs.fat's): the form with the dash stands
                // for both.
                Some((f, k)) if k == kind && form.contains('-') && !f.contains('-') => {
                    *f = form.to_string();
                }
                Some(_) => {}
            }
        }
    }

    fn key_path(&mut self, t: &str) {
        // crypttab's "path:device" form; a device isn't a key file.
        let p = t.split(':').next().unwrap_or("");
        if p.starts_with('/') && !p.starts_with("/dev/") && p.len() > 1 && !p.ends_with('/') {
            self.add(Ident::Path(Kind::KeyFile, p.to_string()));
        }
    }

    /// Identifiers inside any text: UUIDs, LVM UUIDs, md UUIDs, MACs, and
    /// user names in home directories.
    fn scan(&mut self, s: &str) {
        if !s.bytes().any(|c| c == b'-' || c == b':' || c == b'/') {
            return;
        }
        for (a, b) in uuid_spans(s) {
            let u = s[a..b].to_ascii_lowercase();
            if let Ok(arr) = <[u8; 16]>::try_from(hex_bytes(&u.replace('-', ""))) {
                self.add(Ident::Uuid(arr, Kind::Uuid));
            }
        }
        for (a, b) in md_spans(s) {
            let u = s[a..b].to_ascii_lowercase().replace(':', "");
            if let Ok(arr) = <[u8; 16]>::try_from(hex_bytes(&u)) {
                self.add(Ident::Uuid(arr, Kind::Uuid));
            }
        }
        for (a, b) in lvm_spans(s) {
            self.add(Ident::Lvm(s[a..b].replace('-', "")));
        }
        for (a, b) in mac_spans(s) {
            let d = s[a..b].replace([':', '-'], "").to_ascii_lowercase();
            if d.bytes().any(|c| c != b'0') && d != "ffffffffffff" {
                if !self
                    .idents
                    .iter()
                    .any(|i| matches!(i, Ident::Hex(x, _, _) if *x == d))
                {
                    self.add(Ident::Hex(d, s[a..b].to_string(), Kind::Mac));
                }
            }
        }
        for ser in link_serials(s) {
            self.add(Ident::Name(Kind::Serial, ser));
        }
        // udisks' mount points.  A folder in /media can be anything else:
        // replaced only there.
        for (u, run) in media_users(s) {
            if run {
                self.add(Ident::Name(Kind::User, u.to_string()));
            } else {
                self.said(Kind::User, u, &[("/media/", "")]);
            }
        }
        for pre in ["/home/", "USERDATA/", "@home/"] {
            let mut from = 0;
            while let Some(i) = s[from..].find(pre) {
                let st = from + i + pre.len();
                // A path that starts there, not one inside another
                // (DragonFly's kernel names its build's /usr/obj/home/USER/),
                // but for the homes of systems whose /home is a link:
                // ostree's /var/home (Silverblue, Kinoite, Bazzite) and
                // FreeBSD 13's /usr/home, themselves where a path starts
                // (RustAudit1 HD4-01); illumos's /export/home, one below
                // /mnt or in a pool there, and one in a btrfs subvolume
                // (@system/home).  "@home" is a subvolume's whole name.
                let head = &s[..from + i];
                let path_char = |c: char| c.is_alphanumeric() || "/_-.@".contains(c);
                let path = &head[head
                    .char_indices()
                    .rev()
                    .take_while(|&(_, c)| path_char(c))
                    .last()
                    .map_or(head.len(), |(i, _)| i)..];
                let home = match pre {
                    "/home/" => {
                        ["", "/var", "/usr", "/export", "/mnt"].contains(&path)
                            || path.ends_with('@')
                            || path.strip_prefix("/mnt/").is_some_and(|p| !p.contains('/'))
                            || path.rsplit('/').next().is_some_and(|p| p.starts_with('@'))
                    }
                    "@home/" => !head.ends_with(char::is_alphanumeric),
                    _ => true,
                };
                if !home {
                    from = st;
                    continue;
                }
                let rest = &s[st..];
                let end = rest
                    .find(|c: char| {
                        "/\"' \t\n:,;)]}".contains(c) || (pre == "USERDATA/" && c == '_')
                    })
                    .unwrap_or(rest.len());
                let u = &rest[..end];
                if user_like(u) && !GENERIC_USERS.contains(&u) {
                    self.add(Ident::Name(Kind::User, u.to_string()));
                }
                from = st;
            }
        }
    }

    /// The pseudonyms, and what's left as it is.
    pub fn seal(self) -> Redactor {
        Sealer::new(self).run()
    }

    /// No pseudonyms, the repositories' passwords hidden all the same
    /// (report-bug's `--no-redact`).
    pub fn seal_passwords(self) -> Redactor {
        Self {
            passwords: self.passwords,
            ..Self::new()
        }
        .seal()
    }
}
