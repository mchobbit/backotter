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
use std::collections::BTreeSet;

const MAGIC: u32 = 0xa92b_4efc;
/// What the kernel and mdadm read of a member's superblock, whole or not at
/// all: a 1.x one's roles end here at the latest, a 0.90 one is this long.
const SB_SIZE: usize = 4096;
/// The most devices an array has: the roles a 1.x superblock has room for.
pub const MAX_DISKS: u32 = 1920;

/// Where each superblock format puts itself on a device of `size` bytes:
/// (version, offset).
fn locations(size: u64) -> Vec<(&'static str, u64)> {
    // autorewritten
    const KIB: u64 = 1024;
    let round_down = |n: u64, block: u64| n & !(block - 1);
    // 8 KiB before the end, or up to 4 KiB more.
    let v1_0 = size.checked_sub(8 * KIB).map(|at| round_down(at, 4 * KIB));
    // The start of the last whole 64 KiB.
    let v0_90 = round_down(size, 64 * KIB).checked_sub(64 * KIB);

    let mut places = vec![("1.1", 0), ("1.2", 4 * KIB)];
    places.extend(v1_0.map(|at| ("1.0", at)));
    places.extend(v0_90.map(|at| ("0.90", at)));
    places
}

/// The member's superblock, and its version: the first in `locations`' order
/// that is one and belongs where it lies.
fn superblock(src: &dyn ByteSource) -> Option<(&'static str, Vec<u8>)> {
    // autorewritten
    let size = src.size();
    locations(size).into_iter().find_map(|(version, at)| {
        // One the device's end cuts short is no member's: its missing fields
        // (the UUIDs, this member's role) would read as empty or as zeros.
        if size.saturating_sub(at) < SB_SIZE as u64 {
            return None;
        }
        let b = src.read_exact_at(at, SB_SIZE)?;
        let major = le32(&b, 4);
        let belongs = if version == "0.90" {
            // (One for more than there is before it is the disk's whose last
            // partition this is; blkid has it so too.)
            major == 0 && size_090(&b) <= at
        } else {
            // A 1.x superblock records its own offset (in sectors); one found
            // at the wrong place is a stale copy or another format's data (an
            // offset past 2^64 bytes too: it can't wrap round to this one).
            major == 1 && le64(&b, 144).checked_mul(512) == Some(at)
        };
        (le32(&b, 0) == MAGIC && belongs).then_some((version, b))
    })
}

/// How much of each disk the array of the 0.90 superblock B takes, in bytes.
fn size_090(b: &[u8]) -> u64 {
    u64::from(le32(b, 32)).saturating_mul(1024)
}

/// The 16 bytes of a 1.x superblock's UUID, as mdadm writes them.
fn mdadm_uuid(b: &[u8]) -> String {
    [0, 4, 8, 12].map(|at| hex(sub(b, at, 4))).join(":")
}

/// The UUID in the 0.90 superblock B, as mdadm writes it: its four numbers,
/// the first of them apart from the others.
fn uuid_090(b: &[u8]) -> String {
    let [n0, n1, n2, n3] = [20, 52, 56, 60].map(|at| le32(b, at));
    format!("{n0:08x}:{n1:08x}:{n2:08x}:{n3:08x}")
}

pub fn level_name(level: i32) -> String {
    match level {
        -1 => "linear".into(),
        -4 => "multipath".into(),
        -5 => "faulty".into(),
        n => format!("raid{n}"),
    }
}

pub fn probe(src: &dyn ByteSource) -> Option<Content> {
    // autorewritten
    let (version, b) = superblock(src)?;
    let (uuid_bytes, label, details) = if version == "0.90" {
        // Its UUID is in two pieces.
        let uuid_bytes = [sub(&b, 20, 4), sub(&b, 52, 12)].concat();
        (uuid_bytes, None, v090(&b))
    } else {
        // "homehost:name"; mdadm shows the part after the colon as the name.
        let label = crate::bytes::label(sub(&b, 32, 32));
        (sub(&b, 16, 16).to_vec(), label, v1(&b, version))
    };
    Some(Content {
        kind: "linux_raid_member".into(),
        usage: "raid",
        uuid: Some(uuid(&uuid_bytes)),
        label,
        version: Some(version.into()),
        details,
        extra: None,
    })
}

/// What the 1.x superblock B says.
fn v1(b: &[u8], version: &str) -> Obj {
    // autorewritten
    let level = le32(b, 72) as i32;
    let features = le32(b, 8);
    let has_bitmap = features & 1 != 0;
    let in_bytes = |sectors: u64| sectors.saturating_mul(512);
    // Seconds since 1970; the bits above these 40 are microseconds.
    let time = |at| le64(b, at) & 0xff_ffff_ffff;
    let mut d = Obj::new()
        .set("metadata", version)
        .set("level", level_name(level))
        .set("raid_disks", le32(b, 92))
        .set("layout", le32(b, 76))
        // Sectors past 2^64 bytes (a crafted or damaged member's) are the
        // most there is, not wrapped round: load's size checks then report
        // the member, which stays in the dump.
        .set("chunk_size", in_bytes(le32(b, 88).into()))
        .set("component_size_bytes", in_bytes(le64(b, 80)))
        .set("data_offset_bytes", in_bytes(le64(b, 128)))
        .set("data_size_bytes", in_bytes(le64(b, 136)))
        .set("super_offset_bytes", in_bytes(le64(b, 144)))
        .set("mdadm_uuid", mdadm_uuid(sub(b, 16, 16)))
        .set("device_uuid", uuid(sub(b, 168, 16)))
        .set("device_number", le32(b, 160))
        .set("device_role", role(b))
        .set("events", le64(b, 200))
        .set("creation_time", time(64))
        .set("update_time", time(192))
        .set("feature_map", format!("0x{features:x}"))
        .set("write_intent_bitmap", has_bitmap)
        .set("ppl", features & 0x400 != 0)
        // Newer kernels (Linux 6.18 on) keep the array's logical block size
        // here, where older ones have padding that must be zero.
        .set("logical_block_size", le32(b, 224));
    if has_bitmap {
        // From the superblock on; before it when negative.
        d.put("bitmap_offset_sectors", le32(b, 96) as i32);
    }
    d
}

/// What the member with the 1.x superblock B is in its array: the superblock
/// ends in a table of roles, by device number.
fn role(b: &[u8]) -> String {
    // autorewritten
    let number = le32(b, 160);
    let max_dev = le32(b, 220);
    if number >= max_dev.min(MAX_DISKS) {
        return "unknown".into();
    }
    match le16(b, 256 + 2 * number as usize) {
        0xffff => "spare".into(),
        0xfffe => "faulty".into(),
        0xfffd => "journal".into(),
        place => format!("active {place}"),
    }
}

/// What the 0.90 superblock B says.
fn v090(b: &[u8]) -> Obj {
    // autorewritten
    Obj::new()
        .set("metadata", "0.90")
        .set("level", level_name(le32(b, 28) as i32))
        .set("raid_disks", le32(b, 40))
        .set("component_size_bytes", size_090(b))
        .set("md_minor", le32(b, 44))
        .set("layout", le32(b, 256))
        // (In bytes here, not in sectors.)
        .set("chunk_size", le32(b, 260))
        .set("mdadm_uuid", uuid_090(b))
        .set("creation_time", le32(b, 24))
        .set("update_time", le32(b, 128))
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

/// The md superblock of SRC, a whole disk with sectors of SS bytes, if its
/// array is such a RAID1.
///
/// Of several superblocks the newest array's counts, as mdadm takes it,
/// whatever that array is.  Left out are one whose checksum is wrong, which
/// the kernel doesn't take, and a partition's own (`is_partitions`).
pub fn member(src: &dyn ByteSource, ss: u64) -> Option<Member> {
    // autorewritten
    let table = crate::parttable::read_table(src, ss);
    let partitions = table.map(|t| t.extents()).unwrap_or_default();
    let member_at = |(version, at)| {
        let b = src.read_exact_at(at, SB_SIZE)?;
        if le32(&b, 0) != MAGIC {
            return None;
        }
        if version != "0.90" {
            return member_1(&b, version, at);
        }
        let of_a_partition = partitions.iter().any(|&(_, start, sectors)| {
            is_partitions(&b, at, start.saturating_mul(ss), sectors.saturating_mul(ss))
        });
        if of_a_partition { None } else { member_090(&b) }
    };
    (locations(src.size()).into_iter())
        .filter_map(member_at)
        .max_by_key(|m| m.created)
        .filter(|m| m.level == 1 && m.start == 0)
}

/// Whether the 0.90 superblock B, at byte AT of the disk, is that of the
/// partition of SIZE bytes from byte START on: the last partition's can lie
/// just where the disk's would.  One for more than the partition has room for
/// is the disk's.
fn is_partitions(b: &[u8], at: u64, start: u64, size: u64) -> bool {
    let Some(inside) = at.checked_sub(start) else {
        return false;
    };
    locations(size).contains(&("0.90", inside)) && size_090(b) <= inside
}

/// What the 1.x superblock B says, if it is whole and belongs at byte AT.
fn member_1(b: &[u8], version: &'static str, at: u64) -> Option<Member> {
    // autorewritten
    let belongs = le32(b, 4) == 1 && le64(b, 144).checked_mul(512) == Some(at);
    let whole = crate::mdsb::csum(b) == Some(le32(b, crate::mdsb::CSUM));
    // A time's low 40 bits are its seconds, the others microseconds.
    let seconds = |at| le64(b, at) & 0xff_ffff_ffff;
    (belongs && whole).then(|| Member {
        version,
        uuid: mdadm_uuid(sub(b, 16, 16)),
        name: crate::bytes::label(sub(b, 32, 32)),
        level: le32(b, 72),
        created: seconds(64),
        updated: seconds(192),
        start: le64(b, 128),
    })
}

/// What the 0.90 superblock B says, if it is whole.
fn member_090(b: &[u8]) -> Option<Member> {
    // autorewritten
    (le32(b, 4) == 0 && whole_090(b)).then(|| Member {
        version: "0.90",
        uuid: uuid_090(b),
        name: None,
        level: le32(b, 28),
        created: le32(b, 24).into(),
        updated: le32(b, 128).into(),
        start: 0,
    })
}

/// Whether the 0.90 superblock B has the checksum the kernel wants
/// (`calc_sb_csum`, `md_csum_fold`): of its words, that field as zero, the
/// carry folded in, and compared as 16 bits.
fn whole_090(b: &[u8]) -> bool {
    let stored = u64::from(le32(b, 152));
    let words: u64 = b.chunks_exact(4).map(|w| u64::from(le32(w, 0))).sum();
    let sum = words.saturating_sub(stored);
    // In the kernel's 32 bits, a carry out of this is lost.
    let sum = (sum & 0xffff_ffff).saturating_add(sum >> 32) & 0xffff_ffff;
    // Twice, as the first can carry again.
    let fold = |n: u64| (n & 0xffff).saturating_add(n >> 16);
    fold(fold(sum)) == fold(fold(stored))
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

/// The feature bits of a member that is rebuilt up to somewhere (2, and 128 by
/// a bitmap), reshaped (4, and 32 from the end back), has bad blocks (8),
/// replaces another (16) or gets another data offset (64).
const BUSY: u32 = 2 | 4 | 8 | 16 | 32 | 64 | 128;

/// What a member's superblock says of its array as it was last written, for
/// `State::agree`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct State {
    /// Counted up with each change the members were told of: one that
    /// dropped out stays behind.
    events: u64,
    /// Stopped with nothing left to do (no resync, rebuild or reshape), and
    /// this member has no bad blocks.
    clean: bool,
    /// Its number in the array, and the place each number has there: None a
    /// spare's, a journal's, or one that is gone's.
    number: usize,
    places: Vec<Option<usize>>,
}

pub(crate) fn state(src: &dyn ByteSource) -> Option<State> {
    let (version, b) = superblock(src)?;
    Some(if version == "0.90" {
        state_090(&b)
    } else {
        state_1x(&b)
    })
}

fn state_1x(b: &[u8]) -> State {
    // autorewritten
    let max_dev = le32(b, 220) as usize;
    let resynced_to = le64(b, 208);
    // The table of roles; from 0xff00 up they are no places.
    let table = sub(b, 256, SB_SIZE - 256);
    let roles = table.chunks_exact(2).map(|role| le16(role, 0));
    let place = |role: u16| (role < 0xff00).then_some(role.into());
    State {
        events: le64(b, 200),
        clean: resynced_to == u64::MAX && le32(b, 8) & BUSY == 0,
        number: le32(b, 160) as usize,
        places: roles.take(max_dev).map(place).collect(),
    }
}

fn state_090(b: &[u8]) -> State {
    // autorewritten
    // Each device has 128 bytes: number, major, minor, place, state (faulty 1,
    // active 2, in sync 4, removed 8).  This one's are there again at the end.
    const DEVICES: usize = 512;
    const THIS: usize = 3968;
    let place = |at| (le32(b, at + 16) & 15 == 6).then_some(le32(b, at + 12) as usize);
    let stopped = le32(b, 132) & 1 != 0;
    State {
        events: le64(b, 156),
        // (A minor version of 91: it is being reshaped.)
        clean: stopped && le32(b, 8) == 90,
        number: le32(b, THIS) as usize,
        places: (DEVICES..THIS).step_by(128).map(place).collect(),
    }
}

impl State {
    /// Its place in the array, by its own superblock.
    pub(crate) fn place(&self) -> Option<usize> {
        self.place_of(self.number)
    }

    /// The place it gives the device with this NUMBER.
    fn place_of(&self, number: usize) -> Option<usize> {
        self.places.get(number).copied().flatten()
    }

    /// Whether ALL, an array's members, hold the same as it: none missed
    /// what was written to the others, and each has all of them, and nobody
    /// else, in their places.
    pub(crate) fn agree(all: &[&State]) -> bool {
        // autorewritten
        let Some(first) = all.first() else {
            return false;
        };
        let numbers: BTreeSet<usize> = all.iter().map(|m| m.number).collect();
        let in_place = all.iter().filter(|m| m.place().is_some()).count();
        numbers.len() == all.len()
            && all.iter().all(|m| {
                m.clean
                    && m.events == first.events
                    && m.places.iter().flatten().count() == in_place
                    && all.iter().all(|x| m.place_of(x.number) == x.place())
            })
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
        b[208..216].fill(0xff); // no resync due
        b[220..224].copy_from_slice(&2u32.to_le_bytes());
        b[256..260].fill(0xff); // spares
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

    /// The same, of the array whose devices have the roles ROLES, told of
    /// EVENTS changes.
    pub fn v1_of(img: &mut [u8], off: usize, events: u64, roles: &[u16]) {
        let b = &mut img[off..off + 4096];
        b[200..208].copy_from_slice(&events.to_le_bytes());
        b[220..224].copy_from_slice(&(roles.len() as u32).to_le_bytes());
        for (r, role) in b[256..].chunks_mut(2).zip(roles) {
            r.copy_from_slice(&role.to_le_bytes());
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

    /// The members of an array agree when it was stopped with all of them in
    /// it, and not once one of them missed something, or something was still
    /// to do.
    #[test]
    fn members_that_agree() {
        const GONE: u16 = 0xfffe;
        const SPARE: u16 = 0xffff;
        let one = |number: u32, events, roles: &[u16], change: &dyn Fn(&mut [u8])| {
            let mut img = sample::v1(1 << 16, 4096, "x", 1, number.min(1), 0);
            img[4096 + 160..4096 + 164].copy_from_slice(&number.to_le_bytes());
            sample::v1_of(&mut img, 4096, events, roles);
            change(&mut img[4096..]);
            state(&MemSource(img)).unwrap()
        };
        let as_is: &dyn Fn(&mut [u8]) = &|_| {};
        let agree = |all: &[State]| State::agree(&all.iter().collect::<Vec<_>>());
        let first = || one(0, 4711, &[0, 1], as_is);
        assert_eq!(first().place(), Some(0));
        assert!(agree(&[first(), one(1, 4711, &[0, 1], as_is)]));
        for (what, second) in [
            ("stale", one(1, 17, &[0, 1], as_is)),
            ("ran alone too", one(1, 4711, &[GONE, 1], as_is)),
            ("a spare", one(1, 4711, &[0, SPARE], as_is)),
            (
                "being resynced",
                one(1, 4711, &[0, 1], &|b| b[208..216].fill(0)),
            ),
            ("being rebuilt", one(1, 4711, &[0, 1], &|b| b[8] |= 2)),
            ("with bad blocks", one(1, 4711, &[0, 1], &|b| b[8] |= 8)),
            ("the same member", first()),
        ] {
            assert!(!agree(&[first(), second.clone()]), "{what}");
            assert!(!agree(&[second, first()]), "{what}, the other way round");
        }
        assert!(!agree(&[first()]) && !agree(&[]));
        assert!(agree(&[one(0, 4711, &[0], as_is)]));
        // The other is gone from the one that ran on alone.
        assert!(!agree(&[
            one(0, 4711, &[0, GONE], as_is),
            one(1, 4711, &[0, 1], as_is)
        ]));
        // One that came back has a number of its own; a spare has no place.
        let back = [0, GONE, 1, SPARE];
        let all = [0, 2, 3].map(|n| one(n, 9, &back, as_is));
        assert!(agree(&all));
        assert_eq!(all.each_ref().map(State::place), [Some(0), Some(1), None]);
        assert!(!agree(&[one(0, 9, &back, as_is), one(3, 9, &back, as_is)]));
    }

    /// The same of a 0.90 member, whose devices have their state beside them.
    #[test]
    fn v090_members_that_agree() {
        const SYNC: u32 = 6;
        let one = |me: usize, minor: u32, clean: u32, events: u64, states: [u32; 2]| {
            let size = 1 << 20;
            let off = size - 128 * 512;
            let mut img = vec![0u8; size];
            let b = &mut img[off..off + 4096];
            let mut put = |at: usize, x: u32| b[at..at + 4].copy_from_slice(&x.to_le_bytes());
            put(0, MAGIC);
            put(8, minor);
            put(132, clean);
            put(156, events as u32);
            for (at, n) in [(512, 0), (640, 1), (3968, me)] {
                for (i, x) in [(0, n as u32), (12, n as u32), (16, states[n])] {
                    put(at + i, x);
                }
            }
            state(&MemSource(img)).unwrap()
        };
        let agree = |a: State, b: State| State::agree(&[&a, &b]);
        let whole = |me| one(me, 90, 1, 8, [SYNC; 2]);
        assert_eq!((whole(1).place(), whole(0).events), (Some(1), 8));
        assert!(agree(whole(0), whole(1)));
        for (what, second) in [
            ("stale", one(1, 90, 1, 6, [SYNC; 2])),
            ("not clean", one(1, 90, 0, 8, [SYNC; 2])),
            ("reshaping", one(1, 91, 1, 8, [SYNC; 2])),
            ("the other faulty", one(1, 90, 1, 8, [1, SYNC])),
            ("not in sync", one(1, 90, 1, 8, [SYNC, 0])),
            ("the same member", whole(0)),
        ] {
            assert!(!agree(whole(0), second), "{what}");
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
