//! Redaction for bug reports (`bko-holt report-bug`).  GitHub issues are
//! public, and a dump names the machine and its people: its hostname,
//! machine-id, every UUID and GUID, disk serials and WWIDs, labels, user names
//! (in /home paths), key-file paths, MAC addresses, e-mail and IP addresses,
//! and the servers and login names of a mount or a URL.
//!
//! Each of those gets a pseudonym, the same one everywhere it appears, in
//! every form it takes (upper and lower case, with and without dashes, md's
//! colon form, the device-mapper escaping, GPT's mixed-endian bytes in an EFI
//! load option), so a reference from fstab to a partition, or from a dm name to
//! its LUKS header, still resolves.
//!
//! What identifies no one stays: sizes, offsets, feature flags, partition and
//! filesystem types, kernel device names, the topology, and names such as an
//! installer's default hostname or the labels EFI and swap0.
//!
//! Never in a report, `--no-redact` or not:
//! - a recovery key;
//! - the value of a `password=`, `password2=`, `pass=`, `pass2=`, `passwd=`,
//!   `passphrase=` or `secret=` item, LILO's or a mount's, in its `KEY=VALUE`,
//!   `--KEY VALUE` and `"KEY": "VALUE"` forms;
//! - the password in a URL, in `netroot=iscsi:USER:PASS@` and in
//!   `curlftpfs#USER:PASS@`;
//! - the password after a mount's user name: CIFS's `username=USER%PASS`,
//!   curlftpfs's `user=USER:PASS`;
//! - a network mount's whole options field (`scrub::is_network_mount`).
//!
//! load hides the same in everything it prints and logs (`scrub_passwords`,
//! `scrub_value`).
//!
//! A `Collector` learns the identifiers from one or more dumps (and any extra
//! values, such as a repository URL), then `seal` gives the `Redactor` that
//! rewrites JSON and text with them.  `unredact` maps the pseudonyms back,
//! which is how the tests prove that `load`'s plan of a redacted dump is the
//! plan of the original.

use crate::json::Value;

pub(crate) mod address;
mod collect;
mod redactor;
mod scrub;
mod seal;
mod seal_ids;
mod seal_names;
mod shapes;
mod spans;
mod tables;

pub use collect::Collector;
pub use redactor::Redactor;
pub use scrub::{
    MOUNT_OPTIONS_MARK, PASSWORD_MARK, RECOVERY_KEY_MARK, scrub_passwords, scrub_recovery_keys,
    scrub_value,
};
pub use shapes::leftovers;
pub use tables::{STRIP_MIN, is_b64_key, is_blob_key};

use spans::{is_alnum, is_hex};
use tables::{HOST_KEYS, LABEL_KEYS, SERIAL_KEYS};

/// The kinds of identifier.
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
    /// An e-mail address, an IP address.
    Address,
    /// ZFS GUIDs, hostids, MBR disk signatures, FAT and NTFS serials, DUIDs.
    Id,
    /// A repository, a password file: given on load's command line.
    Secret,
}

impl Kind {
    /// Every kind, in the summary's order (report-bug's `--no-redact` line
    /// names them all from here, so it can't drift).
    pub const ALL: [Self; 11] = [
        Self::Hostname,
        Self::MachineId,
        Self::Uuid,
        Self::Serial,
        Self::Label,
        Self::User,
        Self::KeyFile,
        Self::Mac,
        Self::Address,
        Self::Id,
        Self::Secret,
    ];

    /// What the summary calls them.
    pub fn plural(self) -> &'static str {
        // autoreviewed: original kept
        match self {
            Self::Hostname => "hostnames",
            Self::MachineId => "machine-ids",
            Self::Uuid => "UUIDs and GUIDs",
            Self::Serial => "serial numbers and WWIDs",
            Self::Label => "labels",
            Self::User => "user names",
            Self::KeyFile => "key-file paths",
            Self::Mac => "MAC addresses",
            Self::Address => "e-mail and IP addresses",
            Self::Id => {
                "other identifiers (ZFS GUIDs, hostids, disk signatures, FAT/NTFS serials, DUIDs)"
            }
            Self::Secret => "repositories and password-file paths",
        }
    }

    /// Whether the summary may print the originals (on the terminal only).
    pub fn shown(self) -> bool {
        // autorewritten
        match self {
            Self::Hostname
            | Self::Serial
            | Self::Label
            | Self::User
            | Self::KeyFile
            | Self::Address
            | Self::Secret => true,
            Self::MachineId | Self::Uuid | Self::Mac | Self::Id => false,
        }
    }
}

/// One identifier: what it was, and what the bundle calls it.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub kind: Kind,
    pub original: String,
    pub pseudonym: String,
}

/// Where a substitution may match.  A letter or digit is an ASCII one.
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
    /// Not preceded by a letter or digit (a serial in FreeBSD's
    /// DISK-SERIALp2).
    Left,
    /// One side of a login (`Sealer::keyed`).  By what the match is:
    /// - `@SERVER`: with a login name before it (not the subvolume `@home`),
    ///   and not the start of a longer name;
    /// - `SERVER:/`: at a path's start (not `/data:/data`);
    /// - else a login name: with an '@' after it, which is no part of the
    ///   match, so that `@SERVER` can match next.
    Login,
    /// One of several servers: with a ',' after it, which is no part of the
    /// match, so that the next one's form (`, not HOST`) can match.
    List,
    /// A server's or a login name, matched together with the text before it
    /// that says it is one: not the start of a longer name (`//nas` in
    /// `//nas.example.org`), nor the login name before an '@'.
    Name,
}

impl Edge {
    /// Whether the LEN bytes at I in B (a text or a blob), a match, may be
    /// replaced there.
    fn fits(self, b: &[u8], i: usize, len: usize) -> bool {
        // autorewritten
        let (before, rest) = b.split_at(i);
        let (found, after) = rest.split_at(len);
        // Closures: an edge pays only for the facts that it asks for.
        let prev = || before.last().copied().filter(|_| !ends_in_escape(before));
        let next = after.first().copied();

        let starts = || !prev().is_some_and(is_alnum);
        let ends = || !next.is_some_and(is_alnum);
        // A name goes on past a '.', '-' or '_' where a letter or digit
        // follows: not past a sentence's full stop.
        let goes_on = || matches!(after, [b'.' | b'-' | b'_', c, ..] if is_alnum(*c));
        let name_ends = || ends() && !goes_on();

        match self {
            Self::Any => true,
            Self::Word => starts() && ends(),
            Self::Hex => !prev().is_some_and(is_hex) && !next.is_some_and(is_hex),
            Self::Right => ends(),
            Self::Left => starts(),
            Self::Login => match found {
                [b'@', ..] => prev().is_some_and(ends_login) && name_ends(),
                [.., b'/'] => starts() && !matches!(prev(), Some(b'/' | b'@')),
                _ => starts() && next == Some(b'@'),
            },
            Self::List => starts() && next == Some(b','),
            Self::Name => name_ends() && next != Some(b'@'),
        }
    }
}

/// Whether BEFORE ends in a JSON string's escape (`\n`, `\u003c`), whose last
/// letter is no part of the word after it.
fn ends_in_escape(before: &[u8]) -> bool {
    match before {
        [.., b'\\', b'n' | b'r' | b't'] => true,
        [.., b'\\', b'u', _, _, _, _] => before[before.len() - 4..].iter().all(|&c| is_hex(c)),
        _ => false,
    }
}

/// Whether C may be the last byte of what is before a login's '@': of a login
/// name (a letter that isn't ASCII too), or of a hidden password's mark
/// (`PASSWORD_MARK`), which ends in '>'.
fn ends_login(c: u8) -> bool {
    is_alnum(c) || !c.is_ascii() || b"_-.+%>".contains(&c)
}

/// One substitution: FROM becomes TO where EDGE lets it.
#[derive(Clone, Debug)]
struct Sub {
    from: String,
    to: String,
    edge: Edge,
    /// Whether it applies in JSON object keys too.  Not for a string to
    /// strip: it may be a word that bko-holt's documents use as a key
    /// ("disks", "boot"), without which the report's JSON is no layout.
    in_keys: bool,
    /// Whether `unredact` turns `to` back into `from`.  Not for another
    /// form of a name (shell-quoted, JSON-escaped) that report-bug's free
    /// text may hold: the pseudonym goes back to the name itself.
    maps_back: bool,
}

/// An identifier as a `Collector` learned it.
#[derive(Clone, Debug, PartialEq)]
enum Ident {
    /// 16 bytes in the order the canonical text form prints them.
    Uuid([u8; 16], Kind),
    /// LVM's 32 letters and digits, without the dashes (printed
    /// 6-4-4-4-4-4-6).
    Lvm(String),
    /// Hex digits: in lower case without separators, and in the form first
    /// seen (a later one with a '-' takes the place of one without).
    Hex(String, String, Kind),
    /// A decimal number and the width of its hex form (16 for ZFS GUIDs as
    /// GRUB prints them, 8 for a hostid).
    Dec(u64, usize),
    Name(Kind, String),
    Path(Kind, String),
    /// A value replaced only where something around it says what it is
    /// (`Collector::learn_keyed`): the value, and each form it takes as
    /// [before, the value as written there, after].
    Keyed(Kind, String, Vec<[String; 3]>),
    /// A string given to be stripped (report-bug's `--strip-file`): replaced
    /// wherever it appears, as an other identifier (`Kind::Id`).
    Strip(String),
}

/// Whether a value under KEY is, as a whole, an identifier of KIND, to be
/// replaced by its pseudonym.
fn kind_key(kind: Kind, key: &str) -> bool {
    match kind {
        Kind::Hostname => HOST_KEYS.contains(&key),
        Kind::Serial => SERIAL_KEYS.contains(&key),
        Kind::Label => LABEL_KEYS.contains(&key),
        // mdadm.conf's: whom it writes to, and as whom.
        Kind::User => ["mailaddr", "mailfrom"].contains(&key),
        _ => false,
    }
}

/// Redacts one dump on its own.
#[must_use = "the redacted copy is the one to show; the original still holds the identifiers"]
pub fn redact(v: &Value) -> (Value, Redactor) {
    let mut collector = Collector::new();
    collector.learn(v);
    let redactor = collector.seal();
    (redactor.value(v), redactor)
}

#[cfg(test)]
mod tests;
