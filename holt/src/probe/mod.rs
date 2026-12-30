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

    fn kinds(image: Vec<u8>) -> Vec<String> {
        let found = probe_all(&MemSource(image));
        found.into_iter().map(|c| c.kind).collect()
    }

    fn iso9660() -> Vec<u8> {
        let mut image = vec![0; 0x10000];
        image[0x8000..0x8006].copy_from_slice(b"\x01CD001");
        image
    }

    /// For each of PROBERS, in their order, something that it finds.
    fn samples() -> [(&'static str, Vec<u8>); PROBERS.len()] {
        // autorewritten
        let pool = Obj::new().set("name", "tank").set("pool_guid", 1u64);
        [
            ("linux_raid_member", md::sample::disk("1.0", 2048, 1, 1024)),
            ("crypto_LUKS", luks::sample::luks2("u", "")),
            ("geli", geli::sample::guest(1 << 20)),
            ("DM_verity_hash", misc::sample::verity_hash()),
            ("LVM2_member", lvm::sample::pv(512, 1 << 20)),
            ("zfs_member", zfs::pack::vdev(1 << 20, &pool.build())),
            ("xfs", xfs::sample::image("x")),
            ("ext4", ext::sample::image(0x4, 0x40, 0, "r")),
            ("btrfs", btrfs::sample::image("b", 0)),
            ("bcache", bcachefs::sample::bcache(1)),
            ("bcachefs", bcachefs::sample::image("c", 0)),
            ("f2fs", f2fs::sample::image("f", 0)),
            ("nilfs2", nilfs2::sample::image("n", 0)),
            ("jfs", misc::sample::jfs(2, "j")),
            ("ufs", ufs::sample::image("u")),
            ("hammer2", hammer2::sample::image()),
            ("befs", bfs::sample::image("Haiku")),
            ("redoxfs", redoxfs::sample::image()),
            ("erofs", misc::sample::erofs(16, 12, "e")),
            ("vfat", fat::sample::fat32(1 << 20, 1, "EFI")),
            ("iso9660", iso9660()),
            ("swap", misc::sample::swap(64, "")),
            ("xfs_external_log", xfs::sample::log_record(1)),
        ]
    }

    #[test]
    fn nothing_on_a_blank_or_empty_device() {
        for size in [0, 1 << 20] {
            assert_eq!(kinds(vec![0; size]), [""; 0]);
        }
        assert_eq!(content_json(&[]), Value::Null);
    }

    #[test]
    fn each_sample_is_found_alone() {
        for (kind, image) in samples() {
            assert_eq!(kinds(image), [kind]);
        }
    }

    /// Two on one device: the earlier prober's is first.  Each with the next two:
    /// the next one alone may be at the same place, so that only one is left.
    #[test]
    fn two_are_found_in_the_order_of_probers() {
        // autorewritten
        let samples = samples();
        let mut both = 0;
        for (i, (first, over)) in samples.iter().enumerate() {
            for (second, under) in samples[i + 1..].iter().take(2) {
                let mut image = under.clone();
                image.resize(under.len().max(over.len()), 0);
                let at_end = matches!(*first, "linux_raid_member" | "geli");
                let at = if at_end { image.len() - over.len() } else { 0 };
                for (byte, new) in image[at..].iter_mut().zip(over) {
                    if *new != 0 {
                        *byte = *new;
                    }
                }
                let found = kinds(image);
                assert_ne!(found, [*second, *first]);
                both += usize::from(found == [*first, *second]);
            }
        }
        assert!(both > 30, "{both}");
    }

    #[test]
    fn an_esp_mirrored_by_md_1_0_is_a_member_first() {
        // autorewritten
        // The FAT is at the start, and the member's superblock near the end.
        let mut image = fat::sample::fat32(65536 * 2, 7, "EFI");
        let size = image.len();
        let at = ((size / 512 - 16) & !7) * 512;
        let member = md::sample::v1(size, at, "h:esp", 1, 0, 0);
        image[at..at + 4096].copy_from_slice(&member[at..at + 4096]);
        let json = content_json(&probe_all(&MemSource(image)));
        assert_eq!(json.get_str("type"), Some("linux_raid_member"));
        assert_eq!(json.get_str("version"), Some("1.0"));
        assert_eq!(json.get("other_signatures"), Some(&vec!["vfat"].into()));
    }

    #[test]
    fn the_report_has_the_main_content_and_the_others_names() {
        // autorewritten
        let content = |kind: &str| Content {
            kind: kind.into(),
            usage: "raid",
            uuid: Some("u".into()),
            label: None,
            version: Some("1".into()),
            details: Obj::new().set("level", 5u64).set("label", "own"),
            extra: Some("not here".into()),
        };
        let main = r#"{"type":"a","usage":"raid","uuid":"u","label":"own","version":"1","level":5"#;
        for (found, others) in [
            (&["a"][..], "}"),
            (&["a", "b", "c"], r#","other_signatures":["b","c"]}"#),
        ] {
            let found: Vec<Content> = found.iter().map(|k| content(k)).collect();
            let json = content_json(&found).compact();
            assert_eq!(json.trim_end(), format!("{main}{others}"));
        }
    }

    #[test]
    fn only_udev_knows_what_no_prober_looks_for() {
        // autorewritten
        // blkid has no name for these two.
        let unnamed = ["geli", "redoxfs"];
        let named = samples().map(|(kind, _)| kind);
        let named = named.iter().filter(|kind| !unnamed.contains(kind));
        // What the same probers find besides.
        let besides = ["ext2", "ext3", "jbd", "ntfs", "exfat", "swsuspend"];
        for known in named.chain(&besides).chain(&["", "mpath_member"]) {
            assert_eq!(only_udevs(Some(known)), None, "{known}");
        }
        for unknown in ["BitLocker", "reiserfs", "EXT4"].iter().chain(&unnamed) {
            assert_eq!(only_udevs(Some(unknown)), Some(*unknown));
        }
        assert_eq!(only_udevs(None), None);
    }
}
