//! What a block device holds, read from its superblocks: each prober looks
//! for one format or a few related ones, and names what it finds as blkid
//! does, where blkid has a name for it.

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

pub mod bcachefs;
pub mod bfs;
pub mod btrfs;
pub mod ext;
pub mod f2fs;
pub mod fat;
pub mod geli;
pub mod hammer2;
pub mod luks;
pub mod lvm;
pub mod md;
pub mod misc;
pub mod nilfs2;
pub mod redoxfs;
pub mod ufs;
pub mod xfs;
pub mod zfs;

use crate::bytes::ByteSource;
use crate::json::{Obj, Value};

#[derive(Debug, Clone)]
pub struct Content {
    /// blkid's TYPE: ext4, xfs, vfat, swap, `crypto_LUKS`, `LVM2_member`, ...
    pub kind: String,
    /// blkid's USAGE: filesystem, raid, crypto, other.
    pub usage: &'static str,
    pub uuid: Option<String>,
    pub label: Option<String>,
    pub version: Option<String>,
    pub details: Obj,
    /// Data for the report's own sections rather than this device's entry:
    /// an LVM PV's volume group, a ZFS vdev's pool configuration.
    pub extra: Option<Value>,
}

impl Content {
    /// For the device's entry in the report: all but `extra`.
    pub fn to_json(&self) -> Value {
        // autoreviewed: original kept
        let mut o = Obj::new()
            .set("type", self.kind.as_str())
            .set("usage", self.usage)
            .set("uuid", self.uuid.clone())
            .set("label", self.label.clone())
            .set("version", self.version.clone());
        for (k, v) in &self.details.0 {
            o.put(k, v.clone());
        }
        o.build()
    }
}

type Prober = fn(&dyn ByteSource) -> Option<Content>;

/// Every prober, in the order that `probe_all` gives what they find: the first
/// is the main one (`content_json`).  So what is around something else goes
/// before it, in blkid's spirit: RAID (an md 1.0 member shows the filesystem
/// inside it at its own start), then encryption and volume managers, then
/// filesystems and swap.
const PROBERS: &[Prober] = &[
    md::probe,
    luks::probe,
    geli::probe,
    misc::verity_hash,
    lvm::probe,
    zfs::probe,
    xfs::probe,
    ext::probe,
    btrfs::probe,
    bcachefs::bcache,
    bcachefs::probe,
    f2fs::probe,
    nilfs2::probe,
    misc::jfs,
    ufs::probe,
    hammer2::probe,
    bfs::probe,
    redoxfs::probe,
    misc::erofs,
    fat::probe,
    misc::iso9660,
    misc::swap,
    xfs::external_log,
];

/// Whether TY, blkid's name (udev's `ID_FS_TYPE`), is of something that a
/// prober here looks for.  (blkid has no name for GELI and `RedoxFS`.  Its
/// swsuspend, a hibernated system's swap, is `swap` here.)
fn knows(ty: &str) -> bool {
    // autoreviewed: original kept
    const TYPES: [&str; 27] = [
        "linux_raid_member",
        "crypto_LUKS",
        "DM_verity_hash",
        "LVM2_member",
        "zfs_member",
        "xfs",
        "ext2",
        "ext3",
        "ext4",
        "jbd",
        "btrfs",
        "bcache",
        "bcachefs",
        "f2fs",
        "nilfs2",
        "jfs",
        "ufs",
        "hammer2",
        "befs",
        "erofs",
        "vfat",
        "ntfs",
        "exfat",
        "iso9660",
        "swap",
        "swsuspend",
        "xfs_external_log",
    ];
    TYPES.contains(&ty)
}

/// TY, udev's `ID_FS_TYPE` of a device (blkid's name), if it names something
/// that no prober here looks for: then only udev can say what is there.  (Not a
/// multipath disk's: what is on that is on the map.)
pub(crate) fn only_udevs(ty: Option<&str>) -> Option<&str> {
    ty.filter(|t| !t.is_empty() && !knows(t) && *t != "mpath_member")
}

/// Every signature on the device, most significant first.
pub fn probe_all(src: &dyn ByteSource) -> Vec<Content> {
    if src.size() == 0 {
        return Vec::new();
    }
    PROBERS.iter().filter_map(|p| p(src)).collect()
}

/// The device's content for the report: its main signature, and the names
/// of any others found (stale signatures, or an md 1.0 member's filesystem).
pub fn content_json(found: &[Content]) -> Value {
    // autorewritten
    let Some((main, others)) = found.split_first() else {
        return Value::Null;
    };
    let mut json = main.to_json();
    if !others.is_empty()
        && let Value::Obj(fields) = &mut json
    {
        let kinds: Vec<&str> = others.iter().map(|c| c.kind.as_str()).collect();
        fields.push(("other_signatures".into(), kinds.into()));
    }
    json
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::MemSource;

    #[test]
    fn nothing_on_blank_or_empty() {
        assert!(probe_all(&MemSource(vec![0u8; 1 << 20])).is_empty());
        assert!(probe_all(&MemSource(vec![])).is_empty());
        assert_eq!(content_json(&[]), Value::Null);
    }

    #[test]
    fn each_sample_is_found_alone() {
        let cases: Vec<(&str, Vec<u8>)> = vec![
            ("ext4", ext::sample::image(0x4, 0x40, 0, "r")),
            ("xfs", xfs::sample::image("x")),
            ("btrfs", btrfs::sample::image("b", 0)),
            ("f2fs", f2fs::sample::image("f", 0)),
            ("bcachefs", bcachefs::sample::image("c", 0)),
            ("bcache", bcachefs::sample::bcache(1)),
            ("ufs", ufs::sample::image("u")),
            ("hammer2", hammer2::sample::image()),
            ("befs", bfs::sample::image("Haiku")),
            ("redoxfs", redoxfs::sample::image()),
            ("nilfs2", nilfs2::sample::image("n", 0)),
            ("vfat", fat::sample::fat32(1 << 20, 1, "EFI")),
            ("swap", misc::sample::swap(64, "")),
            ("erofs", misc::sample::erofs(16, 12, "e")),
            ("DM_verity_hash", misc::sample::verity_hash()),
            ("crypto_LUKS", luks::sample::luks2("u", "")),
            ("geli", geli::sample::guest(1 << 20)),
            ("LVM2_member", lvm::sample::pv(512, 1 << 20)),
            (
                "linux_raid_member",
                md::sample::v1(1 << 20, 4096, "h:0", 1, 0, 0),
            ),
        ];
        for (want, img) in cases {
            // (Those two blkid has no name for.)
            assert_eq!(knows(want), !matches!(want, "redoxfs" | "geli"), "{want}");
            let found = probe_all(&MemSource(img));
            let kinds: Vec<&str> = found.iter().map(|c| c.kind.as_str()).collect();
            assert_eq!(kinds, vec![want]);
            let j = content_json(&found);
            assert_eq!(j.get("type").and_then(Value::as_str), Some(want));
            assert!(j.get("other_signatures").is_none());
        }
    }

    #[test]
    fn md10_member_shows_its_filesystem_too() {
        // An ESP mirrored with md metadata 1.0: FAT at the start, md at the end.
        let mut img = fat::sample::fat32(65536 * 2, 7, "EFI");
        let size = img.len();
        let off = ((size / 512 - 16) & !7) * 512;
        let sb = md::sample::v1(size, off, "h:esp", 1, 0, 0);
        img[off..off + 4096].copy_from_slice(&sb[off..off + 4096]);
        let found = probe_all(&MemSource(img));
        assert_eq!(
            found.iter().map(|c| c.kind.as_str()).collect::<Vec<_>>(),
            vec!["linux_raid_member", "vfat"]
        );
        let j = content_json(&found);
        assert_eq!(j.get("version").and_then(Value::as_str), Some("1.0"));
        assert_eq!(j.get("other_signatures"), Some(&Value::from(vec!["vfat"])));
    }

    #[test]
    fn content_json_fields() {
        let found = probe_all(&MemSource(ext::sample::image(0x4, 0x40, 0, "root")));
        let j = content_json(&found);
        assert_eq!(j.get("usage").and_then(Value::as_str), Some("filesystem"));
        assert_eq!(j.get("label").and_then(Value::as_str), Some("root"));
        assert!(j.get("features").is_some());
        let keys: Vec<&str> = j
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, _)| k.as_str())
            .take(5)
            .collect();
        assert_eq!(keys, vec!["type", "usage", "uuid", "label", "version"]);
    }
}
