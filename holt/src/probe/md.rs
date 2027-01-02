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

    /// The place it has all the data of: no spare's, nor one it is still being
    /// rebuilt in.
    pub(crate) fn full_place(&self) -> Option<usize> {
        self.place().filter(|_| self.clean)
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
    use super::{MAGIC, SB_SIZE, le32, locations};
    use crate::mdsb;

    pub(super) fn put(b: &mut [u8], at: usize, bytes: &[u8]) {
        b[at..][..bytes.len()].copy_from_slice(bytes);
    }

    pub(super) fn put32(b: &mut [u8], at: usize, n: u32) {
        put(b, at, &n.to_le_bytes());
    }

    pub(super) fn put64(b: &mut [u8], at: usize, n: u64) {
        put(b, at, &n.to_le_bytes());
    }

    /// A 1.x member superblock at `off` of a `size`-byte device.  Its
    /// checksum isn't set (`edit` does that).
    pub fn v1(
        size: usize,
        off: usize,
        name: &str,
        level: i32,
        dev_number: u32,
        role: u16,
    ) -> Vec<u8> {
        // autorewritten
        let mut img = vec![0; size];
        let sb = &mut img[off..][..SB_SIZE];
        put32(sb, 0, MAGIC);
        put32(sb, 4, 1); // major version
        put32(sb, 8, 1); // features: a bitmap
        put(sb, 16, b"0123456789:;<=>?"); // the array's UUID
        put(sb, 32, name.as_bytes());
        put(sb, 72, &level.to_le_bytes());
        put64(sb, 80, (size as u64 / 512).saturating_sub(4096)); // component
        put32(sb, 88, 1024); // chunk
        put32(sb, 92, 2); // raid disks
        put32(sb, 96, 8); // bitmap offset
        put64(sb, 128, 2048); // data offset
        put64(sb, 144, off as u64 / 512); // its own offset
        put32(sb, 160, dev_number);
        put(sb, 168, &[0x99]); // the device's UUID
        put64(sb, 200, 17); // events
        put64(sb, 208, u64::MAX); // no resync due
        put32(sb, 220, 2); // max_dev
        put(sb, 256, &[0xff; 4]); // the roles: spares
        put(sb, 256 + 2 * dev_number as usize, &role.to_le_bytes());
        img
    }

    /// When `disk`'s superblock was last written: 2026-11-04T21:44:05Z.
    pub const UPDATED: u32 = 1_793_828_645;

    /// A blank disk of `sectors` sectors but for a member superblock of
    /// metadata `version`: of a `level` array that takes `component` sectors
    /// of each disk.
    #[allow(clippy::cast_possible_truncation)]
    pub fn disk(version: &str, sectors: usize, level: i32, component: u64) -> Vec<u8> {
        // autorewritten
        let size = sectors * 512;
        if version == "0.90" {
            let mut img = vec![0; size];
            edit(&mut img, version, |sb| {
                put32(sb, 0, MAGIC);
                put32(sb, 20, 0x3031_3233); // the UUID's first number
                put(sb, 28, &level.to_le_bytes());
                put32(sb, 32, (component / 2) as u32); // in KiB
                put32(sb, 128, UPDATED);
            });
            return img;
        }
        let mut img = v1(size, place(version, size), "host:0", level, 0, 0);
        edit(&mut img, version, |sb| {
            put64(sb, 80, component);
            if version == "1.0" {
                put64(sb, 128, 0); // the data starts where the disk does
            }
            put32(sb, 192, UPDATED);
        });
        img
    }

    /// Where a superblock of metadata `version` is on `size` bytes.
    #[allow(clippy::cast_possible_truncation)]
    pub(super) fn place(version: &str, size: usize) -> usize {
        let places = locations(size as u64);
        let own = places.iter().find(|(v, _)| *v == version);
        own.map_or(0, |(_, at)| *at as usize)
    }

    /// `change` made to the superblock of metadata `version` in `img`, and
    /// its checksum right again.
    #[allow(clippy::arithmetic_side_effects, clippy::cast_possible_truncation)]
    pub fn edit(img: &mut [u8], version: &str, change: impl FnOnce(&mut [u8])) {
        // autorewritten
        let off = place(version, img.len());
        let sb = &mut img[off..][..SB_SIZE];
        change(sb);
        if version == "0.90" {
            put32(sb, 152, 0);
            let sum: u64 = sb.chunks_exact(4).map(|w| u64::from(le32(w, 0))).sum();
            put32(sb, 152, (sum as u32).wrapping_add((sum >> 32) as u32));
        } else {
            let sum = mdsb::csum(sb).unwrap_or_default();
            put32(sb, mdsb::CSUM, sum);
        }
    }

    /// Makes the member that `v1` put at `off` one of an array whose devices
    /// have the roles ROLES, told of EVENTS changes.
    pub fn v1_of(img: &mut [u8], off: usize, events: u64, roles: &[u16]) {
        let sb = &mut img[off..][..SB_SIZE];
        put64(sb, 200, events);
        put32(sb, 220, roles.len() as u32);
        for (slot, role) in sb[256..].chunks_mut(2).zip(roles) {
            slot.copy_from_slice(&role.to_le_bytes());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::sample::{place, put, put32, put64};
    use super::*;
    use crate::bytes::MemSource;
    use crate::parttable::build::mbr_entry;
    use std::cell::RefCell;

    /// The test disks' size, in sectors and in bytes.
    const SECTORS: usize = 2048;
    const SIZE: usize = SECTORS * 512;

    const VERSIONS: [&str; 4] = ["1.1", "1.2", "1.0", "0.90"];

    /// A disk with a whole superblock of metadata VERSION, of a RAID1 that
    /// starts where the disk does.
    fn raid1(version: &str) -> Vec<u8> {
        let mut img = sample::disk(version, SECTORS, 1, 1024);
        if version != "0.90" {
            sample::edit(&mut img, version, |sb| put64(sb, 128, 0));
        }
        img
    }

    /// `raid1` with a CHANGE in its superblock, and the checksum right again.
    fn changed(version: &str, change: impl FnOnce(&mut [u8])) -> Vec<u8> {
        let mut img = raid1(version);
        sample::edit(&mut img, version, change);
        img
    }

    /// The version that `probe` finds.
    fn version_of(img: &[u8]) -> Option<String> {
        probe(&MemSource(img.to_vec())).map(|c| c.version.unwrap())
    }

    fn json_of(img: Vec<u8>) -> String {
        let content = probe(&MemSource(img)).unwrap();
        assert!(content.extra.is_none());
        content.to_json().compact()
    }

    fn member_of(img: &[u8]) -> Option<Member> {
        member(&MemSource(img.to_vec()), 512)
    }

    /// A disk that notes what is read of it, with a bad sector at a byte.
    struct Noting {
        img: Vec<u8>,
        bad: Option<u64>,
        reads: RefCell<Vec<(u64, usize)>>,
    }

    impl ByteSource for Noting {
        fn size(&self) -> u64 {
            self.img.len() as u64
        }
        fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
            self.reads.borrow_mut().push((offset, len));
            let mut img = self.img.clone();
            if let Some(bad) = self.bad.filter(|bad| *bad >= offset) {
                img.truncate(bad as usize);
            }
            MemSource(img).read_at(offset, len)
        }
    }

    fn noting(img: Vec<u8>, bad: Option<u64>) -> Noting {
        let reads = RefCell::default();
        Noting { img, bad, reads }
    }

    // Where the superblock is.

    #[test]
    fn places_by_size() {
        // autorewritten
        for (sectors, v1_0, v0_90) in [
            (0, None, None),
            (15, None, None),
            (16, Some(0), None),
            (23, Some(0), None),
            (24, Some(8), None),
            (127, Some(104), None),
            (128, Some(112), Some(0)),
            (255, Some(232), Some(0)),
            (256, Some(240), Some(128)),
            (2048, Some(2032), Some(1920)),
            (2051, Some(2032), Some(1920)),
        ] {
            let mut places = vec![("1.1", 0), ("1.2", 4096)];
            places.extend(v1_0.map(|at| ("1.0", at * 512)));
            places.extend(v0_90.map(|at| ("0.90", at * 512)));
            // A last part of a sector doesn't count.
            for size in [sectors * 512, sectors * 512 + 511] {
                assert_eq!(locations(size), places, "{size} bytes");
            }
        }
    }

    /// OtterGrind2 e937b47e2e69e474: a device that ends inside the superblock
    /// is no member, wherever it ends (1.1 cut at 8 to 31 bytes panicked: no
    /// UUID to print).  1.0 and 0.90 count back from the end: never cut.
    #[test]
    fn superblock_cut_short_is_no_member() {
        // autorewritten
        for (version, off) in [("1.1", 0), ("1.2", 4096)] {
            let mut img = sample::v1(off + SB_SIZE, off, "x", 1, 200, 1);
            assert_eq!(version_of(&img).as_deref(), Some(version));
            while img.pop().is_some() {
                assert_eq!(version_of(&img), None, "{version}: {}", img.len());
            }
        }
        for size in (0..1024).map(|sectors| sectors * 512) {
            for (version, off) in locations(size).into_iter().skip(2) {
                assert!(off + SB_SIZE as u64 <= size, "{version} on {size} bytes");
            }
        }
    }

    #[test]
    fn a_superblock_counts_only_where_it_belongs() {
        // autorewritten
        for version in VERSIONS {
            assert_eq!(version_of(&raid1(version)).as_deref(), Some(version));
            let major = u32::from(version != "0.90");
            for (at, wrong) in [(0, 0), (4, major + 1), (4, 1 - major)] {
                let img = changed(version, |sb| put32(sb, at, wrong));
                assert_eq!(version_of(&img), None, "{version}: {wrong} at {at}");
                assert_eq!(member_of(&img), None, "{version}: {wrong} at {at}");
            }
        }
        // A 1.x one says where it is, in sectors.  ext-audit 011: 2^55 more,
        // times 512, would wrap round to the right place.
        for version in ["1.1", "1.2", "1.0"] {
            let own = place(version, SIZE) as u64 / 512;
            for wrong in [own + 1, own ^ 8, own + (1 << 55)] {
                let img = changed(version, |sb| put64(sb, 144, wrong));
                assert_eq!(version_of(&img), None, "{version}: {wrong}");
                assert_eq!(member_of(&img), None, "{version}: {wrong}");
            }
        }
        // A 0.90 one for more than there is before it is the disk's, not its
        // last partition's (QA 25): `member` takes it, as it is given a disk.
        let room = place("0.90", SIZE) as u32 / 1024;
        for (kib, found) in [(room, Some("0.90")), (room + 1, None)] {
            let img = changed("0.90", |sb| put32(sb, 32, kib));
            assert_eq!(version_of(&img).as_deref(), found, "{kib} KiB");
            assert!(member_of(&img).is_some(), "{kib} KiB");
        }
        for nothing in [0, 100, 1 << 16, SIZE] {
            assert_eq!(version_of(&vec![0; nothing]), None);
            assert_eq!(member_of(&vec![0; nothing]), None);
        }
    }

    #[test]
    fn of_two_superblocks_the_first_that_fits() {
        // autorewritten
        for (i, first) in VERSIONS.into_iter().enumerate() {
            for second in &VERSIONS[i + 1..] {
                let mut both = raid1(first);
                let at = place(second, SIZE);
                put(&mut both, at, &raid1(second)[at..][..SB_SIZE]);
                assert_eq!(version_of(&both).as_deref(), Some(first), "and {second}");
                both[place(first, SIZE) + 4] = 9; // a major version there isn't
                assert_eq!(version_of(&both).as_deref(), Some(*second), "not {first}");
            }
        }
        // On a small device two formats have one place.
        for (sectors, version) in [(16, "1.1"), (24, "1.2"), (2051, "1.0")] {
            let img = sample::disk("1.0", sectors, 1, 8);
            assert_eq!(version_of(&img).as_deref(), Some(version));
        }
    }

    #[test]
    fn what_is_read() {
        // autorewritten
        let places = VERSIONS.map(|version| (place(version, SIZE) as u64, SB_SIZE));
        let reads_of = |img: Vec<u8>| {
            let disk = noting(img, None);
            probe(&disk);
            disk.reads.into_inner()
        };
        assert_eq!(reads_of(vec![0; SIZE]), places);
        assert_eq!(reads_of(raid1("1.2")), places[..2]);
        // No place that the end cuts short.
        assert_eq!(reads_of(vec![0; 4095]), []);
        assert_eq!(reads_of(vec![0; 8191]), places[..1]);

        // `member` looks at all of them, after the partition table.
        let disk = noting(raid1("1.1"), None);
        assert!(member(&disk, 512).is_some());
        assert!(disk.reads.into_inner().ends_with(&places));

        // A place that can't be read doesn't end the search.
        let disk = noting(raid1("1.2"), Some(100));
        assert_eq!(probe(&disk).unwrap().version.as_deref(), Some("1.2"));
        assert!(state(&disk).is_some());
        assert!(member(&disk, 512).is_some());
    }

    // What `probe` says.

    #[test]
    fn json_of_1x() {
        // autorewritten
        let mut img = sample::v1(SIZE, 4096, "cinqcent:a name of just 32 bytes", 1, 1, 1);
        let sb = &mut img[4096..];
        put32(sb, 8, 0x401);
        put64(sb, 64, (5 << 40) | 5_000_000_001); // 5 microseconds
        put32(sb, 76, 258);
        put64(sb, 80, 1000);
        put32(sb, 92, 3);
        put(sb, 96, &(-16i32).to_le_bytes());
        put64(sb, 136, 1100);
        put(sb, 168, b"@ABCDEFGHIJKLMNO");
        put64(sb, 192, (6 << 40) | 1_800_000_000);
        put64(sb, 200, (1 << 40) | 17);
        put32(sb, 224, 4096);
        assert_eq!(
            json_of(img.clone()),
            concat!(
                r#"{"type":"linux_raid_member","usage":"raid","#,
                r#""uuid":"30313233-3435-3637-3839-3a3b3c3d3e3f","#,
                r#""label":"cinqcent:a name of just 32 bytes","#,
                r#""version":"1.2","metadata":"1.2","#,
                r#""level":"raid1","raid_disks":3,"layout":258,"#,
                r#""chunk_size":524288,"component_size_bytes":512000,"#,
                r#""data_offset_bytes":1048576,"data_size_bytes":563200,"#,
                r#""super_offset_bytes":4096,"#,
                r#""mdadm_uuid":"30313233:34353637:38393a3b:3c3d3e3f","#,
                r#""device_uuid":"40414243-4445-4647-4849-4a4b4c4d4e4f","#,
                r#""device_number":1,"device_role":"active 1","#,
                r#""events":1099511627793,"creation_time":5000000001,"#,
                r#""update_time":1800000000,"feature_map":"0x401","#,
                r#""write_intent_bitmap":true,"ppl":true,"#,
                r#""logical_block_size":4096,"bitmap_offset_sectors":-16}"#,
            )
        );
        // The bits that aren't the bitmap's or the PPL's.
        put32(&mut img, 4096 + 8, !0x401);
        assert!(json_of(img).ends_with(concat!(
            r#""feature_map":"0xfffffbfe","write_intent_bitmap":false,"#,
            r#""ppl":false,"logical_block_size":4096}"#,
        )));
    }

    #[test]
    fn json_of_090() {
        // autorewritten
        let img = changed("0.90", |sb| {
            for (at, n) in [
                (8, 90),
                (20, 0x0102_0304),
                (24, 1_700_000_000),
                (28, 5),
                (32, 960),
                (40, 3),
                (44, 127),
                (52, 0x0506_0708),
                (56, 0x090a_0b0c),
                (60, 0x0d0e_0f10),
                (128, 1_800_000_000),
                (256, 2),
                (260, 65536),
            ] {
                put32(sb, at, n);
            }
        });
        assert_eq!(
            json_of(img),
            concat!(
                r#"{"type":"linux_raid_member","usage":"raid","#,
                r#""uuid":"04030201-0807-0605-0c0b-0a09100f0e0d","#,
                r#""label":null,"version":"0.90","metadata":"0.90","#,
                r#""level":"raid5","raid_disks":3,"#,
                r#""component_size_bytes":983040,"md_minor":127,"#,
                r#""layout":2,"chunk_size":65536,"#,
                r#""mdadm_uuid":"01020304:05060708:090a0b0c:0d0e0f10","#,
                r#""creation_time":1700000000,"update_time":1800000000}"#,
            )
        );
    }

    /// ext-audit 011: sizes in sectors past 2^64 bytes are the most there
    /// is, and the member stays.
    #[test]
    fn sector_counts_past_u64() {
        // autorewritten
        let mut img = sample::v1(SIZE, 4096, "x", 1, 0, 0);
        put32(&mut img, 4096 + 88, u32::MAX);
        for at in [80, 128, 136] {
            put64(&mut img, 4096 + at, u64::MAX);
        }
        let json = json_of(img);
        for size in [
            r#""chunk_size":2199023255040,"#,
            r#""component_size_bytes":18446744073709551615,"#,
            r#""data_offset_bytes":18446744073709551615,"#,
            r#""data_size_bytes":18446744073709551615,"#,
            r#""super_offset_bytes":4096,"#,
        ] {
            assert!(json.contains(size), "{size} in {json}");
        }
    }

    #[test]
    fn device_roles() {
        // autorewritten
        // This device's number, how many the table has room for, its role.
        for (number, max_dev, role, text) in [
            (0, 2, 1, "active 1"),
            (0, 2, 0xffff, "spare"),
            (0, 2, 0xfffe, "faulty"),
            (0, 2, 0xfffd, "journal"),
            (0, 2, 0xfffc, "active 65532"),
            (1, 2, 5, "active 5"),
            (2, 2, 5, "unknown"),
            (200, 2, 1, "unknown"),
            (1919, 1920, 7, "active 7"),
            (1919, u32::MAX, 7, "active 7"),
            (1920, 1921, 7, "unknown"),
            (u32::MAX, u32::MAX, 7, "unknown"),
        ] {
            let mut img = sample::v1(SIZE, 0, "x", 0, 0, 0);
            put32(&mut img, 160, number);
            put32(&mut img, 220, max_dev);
            if number < MAX_DISKS {
                put(&mut img, 256 + 2 * number as usize, &u16::to_le_bytes(role));
            }
            let role = format!(r#""device_role":"{text}""#);
            assert!(
                json_of(img).contains(&role),
                "{number} of {max_dev}: {role}"
            );
        }
    }

    #[test]
    fn level_names() {
        // autorewritten
        for (level, name) in [
            (-1, "linear"),
            (-4, "multipath"),
            (-5, "faulty"),
            (0, "raid0"),
            (10, "raid10"),
            (-2, "raid-2"),
        ] {
            assert_eq!(level_name(level), name);
            for version in ["1.2", "0.90"] {
                let img = sample::disk(version, SECTORS, level, 1024);
                assert!(json_of(img).contains(&format!(r#""level":"{name}""#)));
            }
        }
    }

    // `member`.

    /// QA 25: until its array runs, a whole disk of a RAID1 whose data starts
    /// where the disk does shows the partitions that are inside.
    #[test]
    fn a_member_is_of_a_raid1_that_starts_where_the_disk_does() {
        // autorewritten
        for version in VERSIONS {
            let (array, level) = if version == "0.90" {
                let uuid = "30313233:00000000:00000000:00000000";
                (format!("md array, metadata 0.90, UUID {uuid}"), 28)
            } else {
                let uuid = "30313233:34353637:38393a3b:3c3d3e3f";
                let array = format!("md array host:0, metadata {version}, UUID {uuid}");
                (array, 72)
            };
            let m = member_of(&raid1(version)).unwrap();
            assert_eq!(m.array(), array);
            assert_eq!(m.updated, u64::from(sample::UPDATED));

            let raid5 = changed(version, |sb| put32(sb, level, 5));
            assert_eq!(member_of(&raid5), None, "{version}");
        }
        // The data of `disk`'s 1.2 member starts at sector 2048.
        let later = sample::disk("1.2", SECTORS, 1, 1024);
        assert_eq!(member_of(&later), None);
        // A 1.x time has its microseconds above 40 bits.
        let img = changed("1.0", |sb| put64(sb, 192, (7 << 40) | 5_000_000_000));
        assert_eq!(member_of(&img).unwrap().updated, 5_000_000_000);
    }

    /// The kernel doesn't take a superblock whose checksum is wrong.
    #[test]
    fn a_member_is_whole() {
        // autorewritten
        for (version, sum) in [("1.1", 216), ("1.2", 216), ("1.0", 216), ("0.90", 152)] {
            // Damage in what it says, or in its sum.
            for byte in [40, sum, sum + 1] {
                let mut bad = raid1(version);
                bad[place(version, SIZE) + byte] ^= 2;
                assert_eq!(member_of(&bad), None, "{version} {byte}");
            }
        }
        for (max_dev, whole) in [(1920, true), (1921, false)] {
            let img = changed("1.0", |sb| put32(sb, 220, max_dev));
            assert_eq!(member_of(&img).is_some(), whole, "{max_dev}");
        }
    }

    /// A 0.90 checksum is compared as 16 bits, its halves added up until
    /// nothing is carried.
    #[test]
    fn a_090_checksum_is_folded() {
        // autorewritten
        let at = place("0.90", SIZE);
        let others = le32(&raid1("0.90"), at + 152);
        for (sum, stored, whole) in [
            (0xf000_1234, 0xf000_1234, true),
            (0xf000_1234, 0x1234_f000, true),
            (0xf000_1234, 0x0001_0234, true),
            (0xf000_1234, 0x0234, false),
            (0xf000_1234, 0x0235, true),
            (0xffff_0001, 0x0001, true),
            (0xffff_0001, 0x0002, false),
            // The second sum carries too.
            (0xffff_ffff, 0xffff, true),
            (0xffff_ffff, 0, false),
        ] {
            // A word the kernel doesn't use makes the sum what is wanted.
            let mut img = changed("0.90", |sb| put32(sb, 1000, sum - others));
            assert_eq!(le32(&img, at + 152), sum);
            put32(&mut img, at + 152, stored);
            assert_eq!(member_of(&img).is_some(), whole, "{sum:x} {stored:x}");
        }
        // The kernel adds up in 64 bits, then the halves in 32, whose carry
        // is lost: these words come to 2^33 - 1, and the checksum is 0.
        let img = changed("0.90", |sb| {
            put32(sb, 1000, u32::MAX - others);
            put32(sb, 1004, u32::MAX);
            put32(sb, 1008, 1);
        });
        assert_eq!(le32(&img, at + 152), 0);
        assert!(member_of(&img).is_some());
    }

    /// The last partition's own 0.90 superblock is where the disk's is.
    #[test]
    fn a_partitions_own_superblock_is_not_the_disks() {
        // autorewritten
        // A partition that starts at sector 256 and ends with the disk has
        // its superblock 1664 sectors in.
        let to_the_end = (256, 1792);
        for (partition, component, disks) in [
            (to_the_end, 1024, false),
            (to_the_end, 1664, false),
            (to_the_end, 1666, true), // more than the partition has room for
            ((256, 1792 - 1), 1024, true),
            ((256 + 1, 1792 - 1), 1024, true),
            ((256, 1792 + 127), 1024, false),
            ((256, 1792 + 128), 1024, true),
            ((SECTORS as u32, 128), 0, true),
            ((1024, 912), 512, true), // where it would have a 1.0 one
        ] {
            let mut img = sample::disk("0.90", SECTORS, 1, component);
            let (start, sectors) = partition;
            for (slot, start, sectors) in [(0, 8, 8), (1, start, sectors), (2, 16, 8)] {
                mbr_entry(&mut img[..512], slot, 0, 0x83, start, sectors);
            }
            let found = member_of(&img).is_some();
            assert_eq!(found, disks, "{partition:?}, {component}");
        }
        // The same partition in sectors of 4096 bytes.
        let mut img = sample::disk("0.90", SECTORS, 1, 1024);
        mbr_entry(&mut img[..512], 0, 0, 0x83, 256 / 8, 1792 / 8);
        for (ss, disks) in [(512, true), (4096, false)] {
            assert_eq!(member(&MemSource(img.clone()), ss).is_some(), disks, "{ss}");
        }
        // With 1.x a superblock says itself that it is the disk's.
        let mut img = raid1("1.0");
        let whole = member_of(&img);
        mbr_entry(&mut img[..512], 0, 0, 0x83, 256, 1792);
        assert_eq!(member_of(&img), whole);
    }

    /// Of two superblocks, the one of the array that was made last.
    #[test]
    fn the_newest_array_counts() {
        // autorewritten
        /// The most microseconds that a 1.x time has room for, above its seconds.
        const MICROSECONDS: u64 = !0 << 40;
        let found = |made_090, made_10, change: &dyn Fn(&mut [u8])| {
            let mut both = changed("1.0", |sb| {
                put64(sb, 64, MICROSECONDS | made_10);
                change(sb);
            });
            let old = changed("0.90", |sb| put32(sb, 24, made_090));
            let at = place("0.90", SIZE);
            put(&mut both, at, &old[at..][..SB_SIZE]);
            member_of(&both).map(|m| m.version)
        };
        assert_eq!(found(1, 2, &|_| {}), Some("1.0"));
        assert_eq!(found(3, 2, &|_| {}), Some("0.90"));
        assert_eq!(found(2, 2, &|_| {}), Some("0.90"));
        assert_eq!(found(3, 1 << 32, &|_| {}), Some("1.0"));
        // One of another kind counts too, and then the disk has no such
        // array: here a RAID5, and one whose data starts at sector 8.
        let raid5 = |sb: &mut [u8]| put32(sb, 72, 5);
        let later = |sb: &mut [u8]| put64(sb, 128, 8);
        for other in [&raid5 as &dyn Fn(&mut [u8]), &later] {
            assert_eq!(found(1, 2, other), None);
            assert_eq!(found(3, 2, other), Some("0.90"));
        }
    }

    // `state` and `State::agree`.

    const GONE: u16 = 0xfffe;
    const SPARE: u16 = 0xffff;

    /// The state of device NUMBER of an array whose devices have these ROLES,
    /// told of EVENTS changes, after a CHANGE to its superblock.
    fn one(number: u32, events: u64, roles: &[u16], change: impl FnOnce(&mut [u8])) -> State {
        let mut img = sample::v1(1 << 16, 4096, "x", 1, 0, 0);
        put32(&mut img, 4096 + 160, number);
        sample::v1_of(&mut img, 4096, events, roles);
        change(&mut img[4096..]);
        state(&MemSource(img)).unwrap()
    }

    fn as_is(_: &mut [u8]) {}

    fn agree(all: &[State]) -> bool {
        State::agree(&all.iter().collect::<Vec<_>>())
    }

    /// The members of an array agree when it was stopped with all of them in
    /// it, and not once one of them missed something, or something was still
    /// to do.
    #[test]
    fn members_that_agree() {
        // autorewritten
        let first = || one(0, 4711, &[0, 1], as_is);
        assert_eq!(first().place(), Some(0));
        assert!(agree(&[first(), one(1, 4711, &[0, 1], as_is)]));
        for (what, second) in [
            ("stale", one(1, 17, &[0, 1], as_is)),
            ("stale by 2^32", one(1, 4711 + (1 << 32), &[0, 1], as_is)),
            ("ran alone too", one(1, 4711, &[GONE, 1], as_is)),
            ("in other places", one(1, 4711, &[1, 0], as_is)),
            ("a spare", one(1, 4711, &[0, SPARE], as_is)),
            ("of three", one(1, 4711, &[0, 1, 2], as_is)),
            (
                "to be resynced",
                one(1, 4711, &[0, 1], |sb| put64(sb, 208, 0)),
            ),
            (
                "resynced up to somewhere",
                one(1, 4711, &[0, 1], |sb| put64(sb, 208, u64::MAX - 1)),
            ),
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

    /// Rebuilt, reshaped, with bad blocks and so on (`BUSY`); not one with a
    /// bitmap (1), or with what came after (0x100: RAID0's layout).
    #[test]
    fn features_of_a_busy_member() {
        for bit in 0..32 {
            let alone = one(0, 9, &[0], |sb| put32(sb, 8, 1 << bit));
            assert_eq!(agree(&[alone]), !(1..=7).contains(&bit), "bit {bit}");
        }
    }

    #[test]
    fn places_by_role() {
        // autorewritten
        for (number, max_dev, role, place) in [
            (1, 2, 0xfeff, Some(0xfeff)),
            (1, 2, 0xff00, None),
            (1, 2, 0xfffd, None), // a journal
            (2, 2, 3, None),
            (1919, 1920, 3, Some(3)),
            (1920, 1921, 3, None),
            (1 << 16, 2, 3, None),
            (u32::MAX, u32::MAX, 3, None),
        ] {
            let one = one(number, 9, &[0], |sb| {
                put32(sb, 220, max_dev);
                if number < MAX_DISKS {
                    put(sb, 256 + 2 * number as usize, &u16::to_le_bytes(role));
                }
            });
            assert_eq!(one.place(), place, "{number} of {max_dev}: {role:x}");
        }
    }

    /// The same of a 0.90 member, whose devices have their state beside them.
    #[test]
    fn v090_members_that_agree() {
        // autorewritten
        const SYNC: u32 = 2 | 4;
        // Device I has the number I, the place 10 * I and the state STATES[I].
        let one = |me: u32, minor, flags, events, states: &[u32]| {
            let img = changed("0.90", |sb| {
                put32(sb, 8, minor);
                put32(sb, 132, flags);
                put64(sb, 156, events);
                for (i, state) in (0..).zip(states) {
                    let device = &mut sb[512 + 128 * i..];
                    put32(device, 0, i as u32);
                    put32(device, 12, 10 * i as u32);
                    put32(device, 16, *state);
                }
                let own = &mut sb[3968..];
                put32(own, 0, me);
                put32(own, 12, 10 * me);
                put32(own, 16, SYNC);
            });
            state(&MemSource(img)).unwrap()
        };
        let whole = |me| one(me, 90, 1, 8, &[SYNC; 2]);
        assert_eq!((whole(1).place(), whole(0).events), (Some(10), 8));
        assert!(agree(&[whole(0), whole(1)]));
        for (what, second) in [
            ("another flag", one(1, 90, 1 | 2, 8, &[SYNC; 2])),
            ("another state bit", one(1, 90, 1, 8, &[SYNC, SYNC | 16])),
        ] {
            assert!(agree(&[whole(0), second]), "{what}");
        }
        for (what, second) in [
            ("stale", one(1, 90, 1, 6, &[SYNC; 2])),
            ("stale by 2^32", one(1, 90, 1, 8 + (1 << 32), &[SYNC; 2])),
            ("not clean", one(1, 90, 0, 8, &[SYNC; 2])),
            ("not clean, another flag", one(1, 90, 2, 8, &[SYNC; 2])),
            ("reshaping", one(1, 91, 1, 8, &[SYNC; 2])),
            ("the other faulty", one(1, 90, 1, 8, &[1, SYNC])),
            (
                "the other faulty still",
                one(1, 90, 1, 8, &[SYNC | 1, SYNC]),
            ),
            ("the other removed", one(1, 90, 1, 8, &[SYNC | 8, SYNC])),
            ("not in sync", one(1, 90, 1, 8, &[SYNC, 2])),
            ("not active", one(1, 90, 1, 8, &[SYNC, 4])),
            ("the same member", whole(0)),
        ] {
            assert!(!agree(&[whole(0), second]), "{what}");
        }
        // The table has 27 devices; what comes after is this one's again.
        for (me, place) in [(26, Some(260)), (27, None)] {
            assert_eq!(one(me, 90, 1, 8, &[SYNC; 27]).place(), place);
        }
    }
}
