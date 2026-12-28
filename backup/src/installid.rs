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

    #[test]
    fn ids() {
        let u = "0f1e2d3c-4b5a-4968-8776-a5b4c3d2e1f0";
        assert_eq!(InstallId::parse(&format!("{u}\n")).unwrap().as_str(), u);
        let up = InstallId::parse("ROOT-0F1E2D3C-4B5A-4968-8776-A5B4C3D2E1F0");
        assert!(up.is_ok(), "any case is an ID");
        assert_eq!(up.unwrap().uuid(), None, "root- is lowercase only");
        let r = InstallId::parse(&format!("root-{}", u.to_uppercase())).unwrap();
        assert_eq!(r.uuid().as_deref(), Some(u));
        // A ZFS root's GUID: an ID, but no UUID.
        let z = InstallId::parse("root-12345678901234567890").unwrap();
        assert_eq!(z.uuid(), None);
        for bad in ["", ".hidden", "a/b", "a b", &"x".repeat(65), "é"] {
            assert!(InstallId::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn v4() {
        let u = uuid_v4([0xff; 16]);
        assert_eq!(u, "ffffffff-ffff-4fff-bfff-ffffffffffff");
        let u = uuid_v4([0; 16]);
        assert_eq!(u, "00000000-0000-4000-8000-000000000000");
        assert!(is_uuid(&u));
        let a = InstallId::new_random().unwrap();
        let b = InstallId::new_random().unwrap();
        assert!(a != b && a.uuid().as_deref() == Some(a.as_str()), "{a} {b}");
    }

    #[test]
    fn random_source_refusals() {
        let t = bko_holt::testutil::TempDir::new("bkob-rand");
        let f = t.path().join("urandom");
        std::fs::write(&f, "0123456789abcdefghij").unwrap();
        assert!(random_16(&f).unwrap_err().contains("plain file"));
        assert!(random_16(&t.path().join("none")).is_err());
        #[cfg(unix)]
        assert!(
            random_16(Path::new("/dev/zero"))
                .unwrap_err()
                .contains("equal")
        );
    }

    fn snap(time: u64, dmi: &str) -> SnapshotMachine {
        SnapshotMachine {
            time,
            dmi_uuid: (!dmi.is_empty()).then(|| dmi.to_string()),
        }
    }

    #[test]
    fn hardware_rule() {
        let day = 86400;
        let now = 100 * day;
        let (a, b) = ("aaaa", "BBBB");
        // Nothing to compare.
        assert_eq!(hardware(Some(a), &[], now), Hardware::Same);
        assert_eq!(hardware(None, &[snap(now, b)], now), Hardware::Same);
        assert_eq!(hardware(Some(a), &[snap(now, "")], now), Hardware::Same);
        // This machine's newest, any case.
        assert_eq!(
            hardware(Some("bbbb"), &[snap(now - day, a), snap(now, b)], now),
            Hardware::Same
        );
        // A replaced machine: every earlier snapshot is the old hardware's.
        assert_eq!(
            hardware(Some(a), &[snap(now - 2 * day, b), snap(now - day, b)], now),
            Hardware::Replaced
        );
        // Alternating: this machine's snapshot within 30 days, then another's.
        let s = [
            snap(now - day, b),
            snap(now - 3 * day, a),
            snap(now - 2 * day, b),
        ];
        assert_eq!(hardware(Some(a), &s, now), Hardware::Alternating);
        // This machine's last snapshot over 30 days ago: replaced back.
        let s = [snap(now - 40 * day, a), snap(now - day, b)];
        assert_eq!(hardware(Some(a), &s, now), Hardware::Replaced);
    }
}
