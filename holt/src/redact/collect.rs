//! What names a machine or a person, learned from dumps and from the free
//! text that goes into a bug report beside them.
//!
//! A `Collector` is told of everything the report will hold and keeps two
//! things: the identifiers (`idents`), and what their pseudonyms must keep
//! clear of (`corpus`, `blobs`, `os_words`...).  The order in which it learns
//! matters: the pseudonyms are numbered by it.
//!
//! A dump is searched twice.  `walk` goes by the keys (a `serial`, a
//! `hostid`) and looks into every string for what has a form of its own
//! (`scan`: UUIDs, MAC addresses, homes); `shapes` looks for addresses,
//! servers and login names, in a copy without the passwords.  Free text has
//! no keys: `scan`, and what the text around a word says it is.
//!
//! A name that is missed is published; a word that is taken for a name
//! spoils the report.  So a name that may be a word of the text too is
//! learned as `Ident::Keyed` (`said`), for the places where something beside
//! it says what it is.

use crate::json::Value;
use std::collections::BTreeSet;
use std::net::IpAddr;

use super::redactor::Redactor;
use super::scrub::{is_network_mount, mount_entry, scrub_passwords, scrub_value};
use super::seal::Sealer;
use super::shapes::{
    Login, SAID_BEFORE, esp_places, ip_param_host, ip_spans, iqn_spans, json_names, mail_spans,
    media_users, mount_logins, opened, path_logins, private_host, raw_logins, text_logins,
    word_logins,
};
use super::spans::{
    hex_bytes, is_alnum, is_hex, link_serials, load_option_macs, lvm_spans, mac_spans, md_spans,
    pattern_spans, user_like, uuid_spans,
};
use super::tables::{
    GENERIC_USERS, GUID_KEYS, HEX_KEYS, HOST_KEYS, LABEL_KEYS, SERIAL_KEYS, STRIP_MIN, TYPE_KEYS,
    generic_login, generic_qube, is_b64_key, is_blob_key, is_mbr_partuuid,
};
use super::{Ident, Kind};

/// Learns what to redact.
#[derive(Clone, Default)]
pub struct Collector {
    /// Each once, in the order they were learned.
    pub(super) idents: Vec<Ident>,
    /// UUID-shaped values that name a type (partition types, EFI vendors).
    pub(super) types: BTreeSet<String>,
    /// Lower-case words the OS calls itself: never pseudonyms.
    pub(super) os_words: BTreeSet<String>,
    /// Every object key and its parts between separators ('_', '-'...): a
    /// name that is also one of these can't be replaced as a word.
    pub(super) vocab: BTreeSet<String>,
    /// `zfs_member` labels: pool names, part of the topology.
    pub(super) pool_labels: BTreeSet<String>,
    /// md's array names, "host:name": the labels whose colon is md's.
    pub(super) md_labels: BTreeSet<String>,
    /// All the text seen: no pseudonym may be in it already.
    pub(super) corpus: String,
    /// Every blob's bytes (`_hex`, `_b64` values): a name's stand-in in
    /// binary must not be in one already (`Sealer::standin`).
    pub(super) blobs: Vec<Vec<u8>>,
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
        self.see_text(&v.compact());
        for key in ["id", "id_like", "name", "version_codename", "variant_id"] {
            if let Some(text) = v.str_at(&["os", key]) {
                self.learn_os_words(text);
            }
        }
        self.walk(v, "", "");
        self.shapes(&scrub_value(v), "", "");
    }

    /// The words of an os-release value, with their '-' ("pop-os") and
    /// without.
    fn learn_os_words(&mut self, text: &str) {
        for word in text.split(|c: char| !c.is_ascii_alphanumeric() && c != '-') {
            let word = word.to_ascii_lowercase();
            self.os_words.extend(word.split('-').map(str::to_string));
            self.os_words.insert(word);
        }
    }

    /// A value given on the command line or found outside a dump (a
    /// repository URL, a password file): replaced wherever it appears, if it
    /// has three bytes or more.
    pub fn learn_secret(&mut self, s: &str) {
        if s.len() >= 3 {
            self.see_text(s);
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
        for form in &forms {
            self.see_text(&form.concat());
        }
        self.add(Ident::Keyed(Kind::Secret, value.to_string(), forms));
    }

    /// An sftp repository's server HOST and login name USER (`crate::sftp`:
    /// opendal's `OPENDAL_ENDPOINT` and `OPENDAL_USER` say them apart from
    /// the address): a hostname and a user name, as a dump's are.  An IP
    /// address has no short name; root and the like are kept
    /// (`generic_login`).
    pub fn learn_login(&mut self, user: Option<&str>, host: Option<&str>) {
        // autorewritten
        let host = host.map(str::trim).filter(|h| !h.is_empty());
        if let Some(host) = host {
            self.see_text(host);
            let ip = host.contains(':') || host.bytes().all(|b| b.is_ascii_digit() || b == b'.');
            if ip {
                // `//` says that four numbers are no version (`ip_spans`).
                self.addresses(&format!("//{host}"), false);
            } else {
                self.add(Ident::Name(Kind::Hostname, host.to_string()));
                if let Some((short, _)) = host.split_once('.') {
                    self.add(Ident::Name(Kind::Hostname, short.to_string()));
                }
            }
        }
        let user = user.map(str::trim).filter(|u| !u.is_empty());
        if let Some(user) = user.filter(|u| !generic_login(u)) {
            self.see_text(user);
            self.add(Ident::Name(Kind::User, user.to_string()));
            // In a plan's environment and in a log's: the name may be too
            // short to be replaced as a word.
            let forms = [
                ("OPENDAL_USER=", ""),
                ("\"OPENDAL_USER\",\"", "\""),
                ("\"OPENDAL_USER\", \"", "\""),
            ];
            self.said(Kind::User, user, &forms);
        }
    }

    /// A key file named on the command line (--key-file NAME=FILE).
    pub fn learn_key_file(&mut self, path: &str) {
        self.key_path(path);
    }

    /// A string to strip (report-bug's `--strip-file`: a password hint,
    /// a place's name the user typed): replaced wherever it appears, as an
    /// other identifier, its original never printed.  False for one under
    /// `STRIP_MIN` characters (after trimming), which is left as it is:
    /// replacing it everywhere would take it out of words.
    pub fn learn_strip(&mut self, s: &str) -> bool {
        let s = s.trim();
        if s.chars().count() < STRIP_MIN {
            return false;
        }
        self.see_text(s);
        self.add(Ident::Strip(s.to_string()));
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
    /// is stays as it is (`RustAudit1` H5-01).
    pub fn learn_text(&mut self, s: &str) {
        self.see_text(s);
        let shown = scrub_passwords(s);
        let lines = opened(&shown);
        self.addresses(&lines, true);
        self.learn_names(s, &shown, &lines);
    }

    /// The names of `learn_text`, without the addresses, from text that the
    /// report leaves out (the start of a long log): it may say of a word in
    /// the rest that it is a name.  An address is one wherever it is, and
    /// the thousands in a server's log would each cost a search.
    pub fn learn_cut(&mut self, s: &str) {
        let shown = scrub_passwords(s);
        self.learn_names(s, &shown, &opened(&shown));
    }

    /// The names in the text S.  A password is no name, so servers and login
    /// names are looked for in SHOWN, S as `Redactor::text` shows it, and in
    /// LINES, that with its escapes `opened`.
    fn learn_names(&mut self, s: &str, shown: &str, lines: &str) {
        // autorewritten
        self.scan(&opened(s));
        self.names(lines);
        // `raw_logins` and `json_names` want the backslash of CORP\nancy,
        // which `opened` takes for an escape's.
        for login in text_logins(lines).iter().chain(&raw_logins(shown)) {
            self.login(login);
        }
        for login in json_names(shown).iter().chain(&json_names(lines)) {
            // Not a host whose first label is a word ("home", "backup.lan").
            let word = |h: &str| generic_login(h.split('.').next().unwrap_or(h));
            let host = login.host.as_deref().filter(|h| !word(h));
            self.learn_login(login.user.as_deref(), host);
            self.login(login);
        }
        self.mount_lines(lines);
    }

    /// The pseudonyms, and what's left as it is.
    pub fn seal(self) -> Redactor {
        Sealer::new(self).run()
    }
}

/// Where a login name stands that is said to be one: [before, after].
const USER_FORMS: [(&str, &str); 9] = [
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

/// Where a server stands that is said to be one, besides `SAID_BEFORE`.
const SERVER_FORMS: [(&str, &str); 13] = [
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

/// Whether NAME, a login name or a domain, is someone's own.
fn own_name(name: &str) -> bool {
    user_like(name) && !generic_login(name)
}

/// Whether WORD, of a line of text, says that the line is about a network
/// mount: a filesystem's type (`nfs`, `cifs`), or `mount.nfs:`.
fn says_network(word: &str) -> bool {
    let word = word.trim_end_matches(':');
    let fstype = word.strip_prefix("mount.").unwrap_or(word);
    // NFS has no credentials to hide, so `is_network_mount` leaves it out.
    matches!(fstype, "nfs" | "nfs4") || is_network_mount(fstype, "")
}

impl Collector {
    /// The e-mail and IP addresses in S (FREE text or not: `ip_spans`) and
    /// its iSCSI names.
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
        // autoreviewed: original kept
        for login in path_logins(s) {
            self.login(&login);
        }
        for word in s.split(|c: char| c.is_whitespace() || "\"'".contains(c)) {
            for login in word_logins(word) {
                self.login(&login);
            }
            if let Some(host) = ip_param_host(word) {
                self.add(Ident::Name(Kind::Hostname, host.to_string()));
            }
        }
    }

    /// A server that something names, and its login name.
    fn login(&mut self, login: &Login) {
        if let Some(user) = &login.user {
            self.login_name(user);
        }
        if let Some(host) = &login.host {
            self.server(host, login);
        }
    }

    fn login_name(&mut self, user: &str) {
        // autorewritten
        let mut name = user;
        // CORP\zelda (in JSON CORP\\zelda): as it stands, and each alone.
        if let Some((domain, alone)) = user.rsplit_once('\\') {
            self.add(Ident::Name(Kind::User, user.to_string()));
            let domain = domain.trim_end_matches('\\');
            if own_name(domain) {
                self.add(Ident::Name(Kind::User, domain.to_string()));
            }
            name = alone;
        }
        if own_name(name) {
            self.add(Ident::Name(Kind::User, name.to_string()));
            // One too short to be replaced as a word is replaced in these
            // forms all the same.
            self.said(Kind::User, name, &USER_FORMS);
        }
    }

    /// HOST, which LOGIN names.  One without a domain ("nas", "backup") is a
    /// word of the text too: replaced only where it is said to be a server.
    fn server(&mut self, host: &str, login: &Login) {
        // autorewritten
        if host.parse::<IpAddr>().is_ok() {
            // `//` says that four numbers are no version (`ip_spans`).
            self.addresses(&format!("//{host}"), false);
            return;
        }
        // Not a public site, nor a number.
        if !private_host(host) || !host.contains(char::is_alphabetic) {
            return;
        }
        if host.contains('.') {
            self.add(Ident::Name(Kind::Hostname, host.to_string()));
            return;
        }
        let mut forms = SERVER_FORMS.to_vec();
        forms.extend(SAID_BEFORE.map(|before| (before, "")));
        if login.said {
            forms.push((" on ", ""));
        }
        if login.list {
            forms.push(("", ","));
        }
        self.said(Kind::Hostname, host, &forms);
    }

    /// A NAME replaced only between the two texts of one of FORMS.
    fn said(&mut self, kind: Kind, name: &str, forms: &[(&str, &str)]) {
        let forms = forms
            .iter()
            .map(|(before, after)| [before, name, after].map(str::to_string))
            .collect();
        self.add(Ident::Keyed(kind, name.to_string(), forms));
    }

    /// The servers in S's lines about a network mount (vfstab's, an
    /// attached fstab's, `mount.nfs: ... while mounting nas:/export`).
    fn mount_lines(&mut self, s: &str) {
        // autorewritten
        for line in s.lines() {
            let words = || {
                line.split_whitespace()
                    .map(|w| w.trim_matches(|c: char| "#\"',;()".contains(c)))
            };
            if words().any(says_network) {
                for login in words().flat_map(|w| mount_logins(w, true)) {
                    self.login(&login);
                }
            }
        }
    }
}

impl Collector {
    /// The addresses, servers and login names in V, a dump without its
    /// passwords (`scrub_value`), by their shape and by their key.
    fn shapes(&mut self, v: &Value, key: &str, parent: &str) {
        // autorewritten
        match v {
            Value::Obj(members) => {
                let mount = mount_entry(members);
                for (k, x) in members {
                    if let Some(network) = mount
                        && (k == "spec" || k == "source")
                        && let Some(source) = x.as_str()
                    {
                        for login in mount_logins(source, network) {
                            self.login(&login);
                        }
                    }
                    self.addresses(k, false);
                    self.names(k);
                    self.shapes(x, k, key);
                }
            }
            Value::Arr(items) => {
                for x in items {
                    self.shapes(x, key, parent);
                }
            }
            Value::Str(s) if !is_blob_key(key) && !TYPE_KEYS.contains(&key) => {
                self.addresses(s, false);
                self.names(s);
                // A ZFS property is an object with a "value".
                self.names_under(if key == "value" { parent } else { key }, s);
            }
            _ => {}
        }
    }

    /// The servers and login names in S that only its KEY tells.
    fn names_under(&mut self, key: &str, s: &str) {
        // autorewritten
        match key {
            "vfstab" => self.mount_lines(s),
            // A key server's URL.
            "keylocation" => {
                for login in text_logins(s) {
                    self.login(&login);
                }
            }
            // An HTTP boot entry's Uri(): a name, not only where it is said
            // to be a server, for the load option's bytes hold it too.
            "device_path" => {
                for host in text_logins(s).into_iter().filter_map(|l| l.host) {
                    let name = host.contains(char::is_alphabetic) && !host.contains(':');
                    if name && private_host(&host) {
                        self.add(Ident::Name(Kind::Hostname, host));
                    }
                }
            }
            "mailaddr" | "mailfrom" => self.mail_names(s),
            "sharenfs" if s.starts_with('-') => self.exports_hosts(s),
            "sharenfs" => self.share_hosts(s),
            _ => {}
        }
    }

    /// mdadm.conf's: zelda, zelda@tower, Zelda <zelda@tower>.
    fn mail_names(&mut self, s: &str) {
        // autorewritten
        for word in s.split(|c: char| c.is_whitespace() || "<>,\"".contains(c)) {
            let (user, host) = match word.split_once('@') {
                Some((user, host)) => (user, Some(host)),
                None => (word, None),
            };
            // One with a domain is an address (`mail_spans`).
            if host.is_none_or(|h| !h.contains('.')) {
                self.login(&Login {
                    user: Some(user.to_string()),
                    host: host.map(str::to_string),
                    ..Login::default()
                });
            }
        }
    }

    /// FreeBSD's sharenfs, as exports(5) has it:
    /// `-maproot=root desktop laptop.example.org`.
    fn exports_hosts(&mut self, s: &str) {
        // autorewritten
        for word in s.split_whitespace() {
            // Options, and `-mask 0xffffff00`.
            if word.starts_with('-') || word.starts_with("0x") {
                continue;
            }
            let host = before_slash(word);
            let short = host.contains(char::is_alphabetic) && !host.contains(['.', ':']);
            if short && !generic_login(host) {
                self.said(Kind::Hostname, host, &[(" ", "")]);
            }
            self.share_host(host);
        }
    }

    /// illumos's and Linux's sharenfs:
    /// `rw=desktop:laptop.example.org:@192.168.1.0/24,root=desktop`.
    fn share_hosts(&mut self, s: &str) {
        // autorewritten
        for (option, list) in s.split(',').filter_map(|item| item.split_once('=')) {
            if !["rw", "ro", "root", "access"].contains(&option) {
                continue;
            }
            for item in list.split(':') {
                let host = before_slash(item.trim_start_matches(['-', '@', '.', '*']));
                // *.example.org names the domain; *.lan no one.
                let no_one = item.starts_with('*') && !host.contains('.');
                if host.contains('*') || no_one {
                    continue;
                }
                if host.contains(char::is_alphabetic) && !host.contains('.') {
                    self.said(Kind::Hostname, host, &[("=", ""), (":", "")]);
                }
                self.share_host(host);
            }
        }
    }

    fn share_host(&mut self, host: &str) {
        self.login(&Login {
            host: Some(host.to_string()),
            ..Login::default()
        });
    }
}

/// A network without its mask (192.168.1.0/24).
fn before_slash(s: &str) -> &str {
    s.split_once('/').map_or(s, |(network, _)| network)
}

impl Collector {
    /// What the values in V are by their keys, and what `scan` finds in its
    /// strings and keys.  KEY is V's own (an array's items have the array's),
    /// PARENT that of the object it is in.
    fn walk(&mut self, v: &Value, key: &str, parent: &str) {
        // autorewritten
        match v {
            Value::Obj(members) => {
                self.object(v, key);
                for (k, x) in members {
                    // Not the topology's keys ("vda2 (partition, 1 GiB) ext4
                    // \"photos\""): those are text, holding names.
                    if !k.contains([' ', '"']) {
                        self.vocab.insert(k.clone());
                        let parts = k.split(['_', '-', '.', ':', '/']);
                        self.vocab.extend(parts.map(str::to_string));
                    }
                    self.scan(k);
                    self.walk(x, k, key);
                }
            }
            Value::Arr(items) => {
                for x in items {
                    self.walk(x, key, parent);
                }
            }
            Value::Str(s) => self.string(s, key, parent),
            _ => {
                if let Some(n) = v.as_u64() {
                    self.number(n, key, parent);
                }
            }
        }
    }

    /// What the object V, under KEY, tells as a whole.
    fn object(&mut self, v: &Value, key: &str) {
        // autorewritten
        // A GPT disk's protective MBR: its disk signature is only in its
        // entry's PARTUUID (SIGNATURE-01, which `odd_uuid` leaves for a
        // disk_signature key that a GPT dump hasn't), and load writes it
        // back (load::commands::pmbr_signature).  KIWI's images have one
        // (microos, docs/design/aeon.md M3).
        if key == "protective_mbr"
            && let Some(partuuid) = v.str_at(&["entries", "0", "uuid"]).map(str::trim)
            && is_mbr_partuuid(partuuid)
        {
            self.hex(&partuuid[..8], Kind::Id);
        }
        if let Some(label) = v.get_str("label") {
            let fs = v.get_str("type");
            if fs == Some("zfs_member") {
                self.pool_labels.insert(label.to_string());
            }
            if fs == Some("linux_raid_member") || key == "md_arrays" {
                self.md_labels.insert(label.to_string());
            }
        }
    }

    /// N, where its `property` says that it is a hostid or a ZFS GUID.
    fn number(&mut self, n: u64, key: &str, parent: &str) {
        let key = property(key, parent);
        if key == "hostid" && n != 0 {
            self.add(Ident::Dec(n, 8));
        } else if GUID_KEYS.contains(&key) && n >= 10_000_000 {
            self.add(Ident::Dec(n, 16));
        }
    }

    fn string(&mut self, s: &str, key: &str, parent: &str) {
        // autorewritten
        if is_blob_key(key) {
            // A PXE entry names its NIC by a MAC() node in its device path,
            // which only some firmware also puts in the description (QEMU's
            // "MAC:5254..."; the Lenovo A100's says only "Realtek PCIe GBE
            // Family Controller"): learned from the load option itself.
            if key == "load_option_hex" {
                for mac in load_option_macs(s) {
                    self.hex(&mac, Kind::Mac);
                }
            }
            self.blob(key, s);
            return;
        }
        if TYPE_KEYS.contains(&key) {
            let types = uuid_spans(s).into_iter();
            self.types
                .extend(types.map(|(a, b)| s[a..b].to_ascii_lowercase()));
            return;
        }
        self.scan(s);
        let t = s.trim();
        if t.is_empty() {
            return;
        }
        // An LVM UUID as the whole value of its own key, whatever its
        // letters: scan's lvm_spans wants a digit and a letter so that words
        // don't pass, and vanilla3's lvol0_pmspare had a UUID of letters only
        // (V8, docs/design/vanillaos.md).
        if (key == "id" || key.ends_with("uuid"))
            && pattern_spans(t, &[6, 4, 4, 4, 4, 4, 6], b'-', is_alnum) == [(0, t.len())]
        {
            self.add(Ident::Lvm(t.replace('-', "")));
        }
        let prop = property(key, parent);
        match key {
            // A qube the user named (storage.qubes): redacted as a hostname
            // is, in the LV names made from it too; the stock ones are kept.
            "qube" if parent != "raw_volume" && !generic_qube(t) => {
                self.add(Ident::Name(Kind::Hostname, t.to_string()));
            }
            _ if HOST_KEYS.contains(&key) => {
                self.add(Ident::Name(Kind::Hostname, t.to_string()));
                if let Some((short, _)) = t.split_once('.') {
                    self.add(Ident::Name(Kind::Hostname, short.to_string()));
                }
            }
            "machine_id" if t.len() == 32 && t.bytes().all(is_hex) => {
                if let Ok(id) = <[u8; 16]>::try_from(hex_bytes(t)) {
                    self.add(Ident::Uuid(id, Kind::MachineId));
                }
            }
            _ if SERIAL_KEYS.contains(&key) => {
                self.add(Ident::Name(Kind::Serial, t.to_string()));
                // naa.5002538e..., eui.0025...: the hex also names wwn-0x...
                // links.
                if let Some((_, wwn)) = t.split_once('.')
                    && wwn.bytes().all(is_hex)
                {
                    self.hex(wwn, Kind::Id);
                }
            }
            _ if LABEL_KEYS.contains(&key) => {
                if let Some(host) = md_host(t) {
                    self.add(Ident::Name(Kind::Hostname, host.to_string()));
                }
                // With the spaces around it, which are part of the label.
                self.add(Ident::Name(Kind::Label, s.to_string()));
            }
            "key_file" | "keyfile" | "key" | "keyfiles" | crate::keylink::RESOLVED => {
                self.key_path(t);
            }
            // dmcrypt's lines that are no entry's (mounts::parse_dmcrypt).
            "other_lines" => {
                let key = t.strip_prefix("key=").and_then(crate::mounts::shell_value);
                if let Some(path) = key {
                    self.key_path(&path);
                }
            }
            _ if prop == "keylocation" => {
                if let Some(path) = t.strip_prefix("file://") {
                    // A home is one only where a path starts.
                    self.scan(path);
                    self.key_path(path);
                }
            }
            _ if HEX_KEYS.contains(&prop) => {
                let digits = t.trim_start_matches("0x");
                if digits.bytes().all(hex_or_dash) {
                    self.hex(digits, Kind::Id);
                }
            }
            _ if GUID_KEYS.contains(&prop) => {
                if let Ok(n) = t.parse() {
                    self.number(n, key, parent);
                }
            }
            _ if key.ends_with("uuid") || key.ends_with("guid") => self.odd_uuid(t),
            _ => {}
        }
    }

    /// A UUID or GUID that isn't canonical (`scan` has those): FAT's
    /// 3051-B739, NTFS's 16 digits, ZFS's decimal pool GUID.  Not an MBR
    /// PARTUUID (signature-NN): the signature itself is learned.
    fn odd_uuid(&mut self, t: &str) {
        if t.len() >= 8 && t.bytes().all(|c| c.is_ascii_digit()) {
            if let Ok(n) = t.parse() {
                self.add(Ident::Dec(n, 16));
            }
        } else if t.bytes().all(hex_or_dash) && uuid_spans(t).is_empty() && !is_mbr_partuuid(t) {
            self.hex(t, Kind::Id);
        }
    }
}

fn hex_or_dash(c: u8) -> bool {
    is_hex(c) || c == b'-'
}

/// The key that says what a value is.  A ZFS property is an object with a
/// "value": {"hostid": {"value": 1}}.
fn property<'a>(key: &'a str, parent: &'a str) -> &'a str {
    if key == "value" { parent } else { key }
}

/// The host in an md array's name: "host:N", after the one that made it.
fn md_host(label: &str) -> Option<&str> {
    let (host, n) = label.rsplit_once(':')?;
    let numbered = !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit());
    (numbered && !host.is_empty() && !host.contains(['/', ' '])).then_some(host)
}

impl Collector {
    /// A blob's bytes, decoded as `Redactor::value` decodes them.
    fn blob(&mut self, key: &str, s: &str) {
        // autorewritten
        let bytes = if is_b64_key(key) {
            crate::bytes::unbase64(s).unwrap_or_default()
        } else if s.len().is_multiple_of(2) && s.bytes().all(is_hex) {
            hex_bytes(s)
        } else {
            Vec::new()
        };
        if !bytes.is_empty() {
            self.blobs.push(bytes);
        }
    }

    /// An identifier known by its hex digits, FORM being how it is written:
    /// eight digits or more, not all 0.
    fn hex(&mut self, form: &str, kind: Kind) {
        // autorewritten
        let mut digits = form.to_ascii_lowercase();
        digits.retain(|c| c.is_ascii_hexdigit());
        if digits.len() < 8 || digits.bytes().all(|c| c == b'0') {
            return;
        }
        let known = self.idents.iter_mut().find_map(|i| match i {
            Ident::Hex(d, f, k) if *d == digits => Some((f, *k)),
            _ => None,
        });
        match known {
            None => self.add(Ident::Hex(digits, form.to_string(), kind)),
            // A FAT on a whole disk has its volume ID as the disk signature
            // too (mkfs.fat's): the form with the dash stands for both.
            Some((first, k)) if k == kind && form.contains('-') && !first.contains('-') => {
                *first = form.to_string();
            }
            Some(_) => {}
        }
    }

    /// A key file's path, also in crypttab's "path:device" form.  A device
    /// isn't a key file, nor is a folder.
    fn key_path(&mut self, t: &str) {
        let path = t.split(':').next().unwrap_or("");
        if path.starts_with('/') && !path.starts_with("/dev/") && !path.ends_with('/') {
            self.add(Ident::Path(Kind::KeyFile, path.to_string()));
        }
    }

    /// Identifiers inside any text: UUIDs, md UUIDs, LVM UUIDs, MACs, the
    /// serials in links, and user names in mount points and homes.
    fn scan(&mut self, s: &str) {
        // autorewritten
        // Most of a dump's strings end here.  Of all that follows only a MAC
        // address without colons (enx525400123456, MAC(525400123456)) can be
        // in a text that has none of these.
        if !s.bytes().any(|c| matches!(c, b'-' | b':' | b'/')) {
            return;
        }
        for (a, b) in uuid_spans(s).into_iter().chain(md_spans(s)) {
            if let Ok(id) = <[u8; 16]>::try_from(hex_bytes(&s[a..b].replace(['-', ':'], ""))) {
                self.add(Ident::Uuid(id, Kind::Uuid));
            }
        }
        for (a, b) in lvm_spans(s) {
            self.add(Ident::Lvm(s[a..b].replace('-', "")));
        }
        for (a, b) in mac_spans(s) {
            self.mac(&s[a..b]);
        }
        for serial in link_serials(s) {
            self.add(Ident::Name(Kind::Serial, serial));
        }
        // An ESP copy's place: a volume ID that no key says is one (a kernel
        // name, as every device's, is kept).
        for name in esp_places(s) {
            if is_mbr_partuuid(name) {
                self.hex(&name[..8], Kind::Id);
            } else {
                self.odd_uuid(name);
            }
        }
        // udisks' mount points.  A folder in /media can be anything else:
        // replaced only there.
        for (user, run) in media_users(s) {
            if run {
                self.add(Ident::Name(Kind::User, user.to_string()));
            } else {
                self.said(Kind::User, user, &[("/media/", "")]);
            }
        }
        self.home_users(s);
    }

    /// A MAC address, in the form it was first seen in; neither
    /// 00:00:00:00:00:00 nor the broadcast address.
    fn mac(&mut self, form: &str) {
        let digits = form.replace([':', '-'], "").to_ascii_lowercase();
        let known = |i: &Ident| matches!(i, Ident::Hex(d, _, _) if *d == digits);
        if digits != "000000000000" && digits != "ffffffffffff" && !self.idents.iter().any(known) {
            self.add(Ident::Hex(digits, form.to_string(), Kind::Mac));
        }
    }

    /// The user names in home directories, Ubuntu's datasets for them
    /// (`USERDATA/zelda_x7k2p9`) and btrfs's subvolumes (@home/zelda).
    fn home_users(&mut self, s: &str) {
        // autorewritten
        for homes in ["/home/", "USERDATA/", "@home/"] {
            for (at, _) in s.match_indices(homes) {
                let (head, rest) = (&s[..at], &s[at + homes.len()..]);
                let real = match homes {
                    "/home/" => home_follows(head),
                    // "@home" is a subvolume's whole name.
                    "@home/" => !head.ends_with(char::is_alphanumeric),
                    _ => true,
                };
                let ends = |c| "/\"' \t\n:,;)]}".contains(c) || (homes == "USERDATA/" && c == '_');
                let user = rest.split(ends).next().unwrap_or("");
                if real && user_like(user) && !GENERIC_USERS.contains(&user) {
                    self.add(Ident::Name(Kind::User, user.to_string()));
                }
            }
        }
    }
}

/// Whether a "/home/" right after HEAD holds the users' homes: where a path
/// starts, not inside another (`DragonFly`'s kernel names its build's
/// /usr/obj/home/USER/), but for
/// - systems whose /home is a link: ostree's /var/home (Silverblue, Kinoite,
///   Bazzite) and FreeBSD 13's /usr/home, themselves where a path starts
///   (`RustAudit1` HD4-01), and illumos's /export/home;
/// - one in /mnt or in a pool there;
/// - one in a btrfs subvolume (@system/home) or right after an '@'.
fn home_follows(head: &str) -> bool {
    // autorewritten
    let in_path = |c: char| c.is_alphanumeric() || "/_-.@".contains(c);
    let path = &head[head.trim_end_matches(in_path).len()..];
    let folder = path.rsplit('/').next().unwrap_or("");
    ["", "/var", "/usr", "/export", "/mnt"].contains(&path)
        || path
            .strip_prefix("/mnt/")
            .is_some_and(|pool| !pool.contains('/'))
        || folder.starts_with('@')
        || folder.ends_with('@')
}
