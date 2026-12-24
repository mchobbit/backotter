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
use crate::parttable::Table;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

const MAGIC: u32 = 0xa92b_4efc;
/// What the kernel and mdadm read of a member's superblock, whole or not at
/// all: a 1.x one's roles end here at the latest, a 0.90 one is this long.
const SB_SIZE: usize = 4096;
/// The most devices an array has: the roles a 1.x superblock has room for.
pub const MAX_DISKS: u32 = 1920;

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
    let (version, b) = superblock(src)?;
    Some(match version {
        "0.90" => v090(&b),
        _ => v1(&b, version),
    })
}

/// The member's superblock, and its version.
fn superblock(src: &dyn ByteSource) -> Option<(&'static str, Vec<u8>)> {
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
                return Some((version, b));
            }
            continue;
        }
        // A 1.x superblock records its own offset (in sectors); one found
        // at the wrong place is a stale copy or another format's data (an
        // offset past 2^64 bytes too: it can't wrap round to this one).
        if le32(&b, 4) != 1 || le64(&b, 144).checked_mul(512) != Some(off) {
            continue;
        }
        return Some((version, b));
    }
    None
}

/// What the md superblock of a whole disk says of its array, a RAID1 whose
/// data starts where the disk does, and of the disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    version: &'static str,
    /// As mdadm writes it.
    pub uuid: String,
    /// "homehost:name"; one of metadata 0.90 has none.
    name: Option<String>,
    level: u32,
    pub events: u64,
    created: u64,
    /// When it was last written, in seconds since 1970.
    pub updated: u64,
    /// The disk's number, by which the superblocks name the array's disks.
    pub number: u32,
    /// The numbers of the disks the array last ran on, not a spare, or one
    /// that failed or was away, with their places in it.
    pub ran_on: BTreeMap<u32, u32>,
    /// Whether the disk is still being rebuilt.  (With metadata 0.90 it is a
    /// spare until that is done.)
    pub rebuilding: bool,
    /// How far a sync has come, which copies the array's first disk to the
    /// others: `u64::MAX` when none is left to do.  0 says no more than that
    /// the array was being written to.
    pub synced: u64,
    /// Whether it lists bad blocks, to which a write failed.
    bad_blocks: bool,
    /// Where the array's data is on the disk.
    data: Range<u64>,
}

/// The md superblock of SRC, a whole disk with sectors of SS bytes and the
/// partition TABLE, if it is such an array's.  None for one whose checksum is
/// wrong, which the kernel doesn't take, and for the last partition's own,
/// which with metadata 0.90 is where the disk's would be, but for no more than
/// that has room for.  Of several, the newest array's, as mdadm takes it.
pub fn member(src: &dyn ByteSource, ss: u64, table: Option<&Table>) -> Option<Member> {
    let parts = table.map(Table::extents).unwrap_or_default();
    (locations(src.size()).into_iter())
        .filter_map(|(version, at)| {
            let b = src.read_exact_at(at, SB_SIZE)?;
            if le32(&b, 0) != MAGIC {
                return None;
            }
            if version != "0.90" {
                let own = le32(&b, 4) == 1 && le64(&b, 144).checked_mul(512) == Some(at);
                let whole = crate::mdsb::csum(&b) == Some(le32(&b, crate::mdsb::CSUM));
                return (own && whole).then(|| Member::v1(&b, version));
            }
            let last = |(_, start, n): &(u32, u64, u64)| {
                let at = at.checked_sub(start.saturating_mul(ss));
                let places = locations(n.saturating_mul(ss));
                let own = |o: u64| Some(o) == at && size_090(&b) <= o;
                places.iter().any(|(v, o)| *v == version && own(*o))
            };
            let own = le32(&b, 4) == 0 && !parts.iter().any(last);
            (own && whole_090(&b)).then(|| Member::v090(&b))
        })
        .max_by_key(|m| m.created)
        .filter(|m| m.level == 1 && m.data.start == 0)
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
    fn v1(b: &[u8], version: &'static str) -> Self {
        let sectors = |o: usize| le64(b, o).saturating_mul(512);
        let start = sectors(128);
        let roles = b.get(256..).unwrap_or_default().chunks_exact(2);
        Self {
            version,
            uuid: mdadm_uuid(sub(b, 16, 16)),
            name: crate::bytes::label(sub(b, 32, 32)),
            level: le32(b, 72),
            events: le64(b, 200),
            created: le64(b, 64) & 0xff_ffff_ffff,
            updated: le64(b, 192) & 0xff_ffff_ffff,
            number: le32(b, 160),
            // (From 0xff00 on: a journal, one that failed, a spare.)
            ran_on: (0..le32(b, 220))
                .zip(roles.map(|role| u32::from(le16(role, 0))))
                .filter(|(_, role)| *role < 0xff00)
                .collect(),
            // (The feature bits for these.)
            rebuilding: le32(b, 8) & 2 != 0,
            synced: le64(b, 208),
            bad_blocks: le32(b, 8) & 8 != 0,
            data: start..start.saturating_add(sectors(80)),
        }
    }

    fn v090(b: &[u8]) -> Self {
        Self {
            version: "0.90",
            uuid: uuid_090(b),
            name: None,
            level: le32(b, 28),
            events: le64(b, 156),
            created: u64::from(le32(b, 24)),
            updated: u64::from(le32(b, 128)),
            number: le32(b, 3968),
            // Active and in sync, and not failed or removed.
            ran_on: sub(b, 512, 27 * 128)
                .chunks_exact(128)
                .filter(|d| le32(d, 16) & 0xf == 6)
                .map(|d| (le32(d, 0), le32(d, 12)))
                .collect(),
            rebuilding: false,
            synced: match le32(b, 132) & 1 {
                1 => u64::MAX,
                _ => u64::from(le32(b, 172)),
            },
            bad_blocks: false,
            data: 0..size_090(b),
        }
    }

    /// Whether the array ran on the disk, so it is no spare.
    pub fn active(&self) -> bool {
        self.ran_on.contains_key(&self.number)
    }

    /// What the disk is to its array, if that isn't one with all of it.
    pub fn lacks(&self) -> Option<&'static str> {
        let first = self.ran_on.get(&self.number) == self.ran_on.values().min();
        if !self.active() {
            return Some(match self.version {
                "0.90" => "a spare or an unfinished copy",
                _ => "a spare",
            });
        }
        if self.rebuilding || (!first && (1..u64::MAX).contains(&self.synced)) {
            return Some("an unfinished copy");
        }
        self.bad_blocks.then_some("a disk with bad blocks")
    }

    /// Whether the array went on without D's disk, by what this one says.
    pub fn outlived(&self, d: &Self) -> bool {
        self.events > d.events && !self.ran_on.contains_key(&d.number)
    }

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

    /// Whether TABLE, at the start of a disk of SIZE bytes with sectors of
    /// SS, can be the array's: that has room for the partitions (one of an MBR
    /// only has to start in it: the kernel cuts it short there), and a GPT
    /// wasn't written for the whole disk.
    pub fn can_have(&self, table: &Table, size: u64, ss: u64) -> bool {
        let mbr = matches!(table, Table::Mbr(_));
        let ends = (table.extents().into_iter())
            .map(|(_, start, n)| start.saturating_add(if mbr { 1 } else { n }))
            .map(|end| end.saturating_mul(ss))
            .max();
        let whole = matches!(table, Table::Gpt { gpt, .. }
            if gpt.backup_lba.checked_add(1) == size.checked_div(ss));
        ends.unwrap_or(0) <= self.data.end && !whole
    }
}

/// The feature bits of a member that is rebuilt up to somewhere, reshaped,
/// has bad blocks, replaces another or gets another data offset.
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
    if version == "0.90" {
        // Each device: number, major, minor, place, state (faulty 1, active
        // 2, in sync 4, removed 8).  This one's is there again at the end.
        let device = |at: usize| {
            (
                le32(&b, at) as usize,
                le32(&b, at + 12) as usize,
                le32(&b, at + 16),
            )
        };
        let place = |n: usize| {
            let (_, place, state) = device(512 + 128 * n);
            (state & 15 == 6).then_some(place)
        };
        return Some(State {
            events: le64(&b, 156),
            // (A minor version of 91: it is being reshaped.)
            clean: le32(&b, 132) & 1 != 0 && le32(&b, 8) == 90,
            number: device(3968).0,
            places: (0..27).map(place).collect(),
        });
    }
    let place = |n: usize| Some(le16(&b, 256 + 2 * n).into()).filter(|x| *x < 0xff00);
    Some(State {
        events: le64(&b, 200),
        clean: le64(&b, 208) == u64::MAX && le32(&b, 8) & BUSY == 0,
        number: le32(&b, 160) as usize,
        places: (0..le32(&b, 220).min(1920) as usize).map(place).collect(),
    })
}

impl State {
    /// Its place in the array, by its own superblock.
    pub(crate) fn place(&self) -> Option<usize> {
        self.places.get(self.number).copied().flatten()
    }

    /// Whether ALL, an array's members, hold the same as it: none missed
    /// what was written to the others, and each has all of them, and nobody
    /// else, in their places.
    pub(crate) fn agree(all: &[&State]) -> bool {
        let Some(one) = all.first() else { return false };
        let numbers: BTreeSet<usize> = all.iter().map(|m| m.number).collect();
        let in_place = all.iter().filter(|m| m.place().is_some()).count();
        numbers.len() == all.len()
            && all.iter().all(|m| {
                let there = m.places.iter().flatten().count();
                let place = |n: usize| m.places.get(n).copied().flatten();
                m.clean
                    && m.events == one.events
                    && there == in_place
                    && all.iter().all(|x| place(x.number) == x.place())
            })
    }
}

fn v1(b: &[u8], version: &str) -> Content {
    let level = le32(b, 72) as i32;
    let dev_number = le32(b, 160);
    let max_dev = le32(b, 220);
    let role = if dev_number < max_dev.min(MAX_DISKS) {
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
    /// `component` sectors of each disk, the first of two.
    #[allow(
        clippy::arithmetic_side_effects,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    pub fn disk(version: &str, sectors: usize, level: i32, component: u64) -> Vec<u8> {
        let size = sectors * 512;
        let off = place(version, size);
        let mut img = if version == "0.90" {
            let mut img = vec![0u8; size];
            for (i, v) in [
                (0, super::MAGIC),
                (20, 0x3031_3233),
                (28, level as u32),
                (32, (component / 2) as u32),
            ] {
                img[off + i..][..4].copy_from_slice(&v.to_le_bytes());
            }
            img
        } else {
            let mut img = v1(size, off, "host:0", level, 0, 0);
            img[off + 80..][..8].copy_from_slice(&component.to_le_bytes());
            if version == "1.0" {
                img[off + 128..][..8].fill(0);
            }
            img
        };
        mark(&mut img, version, 0, &[0, 1], 40, UPDATED);
        img
    }

    #[allow(clippy::cast_possible_truncation)]
    fn place(version: &str, size: usize) -> usize {
        let places = super::locations(size as u64);
        let own = places.iter().find(|l| l.0 == version);
        own.map_or(0, |l| l.1 as usize)
    }

    /// Makes `disk`'s superblock the one of the array's device `number`,
    /// each device having its place in the array of `roles` (0xffff: a
    /// spare), as it was after `events` updates, the last at `updated`.
    #[allow(clippy::arithmetic_side_effects, clippy::cast_possible_truncation)]
    pub fn mark(
        img: &mut [u8],
        version: &str,
        number: u32,
        roles: &[u16],
        events: u64,
        updated: u32,
    ) {
        let off = place(version, img.len());
        edit(img, version, |sb| {
            if version == "0.90" {
                sb[128..132].copy_from_slice(&updated.to_le_bytes());
                sb[132] = 1; // no sync is left to do
                sb[156..164].copy_from_slice(&events.to_le_bytes());
                sb[512..].fill(0);
                for (i, role) in roles.iter().enumerate() {
                    let on = *role < 0xff00;
                    let state = if on { 6u32 } else { 0 }; // active, in sync
                    let place = if on { u32::from(*role) } else { i as u32 };
                    for (at, v) in [(0, i as u32), (12, place), (16, state)] {
                        sb[512 + 128 * i + at..][..4].copy_from_slice(&v.to_le_bytes());
                    }
                }
                sb.copy_within(
                    512 + 128 * number as usize..640 + 128 * number as usize,
                    3968,
                );
                return;
            }
            sb[144..152].copy_from_slice(&(off as u64 / 512).to_le_bytes());
            sb[160..164].copy_from_slice(&number.to_le_bytes());
            sb[192..200].copy_from_slice(&u64::from(updated).to_le_bytes());
            sb[208..216].fill(0xff); // no sync is left to do
            sb[200..208].copy_from_slice(&events.to_le_bytes());
            sb[220..224].copy_from_slice(&(roles.len() as u32).to_le_bytes());
            for (i, role) in roles.iter().enumerate() {
                sb[256 + 2 * i..][..2].copy_from_slice(&role.to_le_bytes());
            }
        });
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

    /// QA 25: until its array runs, a whole disk of a RAID1 with metadata
    /// 1.0 or 0.90 shows the array's partitions, as an ordinary disk that an
    /// older array left its superblock on shows its own.
    #[test]
    fn whose_the_partitions_on_a_member_are() {
        use crate::parttable::build::{GptSpec, mbr_entry, write_gpt};
        use crate::parttable::read_table;
        const N: usize = 16384;
        // A GPT made for a device of LEN sectors.
        let gpt = |mut img: Vec<u8>, len: usize| {
            let spec = GptSpec {
                disk_guid: "cafe0000-0000-4000-8000-0000000000d0",
                parts: vec![(
                    "0fc63daf-8483-4772-8e79-3d69d8477de4",
                    "cafe0000-0000-4000-8000-000000000001",
                    2048,
                    4095,
                    0,
                    "root",
                )],
            };
            write_gpt(&mut img[..len * 512], 512, &spec);
            img
        };
        // An MBR with a partition of N sectors from 2048.
        let mbr = |mut img: Vec<u8>, n: u32| {
            mbr_entry(&mut img[..512], 0, 0x80, 0x83, 2048, n);
            img
        };
        let read = |img: Vec<u8>| {
            let src = MemSource(img);
            let table = read_table(&src, 512).unwrap();
            let md = member(&src, 512, Some(&table));
            md.map(|m| (m.can_have(&table, src.size(), 512), m))
        };
        let of = |img: Vec<u8>| read(img).map(|r| r.0);
        let raid1 = |v: &str| sample::disk(v, N, 1, 16128);
        for v in ["1.0", "0.90"] {
            // Made inside the array.
            assert_eq!(of(gpt(raid1(v), 16128)), Some(true), "{v}");
            assert_eq!(of(mbr(raid1(v), 14080)), Some(true), "{v}");
            // Past its end, where the kernel cuts it short on the array, but
            // makes none there.
            let mut past = mbr(raid1(v), 14336);
            assert_eq!(of(past.clone()), Some(true), "{v}");
            mbr_entry(&mut past[..512], 1, 0, 0x83, 16128, 64);
            assert_eq!(of(past), Some(false), "{v}");
        }
        // The disk's own GPT (over a 1.0 superblock it leaves nothing).
        assert_eq!(of(gpt(raid1("0.90"), N)), Some(false));
        assert_eq!(of(gpt(raid1("1.0"), N)), None);
        // The last partition's own 0.90 superblock is where the disk's is.
        let last = mbr(sample::disk("0.90", N, 1, 14208), 14336);
        assert_eq!(of(last), None);
        // Data that starts further in, and another level.
        assert_eq!(of(mbr(raid1("1.2"), 4096)), None);
        for v in ["1.0", "0.90"] {
            assert_eq!(of(mbr(sample::disk(v, N, 5, 16128), 4096)), None);
        }
        assert_eq!(of(mbr(vec![0u8; N * 512], 4096)), None);
        // A superblock that isn't whole: in what it says, or in its sum.
        for (v, at) in [("1.0", N - 16), ("0.90", N - 128)] {
            for byte in [40, if v == "1.0" { 217 } else { 153 }] {
                let mut bad = mbr(raid1(v), 4096);
                bad[at * 512 + byte] ^= 2;
                assert_eq!(of(bad), None, "{v} {byte}");
            }
        }
        // Of two superblocks, the one of the array that was made last.
        for (made, last) in [(1, "1.0"), (3, "0.90")] {
            let mut both = mbr(raid1("1.0"), 4096);
            let at = (N - 128) * 512;
            both[at..][..4096].copy_from_slice(&raid1("0.90")[at..][..4096]);
            sample::edit(&mut both, "0.90", |sb| {
                sb[24..28].copy_from_slice(&[made, 0, 0, 0]);
            });
            sample::edit(&mut both, "1.0", |sb| {
                sb[64..68].copy_from_slice(&[2, 0, 0, 0]);
            });
            assert_eq!(read(both).unwrap().1.version, last);
        }
    }

    /// What the superblocks say of the array's disks.
    #[test]
    fn a_member_says_which_disks_its_array_ran_on() {
        let of = |v: &str, number: u32, change: &dyn Fn(&mut [u8])| {
            let mut img = sample::disk(v, 16384, 1, 16128);
            let roles = &[0, 0xffff, 1, 0xfffe];
            sample::mark(&mut img, v, number, roles, 40, sample::UPDATED);
            sample::edit(&mut img, v, |sb| change(sb));
            member(&MemSource(img), 512, None).unwrap()
        };
        for v in ["1.0", "0.90"] {
            let m = of(v, 2, &|_| ());
            assert_eq!((m.number, m.events), (2, 40), "{v}");
            assert_eq!(m.updated, u64::from(sample::UPDATED), "{v}");
            assert_eq!(m.ran_on, BTreeMap::from([(0, 0), (2, 1)]), "{v}");
            assert!(m.active() && m.lacks().is_none(), "{v}");
            let spare = of(v, 1, &|_| ());
            let is = match v {
                "1.0" => "a spare",
                _ => "a spare or an unfinished copy",
            };
            assert!(!spare.active() && spare.lacks() == Some(is), "{v}");
            // A sync from the first disk that isn't done; and none, but for
            // what was being written.
            let sync = |to: u8| {
                move |sb: &mut [u8]| {
                    if v == "1.0" {
                        sb[208..216].copy_from_slice(&[0, 0, to, 0, 0, 0, 0, 0]);
                    } else {
                        (sb[132], sb[174]) = (0, to);
                    }
                }
            };
            for (no, to, lacks) in [
                (0, 1, None),
                (2, 1, Some("an unfinished copy")),
                (2, 0, None),
            ] {
                assert_eq!(of(v, no, &sync(to)).lacks(), lacks, "{v}: {no}, {to}");
            }
        }
        let bits = |bits: u8| of("1.0", 0, &|sb| sb[8] |= bits);
        assert_eq!(bits(8).lacks(), Some("a disk with bad blocks"));
        let rebuilt = bits(2 | 8);
        assert!(rebuilt.active() && rebuilt.lacks() == Some("an unfinished copy"));
        let uuid = "30313233:34353637:38393a3b:3c3d3e3f";
        let says = format!("md array host:0, metadata 1.0, UUID {uuid}");
        assert_eq!(rebuilt.array(), says);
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
