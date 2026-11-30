//! Redaction for bug reports (`bko-holt report-bug`).  GitHub issues are
//! public, and a dump names the machine: its hostname, machine-id, every
//! UUID and GUID, disk serials and WWIDs, labels, user names (in /home
//! paths), key-file paths and MAC addresses.  Each of those gets a
//! pseudonym, the same one everywhere it appears, in every form it takes
//! (upper and lower case, with and without dashes, md's colon form, the
//! device-mapper escaping, GPT's mixed-endian bytes in an EFI load option),
//! so a reference from fstab to a partition, or from a dm name to its LUKS
//! header, still resolves.  Sizes, offsets, feature flags, partition and
//! filesystem types, kernel device names and the topology stay as they are,
//! and so do names that identify no one (an installer's default hostname,
//! labels such as EFI or swap0).  A recovery key and a `password=` item's
//! value (LILO's) are never in a report, `--no-redact` or not.
//!
//! A `Collector` learns the identifiers from one or more dumps (and any
//! extra values, such as a repository URL), then `seal` gives the
//! `Redactor` that rewrites JSON and text with them.  `unredact` maps the
//! pseudonyms back, which is how the tests prove that `load`'s plan of a
//! redacted dump is the plan of the original.

use crate::json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    Hostname,
    MachineId,
    Uuid,
    Serial,
    Label,
    User,
    KeyFile,
    Mac,
    /// ZFS GUIDs, hostids, MBR disk signatures, FAT and NTFS serials, DUIDs.
    Id,
    /// A repository, a password file: given on load's command line.
    Secret,
}

impl Kind {
    /// Every kind, in the summary's order (report-bug's `--no-redact` line
    /// names them all from here, so it can't drift).
    pub const ALL: [Self; 10] = [
        Self::Hostname,
        Self::MachineId,
        Self::Uuid,
        Self::Serial,
        Self::Label,
        Self::User,
        Self::KeyFile,
        Self::Mac,
        Self::Id,
        Self::Secret,
    ];

    pub fn plural(self) -> &'static str {
        match self {
            Self::Hostname => "hostnames",
            Self::MachineId => "machine-ids",
            Self::Uuid => "UUIDs and GUIDs",
            Self::Serial => "serial numbers and WWIDs",
            Self::Label => "labels",
            Self::User => "user names",
            Self::KeyFile => "key-file paths",
            Self::Mac => "MAC addresses",
            Self::Id => {
                "other identifiers (ZFS GUIDs, hostids, disk signatures, FAT/NTFS serials, DUIDs)"
            }
            Self::Secret => "repositories and password-file paths",
        }
    }

    /// Whether the summary may print the originals (on the terminal only).
    pub fn shown(self) -> bool {
        matches!(
            self,
            Self::Hostname | Self::Label | Self::User | Self::KeyFile | Self::Serial | Self::Secret
        )
    }
}

/// One identifier: what it was, and what the bundle calls it.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub kind: Kind,
    pub original: String,
    pub pseudonym: String,
}

/// Where a substitution may match.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Edge {
    /// Anywhere (long, random-looking forms).
    Any,
    /// Not inside a longer run of letters and digits.
    Word,
    /// Not inside a longer run of hex digits ("0x02290173" and
    /// "02290173-01" hold the signature 02290173; "1102290173" doesn't).
    Hex,
    /// Not followed by a letter or digit ("/system.key" at the end of any
    /// path, not in "/system.keys").
    Right,
    /// Not preceded by one (a serial in FreeBSD's DISK-SERIALp2).
    Left,
}

impl Edge {
    fn fits(self, b: &[u8], i: usize, len: usize) -> bool {
        let edge = |c: u8| match self {
            Self::Any => false,
            Self::Word | Self::Right | Self::Left => is_alnum(c),
            Self::Hex => is_hex(c),
        };
        (self == Self::Right || i == 0 || !edge(b[i - 1]))
            && (self == Self::Left || b.get(i + len).is_none_or(|&c| !edge(c)))
    }
}

#[derive(Clone, Debug)]
struct Sub {
    from: String,
    to: String,
    edge: Edge,
    /// Whether it applies in JSON object keys too.  A string to strip
    /// doesn't: one that is a word bko-holt's documents use as a key
    /// ("disks", "boot") would leave the report's JSON no layout.
    in_keys: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Ident {
    /// 16 bytes in the order the canonical text form prints them.
    Uuid([u8; 16], Kind),
    /// LVM's 32 letters and digits (printed 6-4-4-4-4-4-6).
    Lvm(String),
    /// Hex digits, lower case, without separators; the form first seen.
    Hex(String, String, Kind),
    /// A decimal number and the width of its hex form (16 for ZFS GUIDs as
    /// GRUB prints them, 8 for a hostid).
    Dec(u64, usize),
    Name(Kind, String),
    Path(Kind, String),
    /// A string given to be stripped (report-bug's `--strip-file`): replaced
    /// wherever it appears, as an other identifier.
    Strip(String),
}

const HOST_KEYS: [&str; 4] = ["hostname", "creation_host", "homehost", "nodename"];
const SERIAL_KEYS: [&str; 4] = ["serial", "wwid", "serial_number", "wwn"];
const LABEL_KEYS: [&str; 5] = [
    "label",
    "partlabel",
    "boot_sector_label",
    "volume_label",
    "fs_label",
];
const GUID_KEYS: [&str; 6] = [
    "guid",
    "pool_guid",
    "top_guid",
    "vdev_guid",
    "load_guid",
    "vdev_root_guid",
];
const HEX_KEYS: [&str; 5] = ["disk_signature", "duid", "hostid", "ufsid", "volume_id"];
/// Keys whose UUID values are well known, not identifiers.
const TYPE_KEYS: [&str; 5] = [
    "type",
    "type_guid",
    "parttype",
    "partition_type",
    "vendor_guid",
];
/// EFI vendors and the like: the same on every machine.
const WELL_KNOWN: [&str; 7] = [
    crate::efi::GLOBAL,
    crate::efi::LOADER,
    crate::efi::SHIM,
    "77fa9abd-0359-4d32-bd60-28f4e78f784b", // Microsoft
    "d719b2cb-3d3a-4596-a3bc-dad00e67656f", // EFI image security database
    "00000000-0000-0000-0000-000000000000",
    "ffffffff-ffff-ffff-ffff-ffffffffffff",
];
/// Hostnames installers give and live systems use: they identify no one.
const GENERIC_HOSTS: [&str; 43] = [
    "",
    "(none)",
    "localhost",
    "localhost.localdomain",
    "localdomain",
    "<system>",
    "any",
    "debian",
    "ubuntu",
    "ubuntu-server",
    "fedora",
    "archlinux",
    "archiso",
    "alpine",
    "nixos",
    "freebsd",
    "openbsd",
    "netbsd",
    "dragonfly",
    "omnios",
    "openindiana",
    "haiku",
    "void",
    "voidlinux",
    "mint",
    "zorin",
    "pop-os",
    "rocky",
    "backotter",
    "rescue",
    // PikaOS's installer copies the live system's hostname into every install.
    "pikaos",
    // Kali's installer's default hostname.
    "kali",
    // Proxmox VE's installer's default hostname.
    "pve",
    // Guix System: its installer's and `guix system image`'s hostnames.
    "gnu",
    "guix",
    // Vanilla OS's installer names every install so (the first-setup
    // renames it), and LVM records it as each VG's creation_host.
    "vanilla",
    // TrueNAS's installer's default hostname.
    "truenas",
    // The ZFSBootMenu Void guests' hostnames (testvm/make-void-zfs.sh).
    "void-zbm",
    "void-zbm-enc",
    // Solus: its live system's hostname, and the solus49 guest's
    // (testvm/make-solus.sh names it after the guest).
    "solus",
    "solus49",
    // Qubes OS: dom0's hostname on every install.
    "dom0",
    // SteamOS: the hostname of every Deck image (docs/design/steamos.md).
    "steamdeck",
];
/// Labels (lower case, trailing digits and '*' dropped) that installers
/// and partitioners write: kept, because they help and identify no one.
const GENERIC_LABELS: [&str; 97] = [
    "",
    "efi",
    "esp",
    "efi system partition",
    "efi system",
    "efi-system",
    "efiboot",
    "bios",
    "biosboot",
    "bios boot partition",
    // Hybrid ISO images (xorriso: EFISYS, Gap1, Appended2...) and BackOtter's
    // and Haiku's own images.
    "efisys",
    "iso",
    "iso9660",
    "gap",
    "appended",
    "haiku esp",
    "backotter root",
    "backotter config",
    "bios boot",
    "boot",
    "root",
    "rootfs",
    "swap",
    "home",
    "var",
    "tmp",
    "usr",
    "srv",
    "data",
    "system",
    "grub",
    "grub2",
    "loader",
    "zfs",
    "zroot",
    "rpool",
    "bpool",
    "gptboot",
    "gptzfs",
    "gptswap",
    "freebsd",
    "freebsd-boot",
    "freebsd-zfs",
    "freebsd-swap",
    "freebsd-ufs",
    "haiku",
    "redox",
    "genode",
    "noname",
    "no name",
    "linux",
    "linux filesystem",
    "linux swap",
    "primary",
    "logical",
    "microsoft reserved partition",
    "basic data partition",
    "keystore-rpool",
    "nixboot",
    "nixos",
    "backotter",
    "zram",
    // PikaOS's installers: GPT names, and pikainstall's file system labels
    // (the 2.0.5 GTK installer's auto_xfs labels /boot's ext4 "PikaOS").
    "linux-efi",
    "linux-boot",
    "linux-root",
    "linux-home",
    "pikaboot",
    "pikaroot",
    "pikahome",
    "pikaos",
    // Vanilla OS's installer (ABRoot): the GPT names it gives and copies
    // to the file system labels, the VG names, and the roots' and init
    // LV's labels, the same on every install (crate::abroot).
    "vos-a",
    "vos-b",
    "vos-var",
    "vos-boot",
    "vos-init",
    "vos-efi",
    "vos-root",
    // elementary OS's installer (distinst): the LUKS mapping its encrypted
    // install opens the PV as (its VG is "data", above).
    "cryptdata",
    // Solus's live ISO (its volume label names no architecture, so
    // release_label doesn't take it).
    "soluslivexfce",
    // Ubuntu Core's pc gadget: GPT names and file system labels, and the
    // LUKS2 labels of its encrypted ones (crate::snapcore).
    "ubuntu-seed",
    "ubuntu-boot",
    "ubuntu-save",
    "ubuntu-data",
    "ubuntu-save-enc",
    "ubuntu-data-enc",
    // Qubes OS's installer: its VG and its two thin pools, the same on
    // every install (docs/design/qubes.md).
    "qubes_dom0",
    "root-pool",
    "vm-pool",
    // SteamOS: the GPT names of its two slots (crate::steamos; esp, home
    // and the filesystem labels efi, rootfs and var are above).
    "efi-a",
    "efi-b",
    "rootfs-a",
    "rootfs-b",
    "var-a",
    "var-b",
    // KDE Linux's installer and live image: the root partition's GPT name
    // (its ESP's is "ESP"), the live ISO's root and sysext partitions
    // (docs/design/kde-linux.md).
    "kdelinux",
    "kdelinuxlive",
    "kdelinuxliveext",
];
/// The qubes Qubes OS 4.3 makes itself (its initial setup's system and
/// default qubes, its templates, Whonix's): kept in qube names
/// (storage.qubes) and the LV names made from them; a qube the user named
/// is redacted like a hostname.
const GENERIC_QUBES: [&str; 14] = [
    "dom0",
    "sys-net",
    "sys-firewall",
    "sys-usb",
    "sys-whonix",
    "default-dvm",
    "default-mgmt-dvm",
    "personal",
    "work",
    "untrusted",
    "vault",
    "anon-whonix",
    "fedora-44-xfce",
    "debian-13-xfce",
];

/// A stock qube's name (`GENERIC_QUBES`, a template's fedora-N-* or
/// debian-N-*, or Whonix's whonix-*).
fn generic_qube(q: &str) -> bool {
    let l = q.to_ascii_lowercase();
    let template = |p: &str| {
        l.strip_prefix(p)
            .and_then(|r| r.split_once('-'))
            .is_some_and(|(n, rest)| {
                !n.is_empty()
                    && n.bytes().all(|c| c.is_ascii_digit())
                    && ["xfce", "minimal", "gnome", "kde"]
                        .iter()
                        .any(|f| rest == *f || rest.starts_with(&format!("{f}-")))
            })
    };
    GENERIC_QUBES.contains(&l.as_str())
        || l.starts_with("whonix-")
        || template("fedora-")
        || template("debian-")
        || l.ends_with("-dm") && GENERIC_QUBES.contains(&l.trim_end_matches("-dm"))
}
/// Ubuntu names the datasets for /home and /root `USERDATA/home_ID` and
/// `USERDATA/root_ID`.
const GENERIC_USERS: [&str; 3] = ["root", "home", "lost+found"];

/// The shortest string `Collector::learn_strip` takes.
pub const STRIP_MIN: usize = 3;

/// Learns what to redact.
#[derive(Default)]
pub struct Collector {
    idents: Vec<Ident>,
    /// UUID-shaped values that name a type (partition types, EFI vendors).
    types: BTreeSet<String>,
    /// Lower-case words the OS calls itself: never pseudonyms.
    os_words: BTreeSet<String>,
    /// Every object key and its '_'/'-' parts: a name that is also one of
    /// these can't be replaced as a word.
    vocab: BTreeSet<String>,
    /// `zfs_member` labels: pool names, part of the topology.
    pool_labels: BTreeSet<String>,
    /// md's array names, "host:name": the labels whose colon is md's.
    md_labels: BTreeSet<String>,
    corpus: String,
}

/// A release medium's volume label: a system's name, its version and an
/// architecture ("Ubuntu-Server 26.04.1 LTS amd64", "Fedora-S-dvd-x86_64-44").
fn release_label(low: &str) -> bool {
    const SYSTEMS: [&str; 21] = [
        "ubuntu",
        "debian",
        "fedora",
        "rocky",
        "alma",
        "arch",
        "linuxmint",
        "mint",
        "pop",
        "zorin",
        "opensuse",
        "nixos",
        "pikaos",
        "kali",
        "proxmox",
        "guix",
        "truenas",
        "elementary",
        "elementaryos",
        "solus",
        "qubes",
    ];
    const ARCHES: [&str; 5] = ["amd64", "x86_64", "x86-64", "arm64", "aarch64"];
    let first = low
        .split(|c: char| !c.is_ascii_alphanumeric())
        .next()
        .unwrap_or("");
    SYSTEMS.contains(&first)
        && ARCHES.iter().any(|a| low.contains(a))
        && low.bytes().any(|c| c.is_ascii_digit())
}

fn is_hex(c: u8) -> bool {
    c.is_ascii_hexdigit()
}

fn is_alnum(c: u8) -> bool {
    c.is_ascii_alphanumeric()
}

fn hex_val(c: u8) -> u8 {
    (c as char).to_digit(16).unwrap_or(0) as u8
}

fn hex_bytes(h: &str) -> Vec<u8> {
    h.as_bytes()
        .chunks(2)
        .map(|p| (hex_val(p[0]) << 4) | hex_val(*p.get(1).unwrap_or(&b'0')))
        .collect()
}

/// The UUID-shaped runs in `s`: 8-4-4-4-12 hex digits, not inside a longer
/// run of letters and digits.
fn uuid_spans(s: &str) -> Vec<(usize, usize)> {
    pattern_spans(s, &[8, 4, 4, 4, 12], b'-', is_hex)
}

fn lvm_spans(s: &str) -> Vec<(usize, usize)> {
    pattern_spans(s, &[6, 4, 4, 4, 4, 4, 6], b'-', is_alnum)
        .into_iter()
        .filter(|&(a, b)| {
            let t = &s.as_bytes()[a..b];
            t.iter().any(u8::is_ascii_digit)
                && t.iter().any(u8::is_ascii_alphabetic)
                && !t.iter().all(|&c| is_hex(c) || c == b'-')
        })
        .collect()
}

fn md_spans(s: &str) -> Vec<(usize, usize)> {
    pattern_spans(s, &[8, 8, 8, 8], b':', is_hex)
}

fn mac_spans(s: &str) -> Vec<(usize, usize)> {
    let mut out = pattern_spans(s, &[2, 2, 2, 2, 2, 2], b':', is_hex);
    // EFI's "MAC:525400123456" (a PXE entry's description) and "MAC(5254...".
    for pre in ["MAC:", "MAC("] {
        let b = s.as_bytes();
        let mut from = 0;
        while let Some(i) = s[from..].find(pre) {
            let st = from + i + pre.len();
            if b.len() >= st + 12
                && b[st..st + 12].iter().all(|&c| is_hex(c))
                && b.get(st + 12).is_none_or(|&c| !is_hex(c))
            {
                out.push((st, st + 12));
            }
            from = st;
        }
    }
    out
}

/// The MAC addresses in an EFI load option (`load_option_hex`: attributes,
/// the device path's length, the description in UTF-16 to its NUL, then
/// the device path): each `MAC()` node's (type 3, subtype 11) first six
/// bytes, as 12 lower-case hex digits, none all zero or all ff.  A load
/// option that doesn't parse gives what was read before it stopped.
fn load_option_macs(h: &str) -> Vec<String> {
    let h = h.trim();
    if h.len() % 2 != 0 || !h.bytes().all(is_hex) {
        return Vec::new();
    }
    let b = hex_bytes(&h.to_ascii_lowercase());
    if b.len() < 6 {
        return Vec::new();
    }
    let path_len = usize::from(u16::from_le_bytes([b[4], b[5]]));
    let mut i = 6;
    while i + 1 < b.len() && (b[i], b[i + 1]) != (0, 0) {
        i += 2;
    }
    i += 2;
    let end = i.saturating_add(path_len).min(b.len());
    let mut out = Vec::new();
    while i + 4 <= end {
        let (ty, sub, len) = (
            b[i],
            b[i + 1],
            usize::from(u16::from_le_bytes([b[i + 2], b[i + 3]])),
        );
        if len < 4 || i + len > end || (ty, sub) == (0x7f, 0xff) {
            break;
        }
        if (ty, sub) == (3, 11) && len >= 10 {
            let mac: String = b[i + 4..i + 10]
                .iter()
                .map(|x| format!("{x:02x}"))
                .collect();
            if mac.bytes().any(|c| c != b'0') && mac != "ffffffffffff" && !out.contains(&mac) {
                out.push(mac);
            }
        }
        i += len;
    }
    out
}

fn pattern_spans(s: &str, groups: &[usize], sep: u8, ok: fn(u8) -> bool) -> Vec<(usize, usize)> {
    let b = s.as_bytes();
    let len: usize = groups.iter().sum::<usize>() + groups.len() - 1;
    let mut out = Vec::new();
    let mut i = 0;
    while i + len <= b.len() {
        let before_ok = i == 0 || !(is_alnum(b[i - 1]) || (sep == b':' && b[i - 1] == b':'));
        let after_ok = b
            .get(i + len)
            .is_none_or(|&c| !(is_alnum(c) || (sep == b':' && c == b':')));
        if before_ok && after_ok && fits(&b[i..i + len], groups, sep, ok) {
            out.push((i, i + len));
            i += len;
        } else {
            i += 1;
        }
    }
    out
}

fn fits(t: &[u8], groups: &[usize], sep: u8, ok: fn(u8) -> bool) -> bool {
    let mut p = 0;
    for (n, g) in groups.iter().enumerate() {
        if n > 0 {
            if t[p] != sep {
                return false;
            }
            p += 1;
        }
        if !t[p..p + g].iter().all(|&c| ok(c)) {
            return false;
        }
        p += g;
    }
    true
}

/// A user name as /etc/passwd allows it.
fn user_like(u: &str) -> bool {
    let b = u.as_bytes();
    !b.is_empty()
        && b.len() <= 32
        && (b[0].is_ascii_alphabetic() || b[0] == b'_')
        && b.iter()
            .all(|&c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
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
    /// UUIDs, MACs, by-id serials).  A bare name with nothing around it to
    /// say what it is stays as it is (`RustAudit1` H5-01).
    pub fn learn_text(&mut self, s: &str) {
        self.see_text(s);
        self.scan(s);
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
            return;
        }
        if TYPE_KEYS.contains(&key) {
            for (a, b) in uuid_spans(s) {
                self.types.insert(s[a..b].to_ascii_lowercase());
            }
            return;
        }
        self.scan(s);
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
        } else if ["key_file", "keyfile", "key", "keyfiles"].contains(&key) {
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

    fn hex(&mut self, form: &str, kind: Kind) {
        let digits: String = form
            .chars()
            .filter(char::is_ascii_hexdigit)
            .collect::<String>()
            .to_ascii_lowercase();
        if digits.len() >= 8 && digits.bytes().any(|c| c != b'0') {
            if !self
                .idents
                .iter()
                .any(|i| matches!(i, Ident::Hex(d, _, _) if *d == digits))
            {
                self.add(Ident::Hex(digits, form.to_string(), kind));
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
            let d = s[a..b].replace(':', "").to_ascii_lowercase();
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
        for pre in ["/home/", "USERDATA/"] {
            let mut from = 0;
            while let Some(i) = s[from..].find(pre) {
                let st = from + i + pre.len();
                // A path that starts there, not one inside another
                // (DragonFly's kernel names its build's /usr/obj/home/USER/),
                // but for the homes of systems whose /home is a link:
                // ostree's /var/home (Silverblue, Kinoite, Bazzite) and
                // FreeBSD 13's /usr/home, themselves where a path starts
                // (RustAudit1 HD4-01).
                let head = &s[..from + i];
                let path_char = |c: char| c.is_alphanumeric() || "/_-.".contains(c);
                let linked_home = ["/var", "/usr"].iter().any(|p| {
                    head.strip_suffix(p)
                        .is_some_and(|h| !h.chars().next_back().is_some_and(path_char))
                });
                if pre == "/home/"
                    && head.chars().next_back().is_some_and(path_char)
                    && !linked_home
                {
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
}

/// The serial numbers in /dev/disk/by-id links (udev's BUS-MODEL_SERIAL,
/// with spaces as '_') and FreeBSD's diskid/DISK-SERIAL: a device whose
/// serial is nowhere else in the dump (a CD drive, a USB stick) still has
/// it there.
fn link_serials(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    for (pre, buses) in [
        (
            "by-id/",
            &[
                "ata-",
                "scsi-",
                "usb-",
                "nvme-",
                "mmc-",
                "ieee1394-",
                "memstick-",
                "virtio-",
                "cciss-",
            ][..],
        ),
        ("diskid/", &["DISK-"][..]),
    ] {
        let mut from = 0;
        while let Some(i) = s[from..].find(pre) {
            let st = from + i + pre.len();
            from = st;
            let rest = &s[st..];
            let name = &rest[..rest
                .find(|c: char| c == '"' || c == '/' || c.is_whitespace() || c == ',')
                .unwrap_or(rest.len())];
            let Some(bus) = buses.iter().find(|b| name.starts_with(**b)) else {
                continue;
            };
            let mut id = &name[bus.len()..];
            // -part3 (udev), -0:0 (a USB LUN), p3 / s1a (FreeBSD's slices).
            if let Some(p) = id
                .rfind("-part")
                .filter(|&p| id[p + 5..].bytes().all(|c| c.is_ascii_digit()) && p + 5 < id.len())
            {
                id = &id[..p];
            }
            if let Some(p) = id.rfind('-').filter(|&p| {
                id[p + 1..].contains(':')
                    && id[p + 1..].bytes().all(|c| c.is_ascii_digit() || c == b':')
            }) {
                id = &id[..p];
            }
            let mut segs: Vec<&str> = id.split('_').collect();
            // nvme-MODEL_SERIAL_1: the namespace.
            if segs.len() > 2
                && segs
                    .last()
                    .is_some_and(|l| l.len() <= 2 && l.bytes().all(|c| c.is_ascii_digit()))
            {
                segs.pop();
            }
            let ser = if *bus == "DISK-" {
                strip_slice(id)
            } else if segs.len() >= 2 {
                segs.last().copied().unwrap_or("")
            } else {
                ""
            };
            if ser.len() >= 4 && !out.iter().any(|x| x == ser) {
                out.push(ser.to_string());
            }
        }
    }
    out
}

/// FreeBSD's partition suffix: p2, s1, s1a.
fn strip_slice(id: &str) -> &str {
    let b = id.as_bytes();
    let mut e = b.len();
    if e > 0 && (b'a'..=b'h').contains(&b[e - 1]) && e > 1 && b[e - 2].is_ascii_digit() {
        e -= 1;
    }
    let digits_end = e;
    while e > 0 && b[e - 1].is_ascii_digit() {
        e -= 1;
    }
    if e < digits_end && e > 1 && (b[e - 1] == b'p' || b[e - 1] == b's') {
        &id[..e - 1]
    } else {
        id
    }
}

fn is_mbr_partuuid(t: &str) -> bool {
    let b = t.as_bytes();
    b.len() == 11
        && b[8] == b'-'
        && b[..8].iter().all(|&c| is_hex(c))
        && b[9..].iter().all(|&c| is_hex(c))
}

pub fn is_blob_key(key: &str) -> bool {
    is_hex_blob_key(key) || is_b64_key(key)
}

fn is_hex_blob_key(key: &str) -> bool {
    key.ends_with("_hex") || key == "first_bytes"
}

pub fn is_b64_key(key: &str) -> bool {
    key == "b64" || key.ends_with("_b64")
}

struct Sealer {
    c: Collector,
    corpus_lc: String,
    /// `corpus_lc` without '-' and ':': the digits of hex identifiers
    /// whatever their separators.
    corpus_hex: String,
    r: Redactor,
    counters: HashMap<&'static str, u64>,
}

impl Sealer {
    fn new(c: Collector) -> Self {
        let corpus_lc = c.corpus.to_ascii_lowercase();
        let corpus_hex = corpus_lc.replace(['-', ':'], "");
        Self {
            c,
            corpus_lc,
            corpus_hex,
            r: Redactor::default(),
            counters: HashMap::new(),
        }
    }

    /// The next free number for pseudonyms made by `f`: one that appears
    /// nowhere in the input, so `unredact` can't mistake input for a
    /// pseudonym.  A hex pseudonym's digits mustn't appear with separators
    /// either: they would be another hex identifier's digits (a redacted
    /// dump redacted again, `check_plan` on a corpus dump: microos's FAT
    /// volume ID BC00-0002 and its protective MBR's bc000001-01, which took
    /// bc000002 and so came out as the volume ID's original; M3,
    /// docs/design/aeon.md).
    fn next(&mut self, tag: &'static str, f: impl Fn(u64) -> Vec<String>) -> Vec<String> {
        loop {
            let n = self.counters.entry(tag).or_insert(0);
            *n += 1;
            let forms = f(*n);
            let taken = |x: &String| {
                let l = x.to_ascii_lowercase();
                self.corpus_lc.contains(&l) || (tag == "hex" && self.corpus_hex.contains(&l))
            };
            if forms.iter().all(|x| x.len() < 3 || !taken(x)) {
                return forms;
            }
        }
    }

    fn sub(&mut self, from: impl Into<String>, to: impl Into<String>, edge: Edge) {
        let (from, to) = (from.into(), to.into());
        if from.is_empty()
            || from == to
            || self
                .r
                .subs
                .iter()
                .any(|s| s.from == from && s.to == to && s.edge == edge)
        {
            return;
        }
        self.r.subs.push(Sub {
            from,
            to,
            edge,
            in_keys: true,
        });
    }

    /// Only as the whole value of one of `kind`'s keys (a short label, a
    /// hostname that is also a word the dump uses).
    fn whole(&mut self, kind: Kind, from: &str, to: &str) {
        if !from.is_empty()
            && from != to
            && !self
                .r
                .whole_subs
                .iter()
                .any(|(k, f, _)| *k == kind && f == from)
        {
            self.r
                .whole_subs
                .push((kind, from.to_string(), to.to_string()));
        }
    }

    fn word_sub(&self, from: &str) -> bool {
        self.r
            .subs
            .iter()
            .any(|s| s.from == from && s.edge == Edge::Word)
    }

    fn bin(&mut self, from: Vec<u8>, to: Vec<u8>, short: bool) {
        if from != to && !self.r.bin.iter().any(|(f, _, _)| *f == from) {
            self.r.bin.push((from, to, short));
        }
    }

    fn ascii_bin(&mut self, from: &str, to: &str) {
        if from.len() == to.len() && from.len() >= 8 {
            self.bin(from.as_bytes().to_vec(), to.as_bytes().to_vec(), false);
            let u16 = |s: &str| s.bytes().flat_map(|c| [c, 0]).collect::<Vec<u8>>();
            self.bin(u16(from), u16(to), false);
        }
    }

    fn entry(&mut self, kind: Kind, original: impl Into<String>, pseudonym: impl Into<String>) {
        self.r.entries.push(Entry {
            kind,
            original: original.into(),
            pseudonym: pseudonym.into(),
        });
    }

    fn kept(&mut self, kind: Kind, what: &str, why: &str) {
        if !self.r.kept.iter().any(|(k, w, _)| *k == kind && w == what) {
            self.r.kept.push((kind, what.to_string(), why.to_string()));
        }
    }

    fn run(mut self) -> Redactor {
        let idents = std::mem::take(&mut self.c.idents);
        // Hostnames first: a label or VG name that holds one (md's
        // "host:0", Rocky's "rl_host") is redacted through it.
        let mut hosts: Vec<String> = Vec::new();
        for id in &idents {
            if let Ident::Name(Kind::Hostname, h) = id {
                if self.generic_host(h) {
                    self.kept(Kind::Hostname, h, "an installer's or the system's default");
                } else if !hosts.contains(h) {
                    hosts.push(h.clone());
                }
            }
        }
        // Longest first, so "deb13.lan" is named before "deb13".
        hosts.sort_by_key(|h| std::cmp::Reverse(h.len()));
        for h in &hosts {
            self.name(Kind::Hostname, h, "host");
        }
        // Decimal GUIDs and hostids before hex ids: a hostid's hex form is
        // the same identifier.
        for id in &idents {
            if let Ident::Dec(n, w) = id {
                self.dec(*n, *w);
            }
        }
        for id in idents {
            match id {
                Ident::Name(Kind::Hostname, _) | Ident::Dec(..) => {}
                Ident::Uuid(b, kind) => self.uuid(b, kind),
                Ident::Lvm(s) => self.lvm(&s),
                Ident::Hex(d, form, kind) => self.hex(&d, &form, kind),
                Ident::Name(Kind::Label, l) => self.label(&l, &hosts),
                Ident::Name(Kind::User, u) => {
                    if self.c.os_words.contains(&u.to_ascii_lowercase()) {
                        self.kept(Kind::User, &u, "the system's own name");
                    } else {
                        self.name(Kind::User, &u, "user");
                    }
                }
                Ident::Name(Kind::Serial, s) => self.name(Kind::Serial, &s, "serial"),
                Ident::Name(k, s) => self.name(k, &s, "name"),
                Ident::Path(k, p) => self.path(k, &p),
                Ident::Strip(t) => self.strip(&t),
            }
        }
        // Longest first; ties in a stable order.
        self.r.subs.sort_by(|a, b| {
            b.from
                .len()
                .cmp(&a.from.len())
                .then_with(|| a.from.cmp(&b.from))
        });
        self.r.bin.sort_by(|a, b| b.0.len().cmp(&a.0.len()));
        self.r.index();
        self.r
    }

    fn generic_host(&self, h: &str) -> bool {
        let l = h.to_ascii_lowercase();
        GENERIC_HOSTS.contains(&l.as_str())
            || self.c.os_words.contains(&l)
            || l.starts_with("localhost")
    }

    fn label(&mut self, l: &str, hosts: &[String]) {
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

    /// A name: hostname, label, user or serial.  As a word where it's long
    /// enough to be safe and isn't a word the dump uses for itself; else
    /// only as a whole value and in the places such names go (LABEL=,
    /// by-label/, /home/).
    fn name(&mut self, kind: Kind, orig: &str, tag: &'static str) {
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
        let p = self.next(tag, |n| {
            let base = if dash {
                format!("{tag}-{n}")
            } else {
                format!("{tag}{n}")
            };
            vec![if upper {
                base.to_ascii_uppercase()
            } else {
                base
            }]
        });
        let pseudo = p[0].clone();
        self.entry(kind, orig, &pseudo);
        let min = if kind == Kind::Hostname { 3 } else { 4 };
        let wordy = orig.len() >= min
            && !self.c.vocab.contains(orig)
            && !self.c.os_words.contains(&orig.to_ascii_lowercase());
        if wordy {
            self.sub(orig, &pseudo, Edge::Word);
        } else {
            self.whole(kind, orig, &pseudo);
        }
        if kind == Kind::Serial && wordy {
            let trimmed = orig.trim();
            self.sub(trimmed, &pseudo, Edge::Word);
            self.sub(trimmed, &pseudo, Edge::Left);
            if orig.contains(' ') {
                self.sub(
                    orig.trim().replace(' ', "_"),
                    pseudo.replace(' ', "_"),
                    Edge::Word,
                );
            }
        }
        if dash && wordy {
            // device-mapper doubles a name's dashes: vg-name--x becomes vg--name--x.
            self.sub(
                orig.replace('-', "--"),
                pseudo.replace('-', "--"),
                Edge::Word,
            );
        }
        match kind {
            Kind::Label => {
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
                    let (f, t) = if pre.starts_with("by-") {
                        (esc(orig), esc(&pseudo))
                    } else {
                        (orig.to_string(), pseudo.clone())
                    };
                    self.sub(format!("{pre}{f}"), format!("{pre}{t}"), Edge::Word);
                    self.sub(format!("{pre}\"{f}\""), format!("{pre}\"{t}\""), Edge::Any);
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
                self.sub(
                    format!("USERDATA/{orig}_"),
                    format!("USERDATA/{pseudo}_"),
                    Edge::Any,
                );
            }
            _ => {}
        }
    }

    fn path(&mut self, kind: Kind, orig: &str) {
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
        self.sub(orig, &pseudo, Edge::Any);
    }

    /// A string to strip: `stripped1`, `stripped2`... anywhere it appears.
    fn strip(&mut self, orig: &str) {
        if self
            .r
            .entries
            .iter()
            .any(|e| e.kind == Kind::Id && e.original == orig)
        {
            return;
        }
        let p = self.next("stripped", |n| vec![format!("stripped{n}")])[0].clone();
        self.entry(Kind::Id, orig, &p);
        self.r.stripped.push(p.clone());
        // In values and text wherever it is, but never in an object key:
        // bko-holt's keys are its own words, not the user's.
        if !self.r.subs.iter().any(|s| s.from == orig) {
            self.r.subs.push(Sub {
                from: orig.to_string(),
                to: p,
                edge: Edge::Any,
                in_keys: false,
            });
        }
    }

    fn uuid(&mut self, b: [u8; 16], kind: Kind) {
        let canon = crate::bytes::uuid(&b);
        if WELL_KNOWN.contains(&canon.as_str()) || self.c.types.contains(&canon) {
            return;
        }
        if self
            .r
            .entries
            .iter()
            .any(|e| e.original == canon || e.original == crate::bytes::hex(&b))
        {
            return;
        }
        let tag = if kind == Kind::MachineId {
            "mid"
        } else {
            "uuid"
        };
        let first = if kind == Kind::MachineId { 0xbd } else { 0xbc };
        let forms = self.next(tag, |n| {
            let mut p = [0u8; 16];
            p[0] = first;
            p[6] = 0x40;
            p[8] = 0x80;
            p[12..].copy_from_slice(&(n as u32).to_be_bytes());
            vec![crate::bytes::hex(&p), crate::bytes::uuid(&p)]
        });
        let p: Vec<u8> = hex_bytes(&forms[0]);
        let pc = crate::bytes::uuid(&p);
        let (oh, ph) = (crate::bytes::hex(&b), crate::bytes::hex(&p));
        self.entry(
            kind,
            if kind == Kind::MachineId {
                oh.clone()
            } else {
                canon.clone()
            },
            if kind == Kind::MachineId {
                ph.clone()
            } else {
                pc.clone()
            },
        );
        let colon = |h: &str| format!("{}:{}:{}:{}", &h[0..8], &h[8..16], &h[16..24], &h[24..32]);
        for (f, t) in [
            (canon.clone(), pc.clone()),
            (oh.clone(), ph.clone()),
            (colon(&oh), colon(&ph)),
        ] {
            self.sub(&f, &t, Edge::Any);
            self.sub(f.to_ascii_uppercase(), t.to_ascii_uppercase(), Edge::Any);
            self.ascii_bin(&f, &t);
            self.ascii_bin(&f.to_ascii_uppercase(), &t.to_ascii_uppercase());
        }
        // Raw: in on-disk order, and as EFI and GPT store GUIDs.
        self.bin(b.to_vec(), p.clone(), false);
        let mixed = |x: &[u8]| -> Vec<u8> {
            let mut m = x.to_vec();
            m[0..4].reverse();
            m[4..6].reverse();
            m[6..8].reverse();
            m
        };
        self.bin(mixed(&b), mixed(&p), false);
    }

    fn lvm(&mut self, s: &str) {
        if self
            .r
            .entries
            .iter()
            .any(|e| e.original.replace('-', "") == s)
        {
            return;
        }
        let dashed = |x: &str| {
            format!(
                "{}-{}-{}-{}-{}-{}-{}",
                &x[0..6],
                &x[6..10],
                &x[10..14],
                &x[14..18],
                &x[18..22],
                &x[22..26],
                &x[26..32]
            )
        };
        // Both forms checked against the dump: a redacted dump redacted
        // again (check_plan on a corpus dump) has pseudonyms that appear only
        // dashed (a PV's UUID), which a new one mustn't take.
        let forms = self.next("lvm", |n| {
            let p = format!("bkoLVM{n:026}");
            vec![dashed(&p), p]
        });
        let p = forms[1].clone();
        self.entry(Kind::Uuid, dashed(s), dashed(&p));
        self.sub(dashed(s), dashed(&p), Edge::Any);
        self.sub(s, &p, Edge::Any);
        self.ascii_bin(&dashed(s), &dashed(&p));
        self.ascii_bin(s, &p);
    }

    fn hex(&mut self, digits: &str, form: &str, kind: Kind) {
        if self
            .r
            .entries
            .iter()
            .any(|e| e.original.to_ascii_lowercase().replace([':', '-'], "") == digits)
            || self.r.subs.iter().any(|s| s.from == digits)
        {
            return;
        }
        let l = digits.len();
        let pd = self.next("hex", |n| {
            let tail = format!("{n:x}");
            vec![format!(
                "bc{}{tail}",
                "0".repeat(l.saturating_sub(2 + tail.len()))
            )]
        })[0]
            .clone();
        // The separators where the first form had them.
        let shape = |d: &str| -> String {
            let mut out = String::new();
            let mut it = d.chars();
            for c in form.chars() {
                if c.is_ascii_hexdigit() {
                    out.push(it.next().unwrap_or('0'));
                } else {
                    out.push(c);
                }
            }
            out
        };
        let (of, pf) = (shape(digits), shape(&pd));
        let upper_first = form.bytes().any(|c| c.is_ascii_uppercase());
        self.entry(
            kind,
            if upper_first {
                of.to_ascii_uppercase()
            } else {
                of.clone()
            },
            if upper_first {
                pf.to_ascii_uppercase()
            } else {
                pf.clone()
            },
        );
        let mut pairs = vec![(digits.to_string(), pd.clone())];
        if of != digits {
            pairs.push((of.clone(), pf.clone()));
        }
        if kind == Kind::Mac {
            let sep = |d: &str, s: char| {
                d.as_bytes()
                    .chunks(2)
                    .map(|c| String::from_utf8_lossy(c).into_owned())
                    .collect::<Vec<_>>()
                    .join(&s.to_string())
            };
            pairs.push((sep(digits, ':'), sep(&pd, ':')));
            pairs.push((sep(digits, '-'), sep(&pd, '-')));
        }
        for (f, t) in pairs {
            self.sub(&f, &t, Edge::Hex);
            self.sub(f.to_ascii_uppercase(), t.to_ascii_uppercase(), Edge::Hex);
            self.ascii_bin(&f, &t);
            self.ascii_bin(&f.to_ascii_uppercase(), &t.to_ascii_uppercase());
        }
        // A 4-byte ID as printf's octal escapes, little-endian: how load's
        // plan writes a protective MBR's disk signature (`printf '\330...'
        // | dd ... seek=440`, load::commands), which neither the hex subs
        // nor unredact would map (microos, M3, docs/design/aeon.md).
        if digits.len() == 8 && kind == Kind::Id {
            let oct = |d: &str| {
                hex_bytes(d)
                    .iter()
                    .rev()
                    .map(|b| format!("\\{b:03o}"))
                    .collect::<String>()
            };
            self.sub(oct(digits), oct(&pd), Edge::Any);
        }
        // Up to 8 bytes only in EFI load options: in boot code, a run of
        // zeros and one byte matches by chance.
        let (ob, pb) = (hex_bytes(digits), hex_bytes(&pd));
        let short = ob.len() <= 8;
        self.bin(ob.clone(), pb.clone(), short);
        if ob.len() == 4 || ob.len() == 8 {
            let rev = |x: &[u8]| x.iter().rev().copied().collect::<Vec<u8>>();
            self.bin(rev(&ob), rev(&pb), short);
        }
    }

    fn dec(&mut self, n: u64, w: usize) {
        if self.r.nums.iter().any(|(a, _)| *a == n) {
            return;
        }
        let digits = n.to_string();
        let l = digits.len();
        let p = if l >= 2 {
            let base = 10u64.pow((l - 1) as u32);
            // A hex form without letters (10000001 is 00989681) would be
            // both case forms' pseudonym, and unredact couldn't tell which
            // the original was (void-zbm's 0x00bab10c): skip those.
            let letters = |s: &str| s.bytes().any(|c| c.is_ascii_alphabetic());
            let needs = {
                let oh = format!("{n:0w$x}");
                oh.len() >= 8 && letters(&oh)
            };
            let forms = loop {
                let f = self.next("dec", |k| {
                    vec![(base + k).to_string(), format!("{:0w$x}", base + k)]
                });
                if !needs || letters(&f[1]) {
                    break f;
                }
            };
            forms[0].parse::<u64>().unwrap_or(n)
        } else {
            n
        };
        if p == n {
            return;
        }
        self.r.nums.push((n, p));
        self.entry(Kind::Id, &digits, p.to_string());
        if l >= 6 {
            self.sub(&digits, p.to_string(), Edge::Word);
        }
        let (oh, ph) = (format!("{n:0w$x}"), format!("{p:0w$x}"));
        if oh.len() >= 8 {
            self.sub(&oh, &ph, Edge::Hex);
            self.sub(oh.to_ascii_uppercase(), ph.to_ascii_uppercase(), Edge::Hex);
            self.ascii_bin(&oh, &ph);
        }
        self.bin(n.to_le_bytes().to_vec(), p.to_le_bytes().to_vec(), true);
    }
}

/// What a recovery key is replaced by.
pub const RECOVERY_KEY_MARK: &str = "<recovery-key>";

/// S with every recovery-key-shaped string (Ubuntu Core's: eight groups of
/// five digits joined by '-', `crate::snapcore`) replaced by
/// `RECOVERY_KEY_MARK`: it never reaches a plan, a dump or a bug report.
#[must_use = "the scrubbed copy is the one to show; the original still holds the secret"]
pub fn scrub_recovery_keys(s: &str) -> std::borrow::Cow<'_, str> {
    const LEN: usize = 8 * 5 + 7;
    let b = s.as_bytes();
    let is_key = |w: &[u8]| {
        w.len() == LEN
            && w.iter().enumerate().all(|(i, c)| {
                if i % 6 == 5 {
                    *c == b'-'
                } else {
                    c.is_ascii_digit()
                }
            })
    };
    if b.len() < LEN || !b.windows(LEN).any(is_key) {
        return std::borrow::Cow::Borrowed(s);
    }
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < b.len() {
        if i + LEN <= b.len() && is_key(&b[i..i + LEN]) {
            out.push_str(RECOVERY_KEY_MARK);
            i += LEN;
        } else {
            let c = s[i..].chars().next().unwrap_or(' ');
            out.push(c);
            i += c.len_utf8();
        }
    }
    std::borrow::Cow::Owned(out)
}

/// What a `password=` item's value is replaced by.
pub const PASSWORD_MARK: &str = "<password>";

/// S with the value of every `password=VALUE` item replaced by
/// `PASSWORD_MARK`: lilo.conf's (global, or an image's), which the dump keeps
/// in boot.lilo's options for load to write the copy of lilo.conf lilo runs
/// on, and any other text's (`--password=`, `RESTIC_PASSWORD=`, a CIFS
/// mount's options).  It never reaches load's output, its log, a plan
/// document or a bug report (`RustAudit1` HD1-01); the dump keeps it, and
/// load writes it, as they are.  `password` in any case, as a word of its
/// own (or after `_` or `--`), spaces or tabs around the `=`; the value is
/// `"VALUE"`, `\"VALUE\"` (inside a JSON string), the rest of a JSON
/// string that starts with the item, or a word (to a space, a quote or a
/// backslash).  An empty value (lilo's `password=""`) is no password.
#[must_use = "the scrubbed copy is the one to show; the original still holds the secret"]
pub fn scrub_passwords(s: &str) -> std::borrow::Cow<'_, str> {
    scrub_passwords_as(s, false)
}

/// `scrub_passwords`, with WHOLE: S is one item (a JSON string of boot.lilo's
/// options, `password=my pass phrase`), whose value at its start runs to
/// its end.
#[must_use = "the scrubbed copy is the one to show; the original still holds the secret"]
fn scrub_passwords_as(s: &str, whole: bool) -> std::borrow::Cow<'_, str> {
    const KEY: &[u8] = b"password";
    let b = s.as_bytes();
    if b.len() <= KEY.len() || !b.windows(KEY.len()).any(|w| w.eq_ignore_ascii_case(KEY)) {
        return std::borrow::Cow::Borrowed(s);
    }
    // Where a key may start: not inside a word or a path; `\n` and `\t`
    // are a JSON string's escapes.
    let starts = |i: usize| {
        let Some(&p) = i.checked_sub(1).and_then(|j| b.get(j)) else {
            return true;
        };
        let at = |j: usize| i.checked_sub(j).and_then(|k| b.get(k)).copied();
        match p {
            b'_' => true,
            b'-' => at(2) == Some(b'-'),
            b'n' | b't' | b'r' => at(2) == Some(b'\\'),
            c => !(c.is_ascii_alphanumeric() || c == b'.' || c == b'/'),
        }
    };
    let blank = |c: u8| c == b' ' || c == b'\t';
    let mut out = String::new();
    let mut copied = 0;
    let mut i = 0;
    while i + KEY.len() < b.len() {
        if !(b[i..i + KEY.len()].eq_ignore_ascii_case(KEY) && starts(i)) {
            i += 1;
            continue;
        }
        let mut j = i + KEY.len();
        while b.get(j).copied().is_some_and(blank) {
            j += 1;
        }
        if b.get(j) != Some(&b'=') {
            i += 1;
            continue;
        }
        j += 1;
        while b.get(j).copied().is_some_and(blank) {
            j += 1;
        }
        let rest = &b[j..];
        let find = |from: usize, end: &dyn Fn(&[u8]) -> bool| {
            (from..=rest.len())
                .find(|&k| k == rest.len() || end(&rest[k..]))
                .unwrap_or(rest.len())
        };
        let span = if whole && i == 0 {
            Some((0, rest.len()))
        } else if i > 0 && b[i - 1] == b'"' {
            // A JSON string that starts with the item: to its end.
            let mut k = 0;
            while k < rest.len() && rest[k] != b'"' {
                k += if rest[k] == b'\\' { 2 } else { 1 };
            }
            Some((0, k.min(rest.len())))
        } else if rest.starts_with(b"\\\"") {
            let e = find(2, &|r| r.starts_with(b"\\\""));
            Some((2, e))
        } else if rest.first() == Some(&b'"') {
            // Not a JSON string's end ("password=" then `,` `}` `]` `:`).
            if rest.get(1).is_none_or(|c| b",}]:".contains(c)) {
                None
            } else {
                Some((1, find(1, &|r| r[0] == b'"' || r[0] == b'\n')))
            }
        } else {
            Some((
                0,
                find(0, &|r| {
                    r[0].is_ascii_whitespace() || b"\"'\\".contains(&r[0])
                }),
            ))
        };
        match span.map(|(a, e)| (j + a, j + e)) {
            Some((a, e)) if e > a && &s[a..e] != PASSWORD_MARK => {
                out.push_str(&s[copied..a]);
                out.push_str(PASSWORD_MARK);
                copied = e;
                i = e;
            }
            _ => i = j.max(i + 1),
        }
    }
    if copied == 0 {
        return std::borrow::Cow::Borrowed(s);
    }
    out.push_str(&s[copied..]);
    std::borrow::Cow::Owned(out)
}

fn contains_word(hay: &str, w: &str) -> bool {
    let (h, n) = (hay.as_bytes(), w.as_bytes());
    if n.is_empty() || n.len() > h.len() {
        return false;
    }
    (0..=h.len() - n.len()).any(|i| {
        &h[i..i + n.len()] == n
            && (i == 0 || !is_alnum(h[i - 1]))
            && h.get(i + n.len()).is_none_or(|&c| !is_alnum(c))
    })
}

/// Rewrites JSON and text with the pseudonyms a `Collector` chose.
#[derive(Default, Debug)]
pub struct Redactor {
    subs: Vec<Sub>,
    /// (from, to, short): byte patterns for decoded boot code and EFI load
    /// options; short ones (8 bytes or fewer) only in EFI load options.
    bin: Vec<(Vec<u8>, Vec<u8>, bool)>,
    nums: Vec<(u64, u64)>,
    pub entries: Vec<Entry>,
    /// (kind, value, why it was kept)
    pub kept: Vec<(Kind, String, String)>,
    whole_subs: Vec<(Kind, String, String)>,
    by_first: HashMap<u8, Vec<usize>>,
    bin_first: HashMap<u8, Vec<usize>>,
    whole: HashMap<String, Vec<(Kind, String)>>,
    back: Vec<(String, String)>,
    back_first: HashMap<u8, Vec<usize>>,
    /// The pseudonyms of report-bug's stripped strings (`Kind::Id` entries
    /// the summary counts on their own line).
    stripped: Vec<String>,
}

impl Redactor {
    fn index(&mut self) {
        self.by_first.clear();
        self.whole.clear();
        for (i, s) in self.subs.iter().enumerate() {
            self.by_first
                .entry(s.from.as_bytes()[0])
                .or_default()
                .push(i);
        }
        self.bin_first.clear();
        for (i, (f, _, _)) in self.bin.iter().enumerate() {
            self.bin_first.entry(f[0]).or_default().push(i);
        }
        for (k, f, t) in &self.whole_subs {
            self.whole
                .entry(f.clone())
                .or_default()
                .push((*k, t.clone()));
        }
        let mut back: BTreeMap<String, String> = BTreeMap::new();
        for s in &self.subs {
            back.entry(s.to.clone()).or_insert_with(|| s.from.clone());
        }
        for (_, f, t) in &self.whole_subs {
            back.entry(t.clone()).or_insert_with(|| f.clone());
        }
        self.back = back.into_iter().collect();
        self.back
            .sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
        self.back_first.clear();
        for (i, (to, _)) in self.back.iter().enumerate() {
            self.back_first.entry(to.as_bytes()[0]).or_default().push(i);
        }
    }

    /// Whether there was anything to redact.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// `s` with every identifier replaced.
    #[must_use = "the redacted copy is the one to show; the original still holds the identifiers"]
    pub fn text(&self, s: &str) -> String {
        self.text_with(s, true, false)
    }

    /// An object key (the topology's are text; EFI variables' hold GUIDs).
    /// Names that are words the dump uses as keys ("data") have no word
    /// substitution, so "`data_offset`" stays.
    /// A string to strip is left out of keys (`Sub::in_keys`).
    fn key(&self, s: &str) -> String {
        self.text_with(s, true, true)
    }

    fn text_with(&self, s: &str, words: bool, key: bool) -> String {
        let s = &scrub_recovery_keys(s);
        // Nor a password, --no-redact or not (RustAudit1 HD1-01).
        let s = &scrub_passwords(s);
        let b = s.as_bytes();
        let mut out: Vec<u8> = Vec::with_capacity(b.len());
        let mut i = 0;
        'outer: while i < b.len() {
            if let Some(cands) = self.by_first.get(&b[i]) {
                for &k in cands {
                    let sub = &self.subs[k];
                    let f = sub.from.as_bytes();
                    if b[i..].starts_with(f)
                        && (words || sub.edge != Edge::Word)
                        && (sub.in_keys || !key)
                        && sub.edge.fits(b, i, f.len())
                    {
                        out.extend_from_slice(sub.to.as_bytes());
                        i += f.len();
                        continue 'outer;
                    }
                }
            }
            out.push(b[i]);
            i += 1;
        }
        String::from_utf8(out)
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
    }

    /// Pseudonyms back to the originals: for checking, never for the bundle.
    pub fn unredact(&self, s: &str) -> String {
        let b = s.as_bytes();
        let mut out: Vec<u8> = Vec::with_capacity(b.len());
        let mut i = 0;
        'outer: while i < b.len() {
            if let Some(cands) = self.back_first.get(&b[i]) {
                for &k in cands {
                    let (to, from) = &self.back[k];
                    if b[i..].starts_with(to.as_bytes()) {
                        out.extend_from_slice(from.as_bytes());
                        i += to.len();
                        continue 'outer;
                    }
                }
            }
            out.push(b[i]);
            i += 1;
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    /// A redacted copy of a dump (or any JSON).  A dump's `os` section
    /// (os-release) stays as it is: it identifies no one, and `load` checks
    /// it.
    #[must_use = "the redacted copy is the one to show; the original still holds the identifiers"]
    pub fn value(&self, v: &Value) -> Value {
        match v {
            Value::Obj(kv) => Value::Obj(
                kv.iter()
                    .map(|(k, x)| {
                        (
                            self.key(k),
                            if k == "os" { x.clone() } else { self.val(x, k) },
                        )
                    })
                    .collect(),
            ),
            _ => self.val(v, ""),
        }
    }

    /// `value` undone: for checking that nothing but identifiers changed.
    pub fn unredact_value(&self, v: &Value) -> Value {
        match v {
            Value::Obj(kv) => Value::Obj(
                kv.iter()
                    .map(|(k, x)| {
                        (
                            self.unredact(k),
                            if k == "os" {
                                x.clone()
                            } else {
                                self.unval(x, k)
                            },
                        )
                    })
                    .collect(),
            ),
            _ => self.unval(v, ""),
        }
    }

    fn unval(&self, v: &Value, key: &str) -> Value {
        match v {
            Value::Str(s) if is_hex_blob_key(key) && s.len() % 2 == 0 && s.bytes().all(is_hex) => {
                let upper = s.bytes().any(|c| c.is_ascii_uppercase());
                let out =
                    crate::bytes::hex(&self.unbytes(&hex_bytes(&s.to_ascii_lowercase()), true));
                Value::Str(if upper { out.to_ascii_uppercase() } else { out })
            }
            Value::Str(s) if is_b64_key(key) => match crate::bytes::unbase64(s) {
                Some(b) if crate::bytes::base64(&b) == *s => {
                    Value::Str(crate::bytes::base64(&self.unbytes(&b, false)))
                }
                _ => Value::Str(s.clone()),
            },
            Value::Str(s) => Value::Str(self.unredact(s)),
            Value::UInt(n) => Value::UInt(
                self.nums
                    .iter()
                    .find(|(_, p)| p == n)
                    .map_or(*n, |(o, _)| *o),
            ),
            Value::Int(n) if *n > 0 => Value::Int(
                self.nums
                    .iter()
                    .find(|(_, p)| *p == *n as u64)
                    .map_or(*n, |(o, _)| *o as i64),
            ),
            Value::Arr(a) => Value::Arr(a.iter().map(|x| self.unval(x, key)).collect()),
            Value::Obj(kv) => Value::Obj(
                kv.iter()
                    .map(|(k, x)| (self.unredact(k), self.unval(x, k)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }

    fn unbytes(&self, b: &[u8], short: bool) -> Vec<u8> {
        let mut out = b.to_vec();
        let mut i = 0;
        'outer: while i < out.len() {
            for (f, t, s) in &self.bin {
                if (!*s || short) && out[i..].starts_with(t) {
                    out[i..i + t.len()].copy_from_slice(f);
                    i += t.len();
                    continue 'outer;
                }
            }
            i += 1;
        }
        if !short {
            self.fat_serials(&mut out, false);
        }
        out
    }

    fn val(&self, v: &Value, key: &str) -> Value {
        match v {
            Value::Str(s) if is_hex_blob_key(key) && s.len() % 2 == 0 && s.bytes().all(is_hex) => {
                let upper = s.bytes().any(|c| c.is_ascii_uppercase());
                let out = crate::bytes::hex(&self.bytes(&hex_bytes(&s.to_ascii_lowercase()), true));
                Value::Str(if upper { out.to_ascii_uppercase() } else { out })
            }
            Value::Str(s) if is_b64_key(key) => match crate::bytes::unbase64(s) {
                Some(b) if crate::bytes::base64(&b) == *s => {
                    Value::Str(crate::bytes::base64(&self.bytes(&b, false)))
                }
                _ => Value::Str(s.clone()),
            },
            // A string that is a password= item (boot.lilo's options): its
            // value is the rest of it, spaces and all.
            Value::Str(s) => match self
                .whole
                .get(s)
                .and_then(|ts| ts.iter().find(|(k, _)| kind_key(*k, key)))
            {
                Some((_, t)) => Value::Str(t.clone()),
                None => Value::Str(self.text(&scrub_passwords_as(s, true))),
            },
            Value::UInt(n) => Value::UInt(self.num(*n)),
            Value::Int(n) if *n > 0 => Value::Int(self.num(*n as u64) as i64),
            Value::Arr(a) => Value::Arr(a.iter().map(|x| self.val(x, key)).collect()),
            Value::Obj(kv) => Value::Obj(
                kv.iter()
                    .map(|(k, x)| (self.key(k), self.val(x, k)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }

    fn num(&self, n: u64) -> u64 {
        self.nums
            .iter()
            .find(|(a, _)| *a == n)
            .map(|(_, p)| *p)
            .filter(|p| *p <= i64::MAX as u64 || n > i64::MAX as u64)
            .unwrap_or(n)
    }

    /// Identifiers in binary: EFI load options (`short`: their 4-byte MBR
    /// signatures and 6-byte MACs too) and boot code.  Same lengths, so
    /// every offset stays.
    fn bytes(&self, b: &[u8], short: bool) -> Vec<u8> {
        let mut out = b.to_vec();
        let mut i = 0;
        'outer: while i < out.len() {
            for &k in self.bin_first.get(&out[i]).map_or(&[][..], Vec::as_slice) {
                let (f, t, s) = &self.bin[k];
                if (!*s || short) && out[i..].starts_with(f) {
                    out[i..i + f.len()].copy_from_slice(t);
                    i += f.len();
                    continue 'outer;
                }
            }
            i += 1;
        }
        if !short {
            self.fat_serials(&mut out, true);
        }
        out
    }

    /// A FAT boot sector's 4-byte volume serial (an EFI system partition's
    /// "UUID", 122A-10FD), in its place only: at 39 (FAT12, FAT16) or 67
    /// (FAT32) of a sector that is one, which an image of an ESP's sectors
    /// holds twice (the boot sector and its backup).  Elsewhere a 4-byte
    /// run matches by chance, as `bytes` says.  `redacting`: original to
    /// pseudonym, else back (`unbytes`, for the proof in `check_plan`).
    fn fat_serials(&self, out: &mut [u8], redacting: bool) {
        for i in (0..out.len().saturating_sub(511)).step_by(512) {
            let s = &out[i..i + 512];
            if s[510..] != [0x55, 0xAA] || !matches!(s[0], 0xEB | 0xE9) {
                continue;
            }
            let at = if &s[82..87] == b"FAT32" {
                67
            } else if &s[54..57] == b"FAT" {
                39
            } else {
                continue;
            };
            let id = out[i + at..i + at + 4].to_vec();
            let found = self
                .bin
                .iter()
                .find(|(f, t, short)| *short && if redacting { *f == id } else { *t == id });
            if let Some((f, t, _)) = found {
                out[i + at..i + at + 4].copy_from_slice(if redacting { t } else { f });
            }
        }
    }

    /// Originals still in `text` (a check on the redaction itself).
    pub fn leaks(&self, text: &str) -> Vec<String> {
        let mut out = Vec::new();
        for s in &self.subs {
            if s.from.len() < 6 {
                continue;
            }
            let b = text.as_bytes();
            let found = text
                .match_indices(s.from.as_str())
                .any(|(i, _)| s.edge.fits(b, i, s.from.len()));
            if found && !out.contains(&s.from) {
                out.push(s.from.clone());
            }
        }
        out
    }

    /// What was redacted, for the terminal: originals only for the kinds
    /// a person would recognise (never UUIDs: there are too many).
    pub fn summary(&self, originals: bool) -> String {
        let mut by: BTreeMap<Kind, Vec<&Entry>> = BTreeMap::new();
        for e in &self.entries {
            by.entry(e.kind).or_default().push(e);
        }
        let mut s = String::new();
        if by.is_empty() {
            s += "Redacted: nothing (no identifiers found)\n";
        } else {
            s += "Redacted (each replaced by the same pseudonym everywhere in the file):\n";
            for (k, es) in &by {
                // Stripped strings are other identifiers, but none of those
                // the plural names: a line of their own, never shown.
                let (es, stripped): (Vec<&Entry>, Vec<&Entry>) = es
                    .iter()
                    .copied()
                    .partition(|e| *k != Kind::Id || !self.stripped.contains(&e.pseudonym));
                if !stripped.is_empty() {
                    s += &format!(
                        "  {} strings given to strip (--strip-file)\n",
                        stripped.len()
                    );
                }
                if es.is_empty() {
                    continue;
                }
                s += &format!("  {} {}", es.len(), k.plural());
                if originals && k.shown() {
                    let list: Vec<String> = es
                        .iter()
                        .take(8)
                        .map(|e| format!("{} -> {}", e.original, e.pseudonym))
                        .collect();
                    s += &format!(
                        ": {}{}",
                        list.join(", "),
                        if es.len() > 8 { ", ..." } else { "" }
                    );
                }
                s.push('\n');
            }
        }
        s += "Kept as they are: sizes, offsets, sector sizes, feature flags, partition and\n";
        s += "  filesystem types, device names (sda1, nvme0n1p2), the device topology, disk\n";
        s += "  models, pool, VG and LV names, mount points, package versions";
        let mut kept: BTreeMap<Kind, Vec<String>> = BTreeMap::new();
        for (k, w, why) in &self.kept {
            kept.entry(*k).or_default().push(format!("{w:?} ({why})"));
        }
        for (k, ws) in &kept {
            s += &format!(";\n  {}: {}", k.plural(), ws.join(", "));
        }
        s += ";\n  boot code (GRUB's core.img and the like) apart from identifiers found in it\n";
        s += "  as plain bytes: compressed parts of it may still hold a filesystem UUID\n";
        s
    }
}

/// Whether a whole-value pseudonym of `kind` applies under `key`.
fn kind_key(kind: Kind, key: &str) -> bool {
    match kind {
        Kind::Hostname => HOST_KEYS.contains(&key),
        Kind::Serial => SERIAL_KEYS.contains(&key),
        Kind::Label => LABEL_KEYS.contains(&key),
        _ => false,
    }
}

/// Redacts one dump on its own.
#[must_use = "the redacted copy is the one to show; the original still holds the identifiers"]
pub fn redact(v: &Value) -> (Value, Redactor) {
    let mut c = Collector::new();
    c.learn(v);
    let r = c.seal();
    (r.value(v), r)
}

#[cfg(test)]
mod tests;
