//! The install ID: what names this machine's folder and repository, kept in
//! `/var/lib/backotter/install-id` (docs/design/bko-backup.md, Setup step
//! 11, open questions 11 and 18; stick-config.md).  Never `/etc/machine-id`,
//! which a cloned machine shares, or the DMI UUID, which changes when the
//! hardware is replaced.

use std::fmt::Write;
use std::path::Path;

/// An install ID as bko-stick-backup takes one: 1 to 64 of `[A-Za-z0-9._-]`,
/// not starting with a dot.  bko-backup makes a new UUID (lowercase); setup
/// may adopt the `root-<UUID>` a stick backup already named the machine by
/// (open question 18), where the UUID is the root file system's (a ZFS
/// root's dataset GUID, decimal).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallId(String);

impl InstallId {
    /// TEXT, whitespace around it dropped (the file's newline).
    ///
    /// # Errors
    ///
    /// It isn't an install ID.
    pub fn parse(text: &str) -> Result<Self, String> {
        let id = text.trim();
        let allowed = |b: u8| b.is_ascii_alphanumeric() || b"._-".contains(&b);
        // It names a folder: no slash, and no leading dot, so never `..`.
        if matches!(id.len(), 1..=64) && !id.starts_with('.') && id.bytes().all(allowed) {
            Ok(Self(id.to_string()))
        } else {
            Err(format!("{id:?} isn't an install ID"))
        }
    }

    /// A new install ID: a random (version 4) UUID.
    ///
    /// # Errors
    ///
    /// The system's random source can't be read, or isn't one.
    pub fn new_random() -> Result<Self, String> {
        let bytes = random_16(Path::new(RANDOM_DEVICE))?;
        Ok(Self(uuid_v4(bytes)))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The UUID system.json's `machine.install_id` names the machine by,
    /// when this ID holds one: the ID itself when it is a UUID, the UUID
    /// after `root-`; lowercase, as bko-store's `system_id`.  None for any
    /// other ID (a ZFS root's GUID, a hand-made name): system.json then
    /// derives one from the name, as bko-store does (BB3).
    pub fn uuid(&self) -> Option<String> {
        let uuid = self.0.strip_prefix("root-").unwrap_or(&self.0);
        is_uuid(uuid).then(|| uuid.to_ascii_lowercase())
    }
}

impl std::fmt::Display for InstallId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Whether S is a UUID in its usual text form (any case).
pub fn is_uuid(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => *c == b'-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// A version 4 (random) UUID from 16 random bytes, lowercase.
pub fn uuid_v4(mut b: [u8; 16]) -> String {
    // autoreviewed: original kept
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let mut h = String::with_capacity(32);
    for x in b {
        let _ = write!(h, "{x:02x}");
    }
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

/// The random source, as bko-holt's recovery keys read it (recovery.rs):
/// /dev/random on Linux (it waits only until the kernel's generator is
/// seeded), /dev/urandom elsewhere.
const RANDOM_DEVICE: &str = if cfg!(target_os = "linux") {
    "/dev/random"
} else {
    "/dev/urandom"
};

/// 16 bytes from the random device at PATH: a plain file there is refused,
/// and so are 16 equal bytes (/dev/zero in its place, not chance).
fn random_16(path: &Path) -> Result<[u8; 16], String> {
    // autorewritten
    use std::io::Read;
    let p = path.display();
    let mut device = std::fs::File::open(path)
        .map_err(|e| format!("can't open {p}, the system's random source: {e}"))?;
    // Asked of the open file: what is checked is what is read.
    let meta = device.metadata().map_err(|e| format!("{p}: {e}"))?;
    if meta.is_file() {
        return Err(format!(
            "{p} is a plain file, not the system's random source"
        ));
    }
    let mut bytes = [0; 16];
    device
        .read_exact(&mut bytes)
        .map_err(|e| format!("can't read {p}, the system's random source: {e}"))?;
    if bytes.iter().all(|&b| b == bytes[0]) {
        return Err(format!(
            "{p} gave 16 equal bytes: it isn't a working random source"
        ));
    }
    Ok(bytes)
}

/// One snapshot's DMI system UUID (system.json's `machine.dmi`), for the
/// check of open question 11.  `time` is in seconds since the epoch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotMachine {
    pub time: u64,
    pub dmi_uuid: Option<String>,
}

/// What the repository's snapshots say about the hardware backing up into
/// it under this install ID (open question 11).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Hardware {
    /// The newest snapshot is this machine's, or nothing can tell.
    Same,
    /// New hardware under the same ID (a replaced machine, `BackOtter`'s main
    /// case): said once, and the run goes on.  The next run's newest
    /// snapshot is this machine's, so it is said once by itself.
    Replaced,
    /// Two machines take turns: the newest snapshot isn't this machine's,
    /// but an earlier one of the last 30 days is.  Refused, exit 3.
    Alternating,
}

/// How far back from now an earlier snapshot of this machine makes
/// `Alternating`.
pub const ALTERNATING_WINDOW_SECS: u64 = 30 * 86400;

/// Open question 11's check: THIS is this machine's DMI UUID, SNAPS the
/// repository's snapshots (any order), NOW the time.  A UUID missing on
/// either side tells nothing.
pub fn hardware(this: Option<&str>, snaps: &[SnapshotMachine], now: u64) -> Hardware {
    // autorewritten
    let Some(this) = this.filter(|uuid| !uuid.is_empty()) else {
        return Hardware::Same;
    };
    // Of two in the same second, the later in the list.
    let Some(newest) = snaps.iter().max_by_key(|s| s.time) else {
        return Hardware::Same;
    };
    let ours = |s: &SnapshotMachine| {
        s.dmi_uuid
            .as_deref()
            .is_some_and(|uuid| uuid.eq_ignore_ascii_case(this))
    };
    if newest.dmi_uuid.as_deref().is_none_or(str::is_empty) || ours(newest) {
        return Hardware::Same;
    }
    let window = now.saturating_sub(ALTERNATING_WINDOW_SECS)..newest.time;
    if snaps.iter().any(|s| window.contains(&s.time) && ours(s)) {
        Hardware::Alternating
    } else {
        Hardware::Replaced
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UUID: &str = "0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0";

    fn id(text: &str) -> InstallId {
        InstallId::parse(text).unwrap()
    }

    #[test]
    fn ids() {
        // autorewritten
        let longest = "x".repeat(64);
        for good in [UUID, "AB", "-a", "_", "a.", "a..b", &longest] {
            assert_eq!(id(good).as_str(), good);
        }
        // The file's newline, and any other white space, at both ends.
        assert_eq!(id(&format!("{UUID}\n")), id(UUID));
        assert_eq!(id("\u{3000} ab\u{a0}\n"), id("ab"));

        let too_long = "x".repeat(65);
        for bad in ["", ".hidden", "..", "a/b", "a b", "a\nb", "é", &too_long] {
            let e = InstallId::parse(bad).unwrap_err();
            assert_eq!(e, format!("{bad:?} isn't an install ID"));
        }
        // The error shows the text without the white space around it.
        let e = InstallId::parse(" a/b\n").unwrap_err();
        assert_eq!(e, r#""a/b" isn't an install ID"#);
    }

    #[test]
    fn an_id_is_shown_as_it_is() {
        let ab = id("ab");
        assert_eq!(format!("{ab}|{ab:>6}|{ab:.1}"), "ab|ab|ab");
        assert_eq!(format!("{ab:?}"), r#"InstallId("ab")"#);
    }

    #[test]
    fn the_uuid_in_an_id() {
        // autorewritten
        let upper = UUID.to_uppercase();
        for with in [
            UUID,
            &upper,
            &format!("root-{UUID}"),
            &format!("root-{upper}"),
        ] {
            assert_eq!(id(with).uuid().as_deref(), Some(UUID), "{with}");
        }
        for without in [
            "root-",
            // A ZFS root's GUID.
            "root-12345678901234567890",
            // `root-` is lowercase only, and taken off once.
            &format!("ROOT-{UUID}"),
            &format!("root-root-{UUID}"),
        ] {
            assert_eq!(id(without).uuid(), None, "{without}");
        }
    }

    #[test]
    fn uuid_form() {
        // autorewritten
        assert!(is_uuid(UUID) && is_uuid(&UUID.to_uppercase()));
        // One character less or more; 36 bytes, but not of ASCII.
        for bad in [
            "",
            &UUID[1..],
            &UUID[..35],
            &format!("{UUID}0"),
            &"é".repeat(18),
        ] {
            assert!(!is_uuid(bad), "{bad}");
        }
        // One wrong character, at every place.
        for (i, c) in UUID.char_indices() {
            for wrong in ["g", if c == '-' { "0" } else { "-" }] {
                let mut bad = UUID.to_string();
                bad.replace_range(i..=i, wrong);
                assert!(!is_uuid(&bad), "{bad}");
            }
        }
    }

    #[test]
    fn v4() {
        let u = uuid_v4([0xff; 16]);
        assert_eq!(u, "ffffffff-ffff-4fff-bfff-ffffffffffff");
        let u = uuid_v4([0; 16]);
        assert_eq!(u, "00000000-0000-4000-8000-000000000000");
        let u = uuid_v4(std::array::from_fn(|i| u8::try_from(i * 0x11).unwrap()));
        assert_eq!(u, "00112233-4455-4677-8899-aabbccddeeff");
    }

    #[test]
    fn new_ids() {
        let a = InstallId::new_random().unwrap();
        let b = InstallId::new_random().unwrap();
        assert_ne!(a, b);
        assert_eq!(a.uuid().as_deref(), Some(a.as_str()), "a lowercase UUID");
        assert_eq!(&a.as_str()[14..15], "4", "the version of {a}");
    }

    #[test]
    fn random_source_refusals() {
        // autorewritten
        let refusal = |path: &Path| random_16(path).unwrap_err();
        let t = bko_holt::testutil::TempDir::new("bkob-rand");

        // A plain file, by itself or behind a link, whatever is in it.
        let (full, empty) = (t.path().join("urandom"), t.path().join("empty"));
        let link = t.path().join("link");
        std::fs::write(&full, "0123456789abcdefghij").unwrap();
        std::fs::write(&empty, "").unwrap();
        std::os::unix::fs::symlink(&full, &link).unwrap();
        for path in [&full, &empty, &link] {
            let p = path.display();
            let e = format!("{p} is a plain file, not the system's random source");
            assert_eq!(refusal(path), e);
        }

        let none = t.path().join("none");
        let e = format!(
            "can't open {}, the system's random source: ",
            none.display()
        );
        assert!(refusal(&none).starts_with(&e), "{}", refusal(&none));
        // No plain file, but nothing to read bytes from.
        let e = refusal(Path::new("/"));
        assert!(
            e.starts_with("can't read /, the system's random source: "),
            "{e}"
        );
        // Too few bytes: none is made up.
        assert_eq!(
            refusal(Path::new("/dev/null")),
            "can't read /dev/null, the system's random source: failed to fill whole buffer"
        );
        assert_eq!(
            refusal(Path::new("/dev/zero")),
            "/dev/zero gave 16 equal bytes: it isn't a working random source"
        );
    }

    const DAY: u64 = 86400;
    const NOW: u64 = 100 * DAY;
    /// The DMI UUIDs of this machine and of another.
    const THIS: Option<&str> = Some("aaaa");
    const OTHER: Option<&str> = Some("BBBB");

    fn snap(time: u64, dmi_uuid: Option<&str>) -> SnapshotMachine {
        SnapshotMachine {
            time,
            dmi_uuid: dmi_uuid.map(str::to_string),
        }
    }

    #[test]
    fn hardware_unknown() {
        assert_eq!(hardware(THIS, &[], NOW), Hardware::Same);
        for unknown in [None, Some("")] {
            let s = [snap(NOW, OTHER)];
            assert_eq!(hardware(unknown, &s, NOW), Hardware::Same);
            // The newest counts, though an older one is another machine's.
            let s = [snap(NOW - DAY, OTHER), snap(NOW, unknown)];
            assert_eq!(hardware(THIS, &s, NOW), Hardware::Same);
        }
    }

    #[test]
    fn hardware_newest() {
        // autorewritten
        // This machine's, in any case and at any place in the list.
        let mut s = [snap(NOW - DAY, OTHER), snap(NOW, Some("AAAA"))];
        assert_eq!(hardware(THIS, &s, NOW), Hardware::Same);
        s.reverse();
        assert_eq!(hardware(THIS, &s, NOW), Hardware::Same);
        // Two in the same second: the last in the list is the newest, and
        // the other isn't an earlier one.
        let mut s = [snap(NOW, THIS), snap(NOW, OTHER)];
        assert_eq!(hardware(THIS, &s, NOW), Hardware::Replaced);
        s.reverse();
        assert_eq!(hardware(THIS, &s, NOW), Hardware::Same);
    }

    #[test]
    fn hardware_replaced_or_alternating() {
        // autorewritten
        // Every snapshot is the old hardware's.
        let s = [snap(NOW - 2 * DAY, OTHER), snap(NOW - DAY, OTHER)];
        assert_eq!(hardware(THIS, &s, NOW), Hardware::Replaced);
        // This machine's between two of the other's.
        let s = [
            snap(NOW - DAY, OTHER),
            snap(NOW - 3 * DAY, THIS),
            snap(NOW - 2 * DAY, OTHER),
        ];
        assert_eq!(hardware(THIS, &s, NOW), Hardware::Alternating);

        // This machine's last snapshot 30 days before NOW, not before the
        // newest; a second older, the machine is replaced back.
        assert_eq!(ALTERNATING_WINDOW_SECS, 30 * DAY);
        let mut s = [snap(NOW - 30 * DAY, THIS), snap(NOW - DAY, OTHER)];
        assert_eq!(hardware(THIS, &s, NOW), Hardware::Alternating);
        s[0].time -= 1;
        assert_eq!(hardware(THIS, &s, NOW), Hardware::Replaced);
        // A clock that stands near the epoch: the window starts there.
        let s = [snap(0, THIS), snap(1, OTHER)];
        assert_eq!(hardware(THIS, &s, 2), Hardware::Alternating);
    }
}
