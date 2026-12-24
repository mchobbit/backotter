//! Linux md RAID member superblocks: 1.x (at the start, 4 KiB in, or the
//! end) and 0.90 (at the end).

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use super::Content;
use crate::bytes::{ByteSource, hex, le16, le32, le64, sub, uuid};
use crate::json::Obj;

const MAGIC: u32 = 0xa92b_4efc;
/// What the kernel and mdadm read of a member's superblock, whole or not at
/// all: a 1.x one's roles end here at the latest, a 0.90 one is this long.
const SB_SIZE: usize = 4096;

pub fn level_name(level: i32) -> String {
    match level {
        -4 => "multipath".into(),
        -1 => "linear".into(),
        -5 => "faulty".into(),
        n => format!("raid{n}"),
    }
}

fn mdadm_uuid(b: &[u8]) -> String {
    let h = hex(b);
    format!("{}:{}:{}:{}", &h[0..8], &h[8..16], &h[16..24], &h[24..32])
}

/// Where each superblock format puts itself on a device of `size` bytes:
/// (version, offset).
fn locations(size: u64) -> Vec<(&'static str, u64)> {
    let sectors = size / 512;
    let mut v = vec![("1.1", 0), ("1.2", 4096)];
    if sectors >= 16 {
        v.push(("1.0", ((sectors - 16) & !7) * 512));
    }
    if sectors >= 128 {
        v.push(("0.90", ((sectors & !127) - 128) * 512));
    }
    v
}

pub fn probe(src: &dyn ByteSource) -> Option<Content> {
    let size = src.size();
    for (version, off) in locations(size) {
        // One the device's end cuts short is no member's: its missing fields
        // (the UUIDs, this member's role) would read as empty or as zeros.
        if size.saturating_sub(off) < SB_SIZE as u64 {
            continue;
        }
        let Some(b) = src.read_exact_at(off, SB_SIZE) else {
            continue;
        };
        if le32(&b, 0) != MAGIC {
            continue;
        }
        if version == "0.90" {
            // (One for more than there is before it is the disk's whose last
            // partition this is; blkid has it so too.)
            if le32(&b, 4) == 0 && size_090(&b) <= off {
                return Some(v090(&b));
            }
            continue;
        }
        // A 1.x superblock records its own offset (in sectors); one found
        // at the wrong place is a stale copy or another format's data (an
        // offset past 2^64 bytes too: it can't wrap round to this one).
        if le32(&b, 4) != 1 || le64(&b, 144).checked_mul(512) != Some(off) {
            continue;
        }
        return Some(v1(&b, version));
    }
    None
}

/// What the md superblock of a whole disk says of its array, a RAID1 whose
/// data starts where the disk does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    version: &'static str,
    /// As mdadm writes it.
    pub uuid: String,
    /// "homehost:name"; one of metadata 0.90 has none.
    name: Option<String>,
    level: u32,
    created: u64,
    /// When it was last written, in seconds since 1970.
    pub updated: u64,
    /// Where the array's data starts on the disk, in sectors.
    start: u64,
}

/// The md superblock of SRC, a whole disk with sectors of SS bytes, if it is
/// such an array's.  None for one whose checksum is wrong, which the kernel
/// doesn't take, and for the last partition's own, which with metadata 0.90 is
/// where the disk's would be, but for no more than that has room for.  Of
/// several, the newest array's, as mdadm takes it.
pub fn member(src: &dyn ByteSource, ss: u64) -> Option<Member> {
    let table = crate::parttable::read_table(src, ss);
    let parts = table.map(|t| t.extents()).unwrap_or_default();
    (locations(src.size()).into_iter())
        .filter_map(|(version, at)| {
            let b = src.read_exact_at(at, SB_SIZE)?;
            if le32(&b, 0) != MAGIC {
                return None;
            }
            if version != "0.90" {
                let own = le32(&b, 4) == 1 && le64(&b, 144).checked_mul(512) == Some(at);
                let whole = crate::mdsb::csum(&b) == Some(le32(&b, crate::mdsb::CSUM));
                return (own && whole).then(|| Member {
                    version,
                    uuid: mdadm_uuid(sub(&b, 16, 16)),
                    name: crate::bytes::label(sub(&b, 32, 32)),
                    level: le32(&b, 72),
                    created: le64(&b, 64) & 0xff_ffff_ffff,
                    updated: le64(&b, 192) & 0xff_ffff_ffff,
                    start: le64(&b, 128),
                });
            }
            let last = |(_, start, n): &(u32, u64, u64)| {
                let at = at.checked_sub(start.saturating_mul(ss));
                let places = locations(n.saturating_mul(ss));
                let own = |o: u64| Some(o) == at && size_090(&b) <= o;
                places.iter().any(|(v, o)| *v == version && own(*o))
            };
            let own = le32(&b, 4) == 0 && !parts.iter().any(last);
            (own && whole_090(&b)).then(|| Member {
                version,
                uuid: uuid_090(&b),
                name: None,
                level: le32(&b, 28),
                created: u64::from(le32(&b, 24)),
                updated: u64::from(le32(&b, 128)),
                start: 0,
            })
        })
        .max_by_key(|m| m.created)
        .filter(|m| m.level == 1 && m.start == 0)
}

/// Whether the 0.90 superblock B has the checksum the kernel wants
/// (`calc_sb_csum`, `md_csum_fold`): of its words, that field as zero, the
/// carry folded in, and compared as 16 bits.
fn whole_090(b: &[u8]) -> bool {
    let fold = |n: u32| {
        let n = (n & 0xffff).saturating_add(n >> 16);
        (n & 0xffff).saturating_add(n >> 16)
    };
    let has = le32(b, 152);
    let words: u64 = b.chunks_exact(4).map(|w| u64::from(le32(w, 0))).sum();
    let sum = words.saturating_sub(u64::from(has));
    let (low, carry) = (le32(&sum.to_le_bytes(), 0), le32(&sum.to_le_bytes(), 4));
    fold(low.wrapping_add(carry)) == fold(has)
}

impl Member {
    /// The array, for people.
    pub fn array(&self) -> String {
        let name = self.name.as_ref().map(|n| format!(" {n}"));
        format!(
            "md array{}, metadata {}, UUID {}",
            name.unwrap_or_default(),
            self.version,
            self.uuid
        )
    }
}

fn v1(b: &[u8], version: &str) -> Content {
    let level = le32(b, 72) as i32;
    let dev_number = le32(b, 160);
    let max_dev = le32(b, 220);
    let role = if dev_number < max_dev.min(1920) {
        Some(le16(b, 256 + 2 * dev_number as usize))
    } else {
        None
    };
    let role_text = match role {
        Some(0xffff) => "spare".to_string(),
        Some(0xfffe) => "faulty".to_string(),
        Some(0xfffd) => "journal".to_string(),
        Some(n) => format!("active {n}"),
        None => "unknown".to_string(),
    };
    let feature_map = le32(b, 8);
    let mut d = Obj::new()
        .set("metadata", version)
        .set("level", level_name(level))
        .set("raid_disks", le32(b, 92))
        .set("layout", le32(b, 76))
        // Sectors past 2^64 bytes (a crafted or damaged member's) are the
        // most there is, not wrapped round: load's size checks then report
        // the member, which stays in the dump.
        .set("chunk_size", u64::from(le32(b, 88)).saturating_mul(512))
        .set("component_size_bytes", le64(b, 80).saturating_mul(512))
        .set("data_offset_bytes", le64(b, 128).saturating_mul(512))
        .set("data_size_bytes", le64(b, 136).saturating_mul(512))
        .set("super_offset_bytes", le64(b, 144).saturating_mul(512))
        .set("mdadm_uuid", mdadm_uuid(sub(b, 16, 16)))
        .set("device_uuid", uuid(sub(b, 168, 16)))
        .set("device_number", dev_number)
        .set("device_role", role_text)
        .set("events", le64(b, 200))
        .set("creation_time", le64(b, 64) & 0xff_ffff_ffff)
        .set("update_time", le64(b, 192) & 0xff_ffff_ffff)
        .set("feature_map", format!("0x{feature_map:x}"))
        .set("write_intent_bitmap", feature_map & 1 != 0)
        .set("ppl", feature_map & 0x400 != 0)
        // Newer kernels (Linux 6.18 on) keep the array's logical block size
        // here, where older ones have padding that must be zero.
        .set("logical_block_size", le32(b, 224));
    if feature_map & 1 != 0 {
        d.put("bitmap_offset_sectors", le32(b, 96) as i32);
    }
    Content {
        kind: "linux_raid_member".into(),
        usage: "raid",
        uuid: Some(uuid(sub(b, 16, 16))),
        // "homehost:name"; mdadm shows the part after the colon as the name.
        label: crate::bytes::label(sub(b, 32, 32)),
        version: Some(version.into()),
        details: d,
        extra: None,
    }
}

/// How much of each disk the array of the 0.90 superblock B takes.
fn size_090(b: &[u8]) -> u64 {
    u64::from(le32(b, 32)).saturating_mul(1024)
}

/// The UUID in the 0.90 superblock B, as mdadm writes it.
fn uuid_090(b: &[u8]) -> String {
    format!(
        "{:08x}:{:08x}:{:08x}:{:08x}",
        le32(b, 20),
        le32(b, 52),
        le32(b, 56),
        le32(b, 60)
    )
}

fn v090(b: &[u8]) -> Content {
    let mut raw = Vec::with_capacity(16);
    raw.extend_from_slice(sub(b, 20, 4));
    raw.extend_from_slice(sub(b, 52, 12));
    let d = Obj::new()
        .set("metadata", "0.90")
        .set("level", level_name(le32(b, 28) as i32))
        .set("raid_disks", le32(b, 40))
        .set("component_size_bytes", u64::from(le32(b, 32)) * 1024)
        .set("md_minor", le32(b, 44))
        .set("layout", le32(b, 256))
        .set("chunk_size", le32(b, 260))
        .set("mdadm_uuid", uuid_090(b))
        .set("creation_time", le32(b, 24))
        .set("update_time", le32(b, 128));
    Content {
        kind: "linux_raid_member".into(),
        usage: "raid",
        uuid: Some(uuid(&raw)),
        label: None,
        version: Some("0.90".into()),
        details: d,
        extra: None,
    }
}

#[cfg(test)]
pub mod sample {
    /// A 1.x member superblock at `off` of a `size`-byte device.
    pub fn v1(
        size: usize,
        off: usize,
        name: &str,
        level: i32,
        dev_number: u32,
        role: u16,
    ) -> Vec<u8> {
        let mut img = vec![0u8; size];
        let b = &mut img[off..off + 4096];
        b[0..4].copy_from_slice(&0xa92b_4efcu32.to_le_bytes());
        b[4..8].copy_from_slice(&1u32.to_le_bytes());
        b[8..12].copy_from_slice(&1u32.to_le_bytes()); // bitmap
        for (i, x) in b[16..32].iter_mut().enumerate() {
            *x = 0x30 + i as u8;
        }
        b[32..32 + name.len()].copy_from_slice(name.as_bytes());
        b[72..76].copy_from_slice(&level.to_le_bytes());
        b[80..88].copy_from_slice(&((size as u64 / 512).saturating_sub(4096)).to_le_bytes());
        b[88..92].copy_from_slice(&1024u32.to_le_bytes());
        b[92..96].copy_from_slice(&2u32.to_le_bytes());
        b[96..100].copy_from_slice(&8u32.to_le_bytes());
        b[128..136].copy_from_slice(&2048u64.to_le_bytes());
        b[144..152].copy_from_slice(&((off / 512) as u64).to_le_bytes());
        b[160..164].copy_from_slice(&dev_number.to_le_bytes());
        b[168] = 0x99;
        b[200..208].copy_from_slice(&17u64.to_le_bytes());
        b[220..224].copy_from_slice(&2u32.to_le_bytes());
        let r = 256 + 2 * dev_number as usize;
        b[r..r + 2].copy_from_slice(&role.to_le_bytes());
        img
    }

    /// When `disk`'s superblock was last written: 2026-11-04T21:44:05Z.
    pub const UPDATED: u32 = 1_793_828_645;

    /// A blank disk of `sectors` sectors but for a member superblock of
    /// metadata `version` (1.0, 1.2 or 0.90): of a `level` array that takes
    /// `component` sectors of each disk.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    pub fn disk(version: &str, sectors: usize, level: i32, component: u64) -> Vec<u8> {
        let size = sectors * 512;
        if version == "0.90" {
            let mut img = vec![0u8; size];
            edit(&mut img, version, |sb| {
                for (i, v) in [
                    (0, super::MAGIC),
                    (20, 0x3031_3233),
                    (28, level as u32),
                    (32, (component / 2) as u32),
                    (128, UPDATED),
                ] {
                    sb[i..][..4].copy_from_slice(&v.to_le_bytes());
                }
            });
            return img;
        }
        let mut img = v1(size, place(version, size), "host:0", level, 0, 0);
        edit(&mut img, version, |sb| {
            sb[80..88].copy_from_slice(&component.to_le_bytes());
            if version == "1.0" {
                sb[128..136].fill(0);
            }
            sb[192..196].copy_from_slice(&UPDATED.to_le_bytes());
        });
        img
    }

    #[allow(clippy::cast_possible_truncation)]
    fn place(version: &str, size: usize) -> usize {
        let places = super::locations(size as u64);
        let own = places.iter().find(|l| l.0 == version);
        own.map_or(0, |l| l.1 as usize)
    }

    /// `change` made to `disk`'s superblock, and its checksum right again.
    #[allow(clippy::arithmetic_side_effects, clippy::cast_possible_truncation)]
    pub fn edit(img: &mut [u8], version: &str, change: impl FnOnce(&mut [u8])) {
        let off = place(version, img.len());
        let sb = &mut img[off..][..4096];
        change(sb);
        if version == "0.90" {
            sb[152..156].fill(0);
            let words = sb.chunks_exact(4).map(|w| u64::from(super::le32(w, 0)));
            let sum: u64 = words.sum();
            let sum = (sum as u32).wrapping_add((sum >> 32) as u32);
            sb[152..156].copy_from_slice(&sum.to_le_bytes());
        } else {
            let sum = crate::mdsb::csum(sb).unwrap_or_default();
            sb[crate::mdsb::CSUM..][..4].copy_from_slice(&sum.to_le_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::MemSource;
    use crate::json::Value;

    #[test]
    fn v12_member() {
        let c = probe(&MemSource(sample::v1(1 << 20, 4096, "cinqcent:0", 1, 1, 1))).unwrap();
        assert_eq!(c.kind, "linux_raid_member");
        assert_eq!(c.version.as_deref(), Some("1.2"));
        assert_eq!(
            c.uuid.as_deref(),
            Some("30313233-3435-3637-3839-3a3b3c3d3e3f")
        );
        assert_eq!(c.label.as_deref(), Some("cinqcent:0"));
        let d = c.details.build();
        assert_eq!(d.get("level").and_then(Value::as_str), Some("raid1"));
        assert_eq!(
            d.get("mdadm_uuid").and_then(Value::as_str),
            Some("30313233:34353637:38393a3b:3c3d3e3f")
        );
        assert_eq!(
            d.get("device_role").and_then(Value::as_str),
            Some("active 1")
        );
        assert_eq!(
            d.get("chunk_size").and_then(Value::as_u64),
            Some(512 * 1024)
        );
        assert_eq!(
            d.get("data_offset_bytes").and_then(Value::as_u64),
            Some(1 << 20)
        );
        assert_eq!(d.get("write_intent_bitmap"), Some(&Value::Bool(true)));
        assert_eq!(
            d.get("bitmap_offset_sectors").and_then(Value::as_i64),
            Some(8)
        );
        assert_eq!(d.get("events").and_then(Value::as_u64), Some(17));
    }

    #[test]
    fn v11_and_v10() {
        let c = probe(&MemSource(sample::v1(1 << 20, 0, "x", 0, 0, 0xffff))).unwrap();
        assert_eq!(c.version.as_deref(), Some("1.1"));
        assert_eq!(
            c.details.build().get("device_role").and_then(Value::as_str),
            Some("spare")
        );
        let size = (1 << 20) + 3 * 512;
        let off = ((size / 512 - 16) & !7) * 512;
        let c = probe(&MemSource(sample::v1(size, off, "esp", 1, 0, 0xfffe))).unwrap();
        assert_eq!(c.version.as_deref(), Some("1.0"));
        assert_eq!(
            c.details.build().get("device_role").and_then(Value::as_str),
            Some("faulty")
        );
    }

    #[test]
    fn stale_superblock_at_wrong_offset_is_ignored() {
        // A 1.2 superblock that says it lives at sector 0 isn't a 1.2 one.
        let mut img = sample::v1(1 << 20, 4096, "x", 1, 0, 0);
        img[4096 + 144..4096 + 152].copy_from_slice(&0u64.to_le_bytes());
        assert!(probe(&MemSource(img)).is_none());
        let mut img = sample::v1(1 << 20, 4096, "x", 1, 0, 0);
        img[4096 + 4] = 2; // major version 2 doesn't exist
        assert!(probe(&MemSource(img)).is_none());
        assert!(probe(&MemSource(vec![0u8; 1 << 16])).is_none());
        assert!(probe(&MemSource(vec![0u8; 100])).is_none());
    }

    /// OtterGrind2 e937b47e2e69e474: a device that ends inside the superblock
    /// is no member, wherever it ends (1.1 cut at 8 to 31 bytes panicked: no
    /// UUID to print).  1.0 and 0.90 count back from the end: never cut.
    #[test]
    fn superblock_cut_short_is_no_member() {
        for (version, off) in [("1.1", 0), ("1.2", 4096)] {
            let mut img = sample::v1(off + SB_SIZE, off, "x", 1, 200, 1);
            let c = probe(&MemSource(img.clone())).unwrap();
            assert_eq!(c.version.as_deref(), Some(version));
            assert_eq!(
                c.details.build().get("device_role").and_then(Value::as_str),
                Some("unknown") // 200 is past the sample's max_dev, 2
            );
            while img.pop().is_some() {
                let n = img.len();
                assert!(probe(&MemSource(img.clone())).is_none(), "{version}: {n}");
            }
        }
        for sectors in 0..1024 {
            for (version, off) in locations(sectors * 512) {
                assert!(
                    matches!(version, "1.1" | "1.2") || off + SB_SIZE as u64 <= sectors * 512,
                    "{version} on {sectors} sectors"
                );
            }
        }
    }

    /// ext-audit 011: a 1.2 superblock whose own offset, times 512, wraps
    /// round to 4096 (2^55 + 8 sectors) is no 1.2 one; sizes in sectors
    /// past 2^64 bytes are the most there is, and the member stays.
    #[test]
    fn sector_counts_past_u64() {
        let mut img = sample::v1(1 << 20, 4096, "x", 1, 0, 0);
        img[4096 + 144..4096 + 152].copy_from_slice(&((1u64 << 55) + 8).to_le_bytes());
        assert!(probe(&MemSource(img)).is_none());
        let mut img = sample::v1(1 << 20, 4096, "x", 1, 0, 0);
        for at in [80, 128, 136] {
            img[4096 + at..4096 + at + 8].copy_from_slice(&u64::MAX.to_le_bytes());
        }
        let d = probe(&MemSource(img)).unwrap().details.build();
        for k in [
            "component_size_bytes",
            "data_offset_bytes",
            "data_size_bytes",
        ] {
            assert_eq!(d.get(k).and_then(Value::as_u64), Some(u64::MAX), "{k}");
        }
        assert_eq!(
            d.get("super_offset_bytes").and_then(Value::as_u64),
            Some(4096)
        );
    }

    #[test]
    fn v090_member() {
        let size = 1 << 20;
        let off = (((size / 512) & !127) - 128) * 512;
        let mut img = vec![0u8; size];
        let b = &mut img[off..off + 4096];
        b[0..4].copy_from_slice(&MAGIC.to_le_bytes());
        b[8..12].copy_from_slice(&90u32.to_le_bytes());
        b[20..24].copy_from_slice(&0x0102_0304u32.to_le_bytes());
        b[28..32].copy_from_slice(&5u32.to_le_bytes());
        b[32..36].copy_from_slice(&960u32.to_le_bytes());
        b[40..44].copy_from_slice(&3u32.to_le_bytes());
        b[52..56].copy_from_slice(&0x0506_0708u32.to_le_bytes());
        b[256..260].copy_from_slice(&2u32.to_le_bytes());
        b[260..264].copy_from_slice(&65536u32.to_le_bytes());
        let c = probe(&MemSource(img.clone())).unwrap();
        assert_eq!(c.version.as_deref(), Some("0.90"));
        assert_eq!(
            c.uuid.as_deref(),
            Some("04030201-0807-0605-0000-000000000000")
        );
        let d = c.details.build();
        assert_eq!(d.get("level").and_then(Value::as_str), Some("raid5"));
        assert_eq!(
            d.get("mdadm_uuid").and_then(Value::as_str),
            Some("01020304:05060708:00000000:00000000")
        );
        assert_eq!(
            d.get("component_size_bytes").and_then(Value::as_u64),
            Some(960 * 1024)
        );
        assert_eq!(d.get("chunk_size").and_then(Value::as_u64), Some(65536));
        // For more than there is: the disk's, not its last partition's (QA 25).
        img[off + 32] += 1;
        assert!(probe(&MemSource(img)).is_none());
    }

    /// QA 25: until its array runs, a whole disk of a RAID1 whose data starts
    /// where the disk does shows the partitions that are inside.
    #[test]
    fn a_member_is_of_a_raid1_that_starts_where_the_disk_does() {
        const N: usize = 16384;
        let of = |img: &[u8]| member(&MemSource(img.to_vec()), 512);
        // An MBR's partition from sector 2048 to the disk's end.
        let to_the_end = |mut img: Vec<u8>| {
            crate::parttable::build::mbr_entry(&mut img[..512], 0, 0, 0x83, 2048, 14336);
            img
        };
        for (version, at, sum, array) in [
            (
                "1.0",
                N - 16,
                217,
                "md array host:0, metadata 1.0, UUID 30313233:34353637:38393a3b:3c3d3e3f",
            ),
            (
                "0.90",
                N - 128,
                153,
                "md array, metadata 0.90, UUID 30313233:00000000:00000000:00000000",
            ),
        ] {
            let disk = sample::disk(version, N, 1, 16128);
            let m = of(&disk).unwrap();
            assert_eq!(m.array(), array);
            assert_eq!(m.updated, u64::from(sample::UPDATED));
            assert_eq!(of(&to_the_end(disk.clone())), Some(m), "{version}");
            assert_eq!(of(&sample::disk(version, N, 5, 16128)), None, "{version}");
            // A superblock that isn't whole: in what it says, or in its sum.
            for byte in [40, sum] {
                let mut bad = disk.clone();
                bad[at * 512 + byte] ^= 2;
                assert_eq!(of(&bad), None, "{version} {byte}");
            }
        }
        assert_eq!(of(&sample::disk("1.2", N, 1, 14080)), None);
        assert_eq!(of(&vec![0; N * 512]), None);
        // The last partition's own 0.90 superblock is where the disk's is.
        let last = to_the_end(sample::disk("0.90", N, 1, 14208));
        assert_eq!(of(&last), None);
        // Of two superblocks, the one of the array that was made last.
        for (made, last) in [(1, "1.0"), (3, "0.90")] {
            let mut both = sample::disk("1.0", N, 1, 16128);
            let at = (N - 128) * 512;
            both[at..][..4096].copy_from_slice(&sample::disk("0.90", N, 1, 16128)[at..][..4096]);
            sample::edit(&mut both, "0.90", |sb| sb[24] = made);
            sample::edit(&mut both, "1.0", |sb| sb[64] = 2);
            assert_eq!(of(&both).unwrap().version, last);
        }
    }

    #[test]
    fn level_names() {
        assert_eq!(level_name(-1), "linear");
        assert_eq!(level_name(-4), "multipath");
        assert_eq!(level_name(-5), "faulty");
        assert_eq!(level_name(10), "raid10");
        assert_eq!(level_name(0), "raid0");
    }

    #[test]
    fn location_math() {
        let l = locations(1 << 20);
        assert_eq!(l[2], ("1.0", ((2048 - 16) & !7) * 512));
        assert_eq!(l[3], ("0.90", (2048 - 128) * 512));
        assert_eq!(locations(8192).len(), 3); // 16 sectors: room for 1.0
        assert_eq!(locations(4096).len(), 2);
        assert_eq!(locations(0).len(), 2);
    }
}
