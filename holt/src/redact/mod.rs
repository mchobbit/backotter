//! Redaction for bug reports (`bko-holt report-bug`).  GitHub issues are
//! public, and a dump names the machine: its hostname, machine-id, every
//! UUID and GUID, disk serials and WWIDs, labels, user names (in /home
//! paths), key-file paths, MAC addresses, e-mail and IP addresses, and the
//! servers and login names of a mount or a URL.  Each of those gets a
//! pseudonym, the same one everywhere it appears, in every form it takes
//! (upper and lower case, with and without dashes, md's colon form, the
//! device-mapper escaping, GPT's mixed-endian bytes in an EFI load option),
//! so a reference from fstab to a partition, or from a dm name to its LUKS
//! header, still resolves.  Sizes, offsets, feature flags, partition and
//! filesystem types, kernel device names and the topology stay as they are,
//! and so do names that identify no one (an installer's default hostname,
//! labels such as EFI or swap0).  A recovery key, a secret's value (a
//! `password=`, `password2=`, `pass=`, `pass2=`, `passwd=`, `passphrase=`
//! or `secret=` item, LILO's or a mount's, in its `KEY=VALUE`, `--KEY
//! VALUE` and `"KEY": "VALUE"` forms; a URL's password, and a repository's
//! or its start wherever it stands (`Passwords`); a CIFS user name's
//! `%PASS`), and a network mount's whole options field
//! (`scrub::is_network_mount`) are never in a report, `--no-redact` or not.
//! load hides the same in everything it prints and logs
//! (`scrub_passwords`, `scrub_value`).
//!
//! A `Collector` learns the identifiers from one or more dumps (and any
//! extra values, such as a repository URL), then `seal` gives the
//! `Redactor` that rewrites JSON and text with them.  `unredact` maps the
//! pseudonyms back, which is how the tests prove that `load`'s plan of a
//! redacted dump is the plan of the original.

use crate::json::Value;

pub(crate) mod address;
mod collect;
mod passwords;
mod redactor;
mod scrub;
mod seal;
mod seal_ids;
mod seal_names;
mod shapes;
mod spans;
mod tables;

pub use collect::Collector;
pub use passwords::Passwords;
pub use redactor::Redactor;
pub use scrub::{
    MOUNT_OPTIONS_MARK, PASSWORD_MARK, RECOVERY_KEY_MARK, scrub_passwords, scrub_recovery_keys,
    scrub_value,
};
pub(crate) use scrub::{scrub_mount_lines, with_items};
pub use shapes::leftovers;
pub use tables::{STRIP_MIN, is_b64_key, is_blob_key};

use spans::{is_alnum, is_hex};
use tables::{HOST_KEYS, LABEL_KEYS, SERIAL_KEYS};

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
            Self::Address => "e-mail and IP addresses",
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
            Self::Hostname
                | Self::Label
                | Self::User
                | Self::KeyFile
                | Self::Serial
                | Self::Address
                | Self::Secret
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
    /// A word, but not in a flag's name (`--repo`), nor in that of a
    /// program of bko-holt's (`restic-bko`).
    Own,
    /// A word that is a repository's login name where it stands: before
    /// `@`, between an address's `//` and `:`, after opendal's
    /// `OPENDAL_USER` (a command line's or an `env` pair's), or `ASKED`.
    User,
    /// A word that is its server there: after `//` or `@`, or where ssh's
    /// errors name it ("connect to host HOST port 22", "No ED25519 host
    /// key is known for [HOST]:2222", "Permanently added 'HOST' ...") or an
    /// archiver's ("lookup HOST: no such host").
    Server,
    /// One side of a login that any text names (`Sealer::keyed`): a login
    /// name with an '@' after it, which stays for the server's; "@SERVER"
    /// with a login name before it (not the subvolume @home); "SERVER:/" at
    /// a path's start (not `/data:/data`).
    Login,
    /// One of several servers: a ',' after it, which stays for the next
    /// one's form (`, not HOST`).
    List,
    /// A server's or a login name after the text that says it is one: not
    /// the start of a longer one (`//nas` in `//nas.example.org`), nor the
    /// login name before an '@'.
    Name,
}

/// Where an archiver and ssh say which server they ask for: the login name
/// where a password is taken for a port (`https://zelda:12/34@hyrule`).
const ASKED: [&str; 4] = ["lookup ", "to host ", "hostname ", "address "];

impl Edge {
    fn fits(self, b: &[u8], i: usize, len: usize) -> bool {
        let edge = |c: u8| match self {
            Self::Any => false,
            Self::Hex => is_hex(c),
            _ => is_alnum(c),
        };
        let next = b.get(i + len).copied();
        let after = |said: &[&str]| {
            let b = b[..i].strip_suffix(b"[").unwrap_or(&b[..i]);
            said.iter().any(|s| b.ends_with(s.as_bytes()))
        };
        // The last letter of a JSON string's escape (\n, \u003c) is no part
        // of the word after it.
        let escape = i >= 2 && b[i - 2] == b'\\' && matches!(b[i - 1], b'n' | b'r' | b't')
            || i >= 6 && b[i - 6..].starts_with(b"\\u") && b[i - 4..i].iter().all(|&c| is_hex(c));
        let prev = i.checked_sub(1).map(|j| b[j]).filter(|_| !escape);
        let open = |c: Option<u8>| !c.is_some_and(edge);
        let word = open(prev) && open(next);
        let whole = || {
            let more = matches!(next, Some(b'.' | b'-' | b'_'));
            open(next) && !(more && b.get(i + len + 1).is_some_and(|&c| is_alnum(c)))
        };
        match self {
            Self::Login if b[i] == b'@' => {
                prev.is_some_and(|c| is_alnum(c) || c >= 0x80 || b"_-.+%>".contains(&c)) && whole()
            }
            Self::Login if b[i + len - 1] == b'/' => {
                open(prev) && !matches!(prev, Some(b'/' | b'@'))
            }
            Self::Login => open(prev) && next == Some(b'@'),
            Self::List => open(prev) && next == Some(b','),
            Self::Name => next != Some(b'@') && whole(),
            Self::Right => open(next),
            Self::Left => open(prev),
            Self::Any | Self::Word | Self::Hex => word,
            Self::Own => {
                let name = |c: &u8| is_alnum(*c) || b"-_".contains(c);
                let from = b[..i].iter().rposition(|c| !name(c)).map_or(0, |k| k + 1);
                word && !b[from..].starts_with(b"--")
                    && !b[..i].ends_with(b"bko-")
                    && !b[i + len..].starts_with(b"-bko")
            }
            Self::User | Self::Server if !word || after(&ASKED) => word,
            Self::User => {
                next == Some(b'@')
                    || next == Some(b':') && after(&["//"])
                    || after(&[
                        "OPENDAL_USER=",
                        "\"OPENDAL_USER\",\"",
                        "\"OPENDAL_USER\", \"",
                    ])
            }
            Self::Server => {
                after(&[
                    "//",
                    "@",
                    "known for ",
                    "key for ",
                    "Connection to ",
                    "Timeout, server ",
                    "-R \"",
                    "valid for ",
                    "valid for name \"",
                    "valid for name \\\"",
                    ", not ",
                    "to match ",
                ]) || after(&["'"])
                    && [&b"'"[..], b",", b"]", b" ("]
                        .iter()
                        .any(|s| b[i + len..].starts_with(s))
            }
        }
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
    /// Whether `unredact` takes its pseudonym back to it.  Not for another
    /// form of a name (shell-quoted, JSON-escaped) that report-bug's free
    /// text may hold: the pseudonym goes back to the name itself.
    maps_back: bool,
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
    /// A value replaced only where something around it says what it is
    /// (`Collector::learn_keyed`): the value, and each form it takes as
    /// [before, the value as written there, after].
    Keyed(Kind, String, Vec<[String; 3]>),
    /// A repository's login name (`Kind::User`) or server
    /// (`Kind::Hostname`), which is a `Name` too: replaced where it stands
    /// as one (`Edge::User`, `Edge::Server`) even if it is too short, or
    /// too common a word, for that.  One that is a word of bko-holt's own
    /// is no `Name`; if true, it is replaced wherever `Edge::Own` fits.
    Login(Kind, String, bool),
    /// A string given to be stripped (report-bug's `--strip-file`): replaced
    /// wherever it appears, as an other identifier.
    Strip(String),
}

/// Whether a whole-value pseudonym of `kind` applies under `key`.
fn kind_key(kind: Kind, key: &str) -> bool {
    match kind {
        Kind::Hostname => HOST_KEYS.contains(&key),
        Kind::Serial => SERIAL_KEYS.contains(&key),
        Kind::Label => LABEL_KEYS.contains(&key),
        // mdadm.conf's: whom it writes to.
        Kind::User => ["mailaddr", "mailfrom"].contains(&key),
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
