//! Whether a partition bko-holt recognises nothing on holds anything
//! (docs/design/bko-backup.md, Run step 4): one whose first 4 MiB are all
//! zeros was never formatted, or was wiped since, and is only said.  Every
//! format keeps its header, superblock or label there, but for those that
//! keep it at the partition's end (some md arrays, GELI, two of a ZFS
//! pool's four labels), which bko-holt looks for itself.  And whether it is
//! a `BitLocker` volume, and which: no dump says so, and a restore asks
//! about another one.

use super::coverage;
use bko_holt::bytes::FileSource;
use bko_holt::json::{Obj, Value};
use bko_holt::probe::bitlocker;
use std::io::Read;
use std::path::Path;

/// How much of a partition's start is read: what `bko-holt load` zeroes of
/// one it leaves empty.
pub const HEAD: u64 = 4 << 20;

/// Whether the first `HEAD` bytes of DEV are zeros (all of a smaller one).
/// One that can't be read isn't said to be.
pub fn zeros(dev: &Path) -> bool {
    let mut b = Vec::new();
    std::fs::File::open(dev).is_ok_and(|f| f.take(HEAD).read_to_end(&mut b).is_ok())
        && !b.is_empty()
        && b.iter().all(|x| *x == 0)
}

/// What is on a device that bko-holt recognises nothing on.
#[derive(Debug, Clone, PartialEq)]
pub enum Look {
    /// Nothing (`zeros`).
    Blank,
    /// The volume that `bko_holt::probe::bitlocker` describes.
    BitLocker(Value),
    Unknown,
}

/// What a look at DEV finds.
pub fn look(dev: &Path) -> Look {
    if zeros(dev) {
        return Look::Blank;
    }
    let volume = FileSource::open(dev).ok().and_then(|f| bitlocker(&f));
    volume.map_or(Look::Unknown, Look::BitLocker)
}

/// The keys that `marked` adds, which no backup keeps.
pub(super) const MARKS: [&str; 2] = ["blank", "bitlocker"];

/// LAYOUT with what LOOK, told a device's path, finds on those nothing is
/// recognised on, by their kernel names: a list `blank`, which `coverage`
/// reads, and in `bitlocker` each such volume, for the mark that `stored`
/// gives one left out.
pub fn marked(mut layout: Value, look: &mut dyn FnMut(&str) -> Look) -> Value {
    let (mut blank, mut volumes) = (Vec::new(), Obj::new());
    for d in coverage::devices(&layout) {
        if d.unknown.is_none() || d.mounted || !d.holders.is_empty() {
            continue;
        }
        match d.path.as_deref().map(&mut *look) {
            Some(Look::Blank) => blank.push(Value::Str(d.name)),
            Some(Look::BitLocker(volume)) => volumes.put(&d.name, volume),
            Some(Look::Unknown) | None => {}
        }
    }
    let [zeros, bitlocker] = MARKS;
    layout.put(zeros, Value::Arr(blank));
    layout.put(bitlocker, volumes.build());
    layout
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heads() {
        let t = bko_holt::testutil::TempDir::new("bkob-blank");
        let p = t.path().join("dev");
        let head = usize::try_from(HEAD).unwrap();
        let with = |len: usize, at: Option<usize>| {
            let mut b = vec![0u8; len];
            if let Some(at) = at {
                b[at] = 1;
            }
            std::fs::write(&p, b).unwrap();
            zeros(&p)
        };
        assert!(with(head + 4096, None) && with(512, None));
        // Data past the head: a wiped one's old files.
        assert!(with(head + 4096, Some(head)));
        assert!(!with(head + 4096, Some(head - 1)) && !with(512, Some(0)));
        assert!(!with(0, None) && !zeros(&t.path().join("none")));
    }

    /// What is mounted, or has something open on it, isn't read.
    #[test]
    fn looks_at_nothing_in_use() {
        let part = |n: u32, more: &str| {
            format!(
                r#"{{"name": "sda{n}", "path": "/dev/sda{n}", "number": {n}, "size_bytes": 4096, "content": null{more}}}"#
            )
        };
        let l = format!(
            r#"{{"storage": {{"disks": [{{"name": "sda", "kind": "disk", "partitions": [{}, {}, {}]}}]}}}}"#,
            part(1, ""),
            part(2, r#", "mounted_at": ["/mnt"]"#),
            part(3, r#", "holders": ["dm-0"]"#)
        );
        let mut looked = Vec::new();
        let mut look = |dev: &str| {
            looked.push(dev.to_string());
            Look::Blank
        };
        let l = marked(bko_holt::json::parse(&l).unwrap(), &mut look);
        assert_eq!(looked, ["/dev/sda1"]);
        assert_eq!(l.arr_at(&["blank"]), [Value::from("sda1")]);
    }

    /// A `BitLocker` volume by its GUID, or by none where the block that has
    /// it can't be read.
    #[test]
    fn looks() {
        let t = bko_holt::testutil::TempDir::new("bkob-look");
        let p = t.path().join("dev");
        let of_image = |img: &[u8]| {
            std::fs::write(&p, img).unwrap();
            look(&p)
        };
        let mut img = vec![0u8; 8192];
        assert_eq!(of_image(&img), Look::Blank);
        img[3..11].copy_from_slice(b"-FVE-FS-");
        img[176..184].copy_from_slice(&4096u64.to_le_bytes());
        let of = |uuid: &str| {
            let volume = format!(r#"{{"type": "BitLocker", "uuid": {uuid}}}"#);
            Look::BitLocker(bko_holt::json::parse(&volume).unwrap())
        };
        assert_eq!(of_image(&img), of("null"));
        img[4096..4104].copy_from_slice(b"-FVE-FS-");
        for (at, b) in (4096 + 80..).zip(1..=16) {
            img[at] = b;
        }
        let guid = r#""04030201-0605-0807-090a-0b0c0d0e0f10""#;
        assert_eq!(of_image(&img), of(guid));
        img[3] = b'x';
        assert_eq!(of_image(&img), Look::Unknown);
    }
}
