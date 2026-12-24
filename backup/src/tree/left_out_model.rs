//! QA 22's rule by a model.  A seed makes a machine, and each thing on it has
//! a number of its own.  Setup leaves out all it asks about; then something
//! happens to the disks, and a restore onto them is planned.  By the numbers
//! alone the model knows what each place holds and what the backup has, and
//! so what the plan has to ask about: all else that a target holds, when it
//! is a disk on which something was left out.  The dump, setup's questions,
//! the kept layout and the plan are the real ones.

use super::left_out_table::{
    LINEAR, MIB, MIRROR, ROOM, ZFS_GET, ZFS_LIST, alone, bcache, boot_sector, device, devno, ext4,
    half, hfsplus, hole, luks, mapping, mirror, ntfs, parted, physical, pool, put, write,
};
use super::stored::{of_run, stored};
use super::{Setup, blank, plan, plan_restorable, plan_run, uncovered};
use crate::config::tests::minimal;
use crate::config::{Config, LeftOut};
use crate::special;
use bko_holt::fatfs::testimg::{dir, fat16, file};
use bko_holt::json::Value;
use bko_holt::load::commands::Cmd;
use bko_holt::load::layout::Layout;
use bko_holt::load::plan::Planned;
use bko_holt::load::{self, Parsed, Stage, parse_args};
use bko_holt::parttable::build::{GptSpec, mbr_entry, write_gpt};
use bko_holt::probe::{geli, misc};
use bko_holt::sys::{FakeRunner, Sys};
use bko_holt::testutil::Tree;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::os::unix::fs::FileExt;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The seeds of every run of the tests: together they notice each condition of
/// load's rule that no other test does.
const SEEDS: [u64; 11] = [2, 4, 5, 7, 8, 9, 12, 30, 103, 315, 379];

/// Choices, the same for the same seed.
struct Random(u64);

impl Random {
    fn new(seed: u64) -> Self {
        let mut r = Self(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        (0..5).for_each(|_| _ = r.below(2));
        r
    }

    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from((self.0 >> 11) % n as u64).unwrap()
    }

    fn yes(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    fn pick<T: Copy>(&mut self, xs: &[T]) -> T {
        xs[self.below(xs.len())]
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Ext4,
    Ntfs,
    HfsPlus,
    Fat,
    EmptyFat,
    Swap,
    /// Swap that crypttab opens with a new random key at each boot.
    RandomSwap,
    Zeros,
    Geli,
    Verity,
    Bcache,
    /// A closed container.
    Luks,
    BitLocker,
    /// A member of an array that isn't there.
    Member,
    /// A pool that isn't imported.
    Pool,
    Destroyed,
    /// A volume group that isn't open: its one volume linear, a mirror, or
    /// none at all.
    Linear,
    Mirrored,
    Bare,
    /// A disk's image.
    Image,
    /// A btrfs of one device (a stale one alone).
    Btrfs,
}

impl Kind {
    const ALL: [Self; 20] = [
        Self::Ext4,
        Self::Ntfs,
        Self::HfsPlus,
        Self::Fat,
        Self::EmptyFat,
        Self::Swap,
        Self::RandomSwap,
        Self::Zeros,
        Self::Geli,
        Self::Verity,
        Self::Bcache,
        Self::Luks,
        Self::BitLocker,
        Self::Member,
        Self::Pool,
        Self::Destroyed,
        Self::Linear,
        Self::Mirrored,
        Self::Bare,
        Self::Image,
    ];

    /// Nothing is lost with it.
    fn empty(self) -> bool {
        matches!(self, Self::EmptyFat | Self::Swap | Self::Zeros)
    }

    /// It says nothing that tells it from another of its kind.
    fn nameless(self) -> bool {
        matches!(
            self,
            Self::HfsPlus | Self::RandomSwap | Self::Geli | Self::Image
        )
    }

    /// bko-holt recognises nothing there, or nothing is lost with it.
    fn vague(self) -> bool {
        self.empty() || matches!(self, Self::HfsPlus | Self::RandomSwap | Self::Image)
    }

    /// The plan may only note that it comes back empty.
    fn closed(self) -> bool {
        matches!(self, Self::Luks | Self::BitLocker)
    }

    /// Something of number ID.
    fn image(self, id: u32) -> Vec<u8> {
        let with = |mut img: Vec<u8>, at: usize, x: &[u8]| {
            put(&mut img, at, x);
            img
        };
        let group = |volumes: &[(&str, &str, &str)]| {
            physical(&format!("g{id}"), &six(id), &six(id + 500), volumes)
        };
        match self {
            Self::Ext4 => with(ext4(1), 1024 + 104, &bytes(id)),
            Self::Ntfs => with(ntfs(), 0x48, &(0xaa << 56 | u64::from(id)).to_le_bytes()),
            Self::HfsPlus => {
                let mut img = with(hfsplus(), 1100, &id.to_le_bytes());
                img.resize(0x18000, 0);
                with(img, 0x17000, b"its catalog")
            }
            Self::Fat => {
                let docs = dir("DOCS", vec![file("a.txt", "a")]);
                fat16(12288, id, "STICK", &[docs])
            }
            Self::EmptyFat => fat16(12288, id, "EMPTY", &[]),
            Self::Swap => with(misc::sample::swap(256, "swp"), 1036, &bytes(id)),
            Self::RandomSwap => vec![0xa5; 8192],
            Self::Zeros => Vec::new(),
            // (Its label is at its end.)
            Self::Geli => with(geli::sample::guest(ROOM), 4096, &[0xa5; 4096]),
            Self::Verity => with(misc::sample::verity_hash(), 16, &bytes(id)),
            Self::Bcache => with(bcache(), 4096 + 40, &bytes(id)),
            Self::Luks => luks(&uuid(id)),
            Self::BitLocker => {
                let mut img = with(boot_sector(*b"-FVE-FS-"), 176, &8192_u64.to_le_bytes());
                img.resize(8192 + 96, 0);
                with(with(img, 8192, b"-FVE-FS-"), 8192 + 80, &bytes(id))
            }
            Self::Member => half(bytes(id), 0, 4096),
            Self::Pool => pool(&format!("p{id}"), guid(id), 1),
            Self::Destroyed => pool(&format!("p{id}"), guid(id), 2),
            Self::Linear => group(&[("root", &six(id), LINEAR)]),
            Self::Mirrored => group(&[("root", &six(id), MIRROR)]),
            Self::Bare => group(&[]),
            Self::Image => parted(9, &[])[..MIB].to_vec(),
            Self::Btrfs => btrfs(id, 1, 1),
        }
    }
}

fn bytes(id: u32) -> [u8; 16] {
    (0x5555 << 64 | u128::from(id)).to_be_bytes()
}

fn uuid(id: u32) -> String {
    format!("{id:08x}-5555-4555-8555-555555555555")
}

fn guid(id: u32) -> u64 {
    5000 + u64::from(id)
}

/// The first six characters of LVM's IDs.
fn six(id: u32) -> String {
    format!("H{id:05}")
}

/// The device in the place DEVICE of a btrfs of COUNT.
fn btrfs(id: u32, count: u64, device: u64) -> Vec<u8> {
    let mut img = vec![0u8; 0x11000];
    for (at, x) in [
        (0x48, 9),
        (0x70, 1 << 30),
        (0x78, 5 << 20),
        (0x88, count),
        (0xb4, 3),
        (0xbc, 0x361),
        (0xc9, device),
    ] {
        put(&mut img, 0x10000 + at, &u64::to_le_bytes(x));
    }
    for (at, x) in [(0x90, 4096), (0x94, 16384), (0x9c, 4096)] {
        put(&mut img, 0x10000 + at, &u32::to_le_bytes(x));
    }
    put(&mut img, 0x10020, &bytes(id));
    put(&mut img, 0x10040, b"_BHRfS_M");
    put(&mut img, 0x1010b, &device.to_le_bytes());
    img
}

/// What the system does with a file system.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Use {
    Not,
    /// It is mounted, so it is in the backup.
    Mounted,
    /// fstab has it with this option, and it isn't mounted.
    Fstab(&'static str),
}

/// A dataset of an imported pool.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Set {
    /// In the backup.
    Mounted,
    /// `canmount=noauto`: setup asks about it.
    Noauto,
    /// `mountpoint=legacy`, with a file: every run says so.
    Legacy,
    /// The same, with as much in it as one without files may have.
    Small,
}

/// What a place holds, by its number.
#[derive(Clone, Debug)]
enum Thing {
    One(u32, Kind, Use),
    /// An open LUKS container.
    Open(u32, Box<Thing>),
    /// The physical volume PV of an open group.
    Group {
        id: u32,
        pv: u32,
        volumes: Vec<(u32, Thing)>,
    },
    /// The device of an imported pool.
    Pool {
        id: u32,
        sets: Vec<Set>,
        volume: Option<Box<Thing>>,
    },
    /// A half of the machine's mirror, or one it no longer has (`OLD`).
    Half {
        id: u32,
        role: u16,
    },
    /// One of the two devices of a btrfs.
    Btrfs {
        id: u32,
        device: u64,
    },
}

/// The role of a member that isn't in the mirror any more.
const OLD: u16 = 2;

impl Thing {
    fn id(&self) -> u32 {
        match self {
            Self::One(id, ..)
            | Self::Open(id, _)
            | Self::Group { id, .. }
            | Self::Pool { id, .. }
            | Self::Half { id, .. }
            | Self::Btrfs { id, .. } => *id,
        }
    }

    fn is(&self, what: fn(Kind) -> bool) -> bool {
        matches!(self, Self::One(_, kind, _) if what(*kind))
    }

    /// Whether it may be on several devices, each of which says of what.
    fn several(&self) -> bool {
        let member = |k| {
            use Kind::{Bare, Destroyed, Linear, Member, Mirrored, Pool};
            matches!(k, Bare | Destroyed | Linear | Member | Mirrored | Pool)
        };
        !matches!(self, Self::One(..) | Self::Open(..)) || self.is(member)
    }
}

/// SECTORS of a disk, from START, that hold something: its partition NUMBER,
/// or, with 0, all of it.
#[derive(Clone, Debug)]
struct Slot {
    number: u32,
    start: u32,
    sectors: u32,
    holds: Thing,
    /// A file system made since, which left what was there its signature.
    over: Option<u32>,
}

impl Slot {
    /// Its name on disk DISK.
    fn dev(&self, disk: &str) -> String {
        match self.number {
            0 => disk.to_string(),
            n => format!("{disk}{n}"),
        }
    }

    fn has(&self, start: u32) -> bool {
        (self.start..self.start + self.sectors).contains(&start)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Table {
    gpt: bool,
    /// An MBR's may be 0: it has none.
    id: u32,
    /// An MBR whose first partition is an extended one, from before the first
    /// place to the end: all that the disk holds is in that.  Or a GPT made
    /// over one.
    extended: bool,
}

#[derive(Clone, Debug)]
struct Disk {
    serial: Option<String>,
    size: usize,
    /// Its sectors have as many times 512 bytes; everything here counts in
    /// 512.
    unit: u32,
    table: Option<Table>,
    slots: Vec<Slot>,
    /// What is where no partition begins any more.
    remains: Vec<Slot>,
    /// The table it had, when that is gone: zeroed, or only its signatures,
    /// as by wipefs.
    lost: Option<(Table, bool)>,
    /// An old signature of the whole disk.
    stale: Option<(u32, Kind)>,
    /// The system that was backed up showed none of its partitions.
    hidden: bool,
}

const FIRST: u32 = 2048;
const SECTORS: u32 = 16384;
/// What is before a logical partition for its own table.
const GAP: u32 = 64;

impl Disk {
    /// Whether its partitions are logical ones.
    fn logical(&self) -> bool {
        self.table.is_some_and(|t| t.extended && !t.gpt)
    }

    /// The old signature of all of it, if that is still there: that of LUKS
    /// goes with an MBR.
    fn old(&self) -> Option<(u32, Kind)> {
        let zeros = matches!(self.lost, Some((_, false)));
        self.stale.filter(|(_, k)| !zeros || *k != Kind::Luks)
    }

    /// Its partitions.
    fn parts(&self) -> impl Iterator<Item = &Slot> {
        self.slots.iter().filter(|s| s.number > 0)
    }

    /// Whether the system that was backed up knew of what is on SLOT.
    fn shows(&self, slot: &Slot) -> bool {
        slot.number == 0 || !self.hidden
    }

    /// Whether something is on all of it.  A table that it has with that is
    /// an old one: an MBR, or what is left of a GPT, the copy at the end.
    fn whole(&self) -> bool {
        self.slots.iter().any(|s| s.number == 0)
    }

    /// THING after what is there.
    fn add(&mut self, thing: Thing, sectors: u32) {
        let last = self.parts().last();
        let number = self.parts().map(|s| s.number).max();
        let (none, gap) = if self.logical() { (4, GAP) } else { (0, 0) };
        self.slots.push(Slot {
            number: number.unwrap_or(none) + 1,
            start: last.map_or(FIRST, |s| s.start + s.sectors + gap),
            sectors,
            holds: thing,
            over: None,
        });
    }

    /// THING on all of it.
    fn fill(&mut self, thing: Thing) {
        (self.table, self.lost) = (None, None);
        self.slots.clear();
        self.cover(thing);
    }

    /// THING on all of it, over its table and what is on its partitions.
    fn cover(&mut self, thing: Thing) {
        self.slots.retain(|s| s.number > 0);
        let whole = Slot {
            number: 0,
            start: 0,
            sectors: u32::try_from(self.size / 512).unwrap(),
            holds: thing,
            over: None,
        };
        self.slots.insert(0, whole);
        self.stale = None;
    }

    /// All it holds, each with what the plan calls the place on disk NAME,
    /// and what it calls something new there.
    fn places(&self, name: &str) -> Vec<(&Slot, String, String)> {
        // (A blank partition covers nothing.)
        let blank = |x: &Slot| x.holds.is(|k| k == Kind::Zeros);
        let covers = |x: &Slot, at: u32| x.start == at || x.has(at) && !blank(x);
        let covered = |s: &Slot| self.parts().any(|x| covers(x, s.start));
        let slots = self.slots.iter().map(|s| {
            let path = format!("/dev/{}", s.dev(name));
            (s, path.clone(), path)
        });
        let remains = self.remains.iter().filter(|s| !covered(s)).map(|s| {
            let at = s.start / self.unit;
            (
                s,
                format!("sector {at} of /dev/{name}"),
                format!("/dev/{name}:{at}"),
            )
        });
        slots.chain(remains).collect()
    }

    /// It as block device NAME of T, its partitions too when SHOWN.
    fn show(&self, m: &Machine, t: &Tree, name: &str, shown: bool) {
        // (The kernel wants the first copy of a GPT.)
        let shown = shown && !(self.whole() && self.table.is_some_and(|t| t.gpt));
        let sys = format!("/sys/block/{name}");
        t.disk(name, &devno(name), &[], 512 * self.unit)
            .file(&format!("{sys}/size"), format!("{}\n", self.size / 512));
        if let Some(serial) = &self.serial {
            t.file(&format!("{sys}/serial"), format!("{serial}\n"));
        }
        let f = hole(t, name, self.size as u64);
        let end = self.size - ROOM;
        match self.stale {
            // (The labels at its end.)
            Some((id, kind @ Kind::Pool)) => {
                write(
                    &f,
                    (end + ROOM - MIB / 2) as u64,
                    &kind.image(id)[ROOM - MIB / 2..],
                );
            }
            Some((id, Kind::Member)) => {
                let at = ((ROOM / 512 - 16) & !7) * 512;
                let mut img = half(bytes(id), 0, at);
                // (It says itself where it is.)
                put(&mut img, at + 144, &((end + at) as u64 / 512).to_le_bytes());
                write(&f, (end + at) as u64, &img[at..at + 4096]);
            }
            Some((id, kind)) => write(&f, 0, &kind.image(id)),
            None => {}
        }
        for s in &self.remains {
            let next = self.slots.iter().map(|x| x.start).filter(|&x| x > s.start);
            let room = next.min().map_or(ROOM, |x| (x - s.start) as usize * 512);
            let img = m.image(s);
            write(&f, u64::from(s.start) * 512, &img[..img.len().min(room)]);
        }
        for s in &self.slots {
            let img = m.image(s);
            // (What is behind a blank one's first bytes stays.)
            if s.number == 0 || !s.holds.is(|k| k == Kind::Zeros) {
                write(&f, u64::from(s.start) * 512, &img);
            }
            if shown && s.number > 0 {
                let p = s.dev(name);
                let (start, sectors) = (u64::from(s.start), u64::from(s.sectors));
                t.partition(name, &p, &devno(&p), s.number, start, sectors, &[]);
                write(&hole(t, &p, sectors * 512), 0, &img);
            }
        }
        for (at, table) in self.chain() {
            let at = u64::from(at) * 512;
            f.write_all_at(&table, at).unwrap();
            // (The kernel shows no more than that of the extended one.)
            let first = u64::from(FIRST - self.unit);
            if shown && self.logical() && at == first * 512 {
                let p = format!("{name}1");
                let sectors = u64::from(self.unit.max(2));
                t.partition(name, &p, &devno(&p), 1, first, sectors, &[]);
                write(&hole(t, &p, sectors * 512), 0, &table);
            }
        }
        self.write_table(&f);
    }

    /// The tables of its logical partitions, or what is left of them, each
    /// with its sector.
    fn chain(&self) -> Vec<(u32, Vec<u8>)> {
        let was = self.table.or(self.lost.map(|(t, _)| t));
        if !was.is_some_and(|t| t.extended) {
            return Vec::new();
        }
        let mut slots: Vec<&Slot> = if self.logical() {
            self.parts().collect()
        } else {
            self.remains.iter().collect()
        };
        slots.sort_by_key(|s| s.start);
        let (first, unit) = (FIRST - self.unit, self.unit);
        let at = |n: usize| if n == 0 { first } else { slots[n].start - unit };
        let table = |n: usize| {
            let mut table = vec![0; 512];
            put(&mut table, 510, &[0x55, 0xaa]);
            if let Some(s) = slots.get(n) {
                let start = (s.start - at(n)) / unit;
                mbr_entry(&mut table, 0, 0, 0x83, start, s.sectors / unit);
            }
            if let Some(s) = slots.get(n + 1) {
                let start = (at(n + 1) - first) / unit;
                mbr_entry(&mut table, 1, 0, 0x05, start, s.sectors / unit + 1);
            }
            table
        };
        let all = 0..slots.len().max(1);
        all.map(|n| (at(n), table(n))).collect()
    }

    /// Its table, or what became of the one that is gone, onto F.
    fn write_table(&self, f: &std::fs::File) {
        // (A GPT's header and entries.)
        let sector = self.unit as usize * 512;
        let gpt = sector + 128 * 128;
        let lost = |len: usize, at: usize| {
            f.write_all_at(&vec![0; len], at as u64).unwrap();
        };
        let (table, slots) = match self.lost {
            Some((table, true)) => (Some(table), &self.remains),
            _ => (self.table, &self.slots),
        };
        // (Of a GPT under something only the end is left.)
        let front = |len: usize| if self.whole() { 0 } else { len };
        match table {
            None => match self.lost {
                Some((Table { gpt: true, .. }, _)) => {
                    lost(front(sector + gpt), 0);
                    lost(gpt, self.size - gpt);
                }
                Some(_) => lost(512, 0),
                None => {}
            },
            Some(Table {
                gpt: false,
                id,
                extended,
            }) => {
                let old = self.stale.filter(|(_, kind)| *kind != Kind::Pool);
                let mut head = old.map_or(Vec::new(), |(id, kind)| kind.image(id));
                head.resize(512, 0);
                put(&mut head, 440, &id.to_le_bytes());
                put(&mut head, 510, &[0x55, 0xaa]);
                if extended {
                    let end = u32::try_from(self.size / sector).unwrap();
                    let first = FIRST / self.unit - 1;
                    mbr_entry(&mut head, 0, 0, 0x05, first, end - first);
                }
                for s in slots.iter().filter(|s| !extended && s.number > 0) {
                    mbr_entry(
                        &mut head,
                        s.number as usize - 1,
                        0,
                        0x83,
                        s.start / self.unit,
                        s.sectors / self.unit,
                    );
                }
                f.write_all_at(&head, 0).unwrap();
            }
            Some(Table { gpt: true, id, .. }) => {
                const LINUX: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
                const NONE: &str = "00000000-0000-0000-0000-000000000000";
                let last = slots.iter().map(|s| s.number).max().unwrap_or(0);
                let ids: Vec<String> = (0..=last).map(|n| uuid(id * 1000 + n)).collect();
                let parts = (1..=last).map(|n| {
                    let slot = slots.iter().find(|s| s.number == n);
                    slot.map_or((NONE, NONE, 0, 0, 0, ""), |s| {
                        let at = |x: u32| u64::from(x / self.unit);
                        let (first, end) = (at(s.start), at(s.start + s.sectors));
                        (LINUX, ids[n as usize].as_str(), first, end - 1, 0, "")
                    })
                });
                let mut img = vec![0u8; self.size];
                let spec = GptSpec {
                    disk_guid: &ids[0],
                    parts: parts.collect(),
                };
                write_gpt(&mut img, sector, &spec);
                let end = self.size - gpt;
                f.write_all_at(&img[..front(sector + gpt)], 0).unwrap();
                f.write_all_at(&img[end..], end as u64).unwrap();
            }
        }
        // (And GRUB, but for where an old signature is.)
        let mbr = table.or(self.lost.map(|(t, _)| t));
        let bare = self.stale.is_none() && self.slots.iter().all(|s| s.number > 0);
        if mbr.is_some_and(|t| !t.gpt) && bare {
            write(
                f,
                sector as u64,
                &[b"loading\0Geom\0", &[7; 9000][..]].concat(),
            );
        }
        if let Some((Table { gpt, .. }, true)) = self.lost {
            lost(if gpt { front(2) } else { 2 }, 510);
            if gpt {
                lost(front(8), sector);
                lost(8, self.size - sector);
            }
        }
    }
}

#[derive(Clone, Debug)]
struct Mirror {
    name: &'static str,
    /// Where its superblock is, and what that makes its version.
    at: usize,
    metadata: &'static str,
    parted: bool,
    holds: Thing,
}

/// sda, with `/` first; sdb and sdc, which may share a mirror or a btrfs;
/// sdd, with something on all of it; sde and sdf, the paths of one multipath
/// disk.
struct Machine {
    disks: Vec<Disk>,
    mirror: Option<Mirror>,
}

/// The first of the multipath disk's paths.
const PATHS: usize = 4;

/// The name of disk N, on a system that begins them with KIND.
fn name(kind: &str, n: usize) -> String {
    format!("{kind}{}", char::from(b'a' + u8::try_from(n).unwrap()))
}

impl Machine {
    /// Its disks, a line each.
    fn shown(&self) -> String {
        let disk = |(n, d): (usize, &Disk)| {
            let holds = |s: &Slot| format!("{}@{} {:?}", s.number, s.start, s.holds);
            let slots: Vec<String> = d.slots.iter().map(holds).collect();
            let sd = name("sd", n);
            format!("  {sd} was {:?} {:?}: {slots:?}\n", d.serial, d.table)
        };
        let disks: String = self.disks.iter().enumerate().map(disk).collect();
        let mirror = self.mirror.as_ref();
        let mirror = mirror.map(|a| (&a.holds, a.parted, a.metadata));
        format!("{disks}  mirror: {mirror:?}")
    }

    /// Whether what SLOT holds begins where a disk has its MBR.
    fn first(&self, slot: &Slot) -> bool {
        self.image(slot).iter().take(512).any(|b| *b != 0)
    }

    fn image(&self, slot: &Slot) -> Vec<u8> {
        let mut img = self.thing(&slot.holds);
        if let Some(id) = slot.over {
            let new = Kind::Ext4.image(id);
            img.resize(img.len().max(new.len()), 0);
            put(&mut img, 1024, &new[1024..2048]);
        }
        img
    }

    fn thing(&self, thing: &Thing) -> Vec<u8> {
        match thing {
            Thing::One(id, kind, _) => kind.image(*id),
            Thing::Open(id, _) => Kind::Luks.image(*id),
            Thing::Group { id, pv, volumes } => {
                let each = 6 / volumes.len();
                let segment =
                    |n: usize| LINEAR.replace("\"pv0\", 0", &format!("\"pv0\", {}", n * each));
                let volumes: Vec<[String; 3]> = volumes
                    .iter()
                    .enumerate()
                    .map(|(n, (lv, _))| [format!("l{lv}"), six(*lv), segment(n)])
                    .collect();
                let volumes: Vec<(&str, &str, &str)> =
                    volumes.iter().map(|[a, b, c]| (&**a, &**b, &**c)).collect();
                physical(&format!("g{id}"), &six(*id), &six(*pv), &volumes)
            }
            // (One may have been imported under another name.)
            Thing::Pool { id, .. } => {
                let name = if id % 3 == 0 { "tank" } else { "p" };
                pool(&format!("{name}{id}"), guid(*id), 0)
            }
            Thing::Btrfs { id, device } => btrfs(*id, 2, *device),
            Thing::Half { id, role } => {
                let a = self.mirror.as_ref().unwrap();
                let mut img = half(bytes(*id), *role, a.at);
                // (What is on it shows in front of a superblock at its end.)
                if a.at > ROOM / 2 {
                    let on = if a.parted {
                        parted(4, &[])
                    } else {
                        self.thing(&a.holds)
                    };
                    put(&mut img, 0, &on[..on.len().min(ROOM / 2)]);
                }
                img
            }
        }
    }

    /// The number of each thing of it that is in one place only.
    fn once(&self) -> Vec<u32> {
        fn within(thing: &Thing, out: &mut Vec<u32>) {
            out.push(thing.id());
            match thing {
                Thing::Open(_, x) => within(x, out),
                Thing::Group { volumes, .. } => {
                    for (_, x) in volumes {
                        within(x, out);
                    }
                }
                Thing::Pool { id, sets, volume } => {
                    out.extend((0..).zip(sets).map(|(n, _)| id * 1000 + n));
                    if let Some(x) = volume {
                        within(x, out);
                    }
                }
                Thing::One(..) | Thing::Btrfs { .. } | Thing::Half { .. } => {}
            }
        }
        let mut all = Vec::new();
        // (Both paths of the multipath disk are one place.)
        let slots = self.disks.iter().take(PATHS + 1).flat_map(|d| &d.slots);
        let on = self.mirror.iter().map(|a| &a.holds);
        let things = slots.map(|s| &s.holds).chain(on);
        things.for_each(|x| within(x, &mut all));
        let once = |id: &u32| all.iter().filter(|x| *x == id).count() == 1;
        all.iter().copied().filter(once).collect()
    }

    /// The dump of it, and what its system has open.
    fn dump(&self) -> (Value, Open) {
        let t = Tree::new("left-out-model");
        t.debian13();
        let mut open = Open::default();
        for (n, disk) in self.disks.iter().enumerate() {
            // (The kernel doesn't show the partitions of a path.)
            let shown = n < PATHS && !disk.hidden;
            disk.show(self, &t, &name("sd", n), shown);
        }
        for (n, disk) in self.disks.iter().enumerate().take(PATHS) {
            for s in disk.slots.iter().filter(|s| disk.shows(s)) {
                let dev = s.dev(&name("sd", n));
                open.add(&t, self, &s.holds, &dev, &dev, &dev);
            }
        }
        if let Some(a) = &self.mirror {
            open.mirror(&t, self, a);
        }
        if let Some(path) = self.disks.get(PATHS).and_then(|d| d.slots.first()) {
            open.multipath(&t, self, path);
        }
        t.file("/proc/self/mountinfo", &open.mounts)
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n")
            .file("/etc/crypttab", &open.crypttab)
            .file("/etc/fstab", &open.fstab);
        let sys = Sys::new(t.root(), Box::new(open.runner()), true);
        let os = bko_holt::osrel::read(&sys);
        let mut l = bko_holt::report::build(&sys, os.as_ref(), "2026-12-24T00:00:00Z");
        // (`--reformat` wants both on the restored system.)
        for (key, has) in [
            ("packages", r#"{"xfsprogs": "6.13.0-2"}"#),
            ("kernels", r#"{"installed": [{"version": "6.12.57"}]}"#),
        ] {
            let has = bko_holt::json::parse(has).unwrap();
            l.at_mut(&["boot"]).unwrap().put(key, has);
        }
        (blank::marked(l, &mut |dev| blank::look(&t.p(dev))), open)
    }
}

/// What the system has open, and what a question may call it.
#[derive(Default)]
struct Open {
    fstab: String,
    crypttab: String,
    mounts: String,
    pools: Vec<(u32, String, Vec<Set>, bool)>,
    /// How many mappings, ZFS volumes and mounts there are.
    count: [usize; 3],
    /// Each number's names, with the partition or disk that is on.
    names: Vec<(u32, String, String)>,
    /// What each device is called.
    called: BTreeMap<String, String>,
}

impl Open {
    fn next(&mut self, what: usize) -> usize {
        self.count[what] += 1;
        self.count[what]
    }

    /// A question may call ID, which is on PLACE, CALLED.
    fn name(&mut self, id: u32, place: &str, called: &str) {
        self.names.push((id, place.into(), called.into()));
    }

    /// THING on DEV, which a person calls CALLED; that is on PLACE.
    fn add(&mut self, t: &Tree, m: &Machine, thing: &Thing, dev: &str, called: &str, place: &str) {
        self.called.insert(dev.into(), called.into());
        match thing {
            Thing::One(id, kind, used) => {
                self.name(*id, place, called);
                // (Load asks about each volume of a closed group.)
                if matches!(kind, Kind::Linear | Kind::Mirrored) {
                    self.name(*id, place, &format!("g{id}/root"));
                }
                self.used(t, *id, *kind, *used, dev);
            }
            Thing::Open(id, inside) => {
                let dm = format!("dm-{}", self.next(0));
                let uuid = format!("CRYPT-LUKS1-{}-c{id}", uuid(*id).replace('-', ""));
                let (open, img) = (format!("c{id}"), alone(&m.thing(inside)));
                mapping(t, &dm, &open, &uuid, &[dev], &img);
                self.add(t, m, inside, &dm, &format!("mapper/{open}"), place);
            }
            Thing::Group { id, volumes, .. } => {
                for (lv, x) in volumes {
                    let dm = format!("dm-{}", self.next(0));
                    let ids = [(*id, "group0"), (*lv, "volume")]
                        .map(|(n, end)| format!("{}aaaabbbbccccddddeeee{end}", six(n)));
                    let uuid = format!("LVM-{}", ids.concat());
                    let img = alone(&m.thing(x));
                    mapping(t, &dm, &format!("g{id}-l{lv}"), &uuid, &[dev], &img);
                    self.add(t, m, x, &dm, &format!("g{id}/l{lv}"), place);
                }
            }
            Thing::Pool { id, sets, volume } => {
                let first = self.names.len();
                for (n, set) in (0..).zip(sets) {
                    self.name(id * 1000 + n, place, &dataset(*id, n));
                    if *set == Set::Mounted {
                        let ds = dataset(*id, n);
                        let (at, minor) = (self.next(2), self.count[2]);
                        _ = writeln!(
                            self.mounts,
                            "{} 22 0:{} / /{ds} rw - zfs {ds} rw,xattr",
                            100 + at,
                            60 + minor
                        );
                    }
                }
                if let Some(x) = volume {
                    let zd = format!("zd{}", self.next(1) * 16);
                    let vm = format!("p{id}/vm");
                    device(t, &zd, &[], &alone(&m.thing(x)), false);
                    t.symlink(&format!("/dev/zvol/{vm}"), &format!("../../{zd}"))
                        .file(
                            &format!("/run/udev/data/b{}", devno(&zd)),
                            format!("S:zvol/{vm}\n"),
                        );
                    self.add(t, m, x, &zd, &vm, place);
                }
                // (A pool that no backup has anything of is left out itself.)
                if !sets.contains(&Set::Mounted) {
                    let ids: Vec<u32> = self.names[first..].iter().map(|(id, ..)| *id).collect();
                    for id in ids {
                        self.name(id, place, called);
                    }
                }
                self.pools
                    .push((*id, dev.into(), sets.clone(), volume.is_some()));
            }
            Thing::Btrfs { id, .. } | Thing::Half { id, role: OLD } => {
                self.name(*id, place, called);
            }
            Thing::Half { .. } => {}
        }
    }

    /// What fstab and the mounts say of the file system ID on DEV.
    fn used(&mut self, t: &Tree, id: u32, kind: Kind, used: Use, dev: &str) {
        if kind == Kind::RandomSwap {
            let (dm, swap) = (format!("dm-{}", self.next(0)), format!("swap{id}"));
            let uuid = format!("CRYPT-PLAIN-{swap}");
            mapping(t, &dm, &swap, &uuid, &[dev], &alone(&Kind::Swap.image(id)));
            _ = writeln!(self.fstab, "/dev/mapper/{swap} none swap sw 0 0");
            _ = writeln!(
                self.crypttab,
                "{swap} /dev/{dev} /dev/urandom swap,cipher=aes-xts-plain64,size=512"
            );
        }
        let ty = match kind {
            Kind::Ntfs => "ntfs3",
            Kind::Fat => "vfat",
            _ => "ext4",
        };
        let (options, at) = match used {
            Use::Not => return,
            Use::Mounted if id == 1 => ("defaults", "/".to_string()),
            Use::Mounted => ("defaults", format!("/m{id}")),
            Use::Fstab(options) => (options, format!("/m{id}")),
        };
        _ = writeln!(self.fstab, "/dev/{dev} {at} {ty} {options} 0 0");
        if used == Use::Mounted {
            let ids = if id == 1 {
                "22 1".into()
            } else {
                format!("{} 22", 100 + self.next(2))
            };
            let no = devno(dev);
            _ = writeln!(self.mounts, "{ids} {no} / {at} rw - {ty} /dev/{dev} rw");
        }
    }

    fn mirror(&mut self, t: &Tree, m: &Machine, a: &Mirror) {
        let on = [1, 2].map(|n| {
            let half = |s: &&Slot| matches!(s.holds, Thing::Half { .. });
            let slot = m.disks[n].slots.iter().find(half).unwrap();
            slot.dev(&name("sd", n))
        });
        let img = m.thing(&a.holds);
        let img = if a.parted {
            parted(4, &img)
        } else {
            alone(&img)
        };
        mirror(t, "md7", [&on[0], &on[1]], a.metadata, &img, a.parted);
        let (dev, part) = if a.parted {
            ("md7p1", "1")
        } else {
            ("md7", "")
        };
        let called = format!("md/{}{part}", a.name);
        for (dev, link) in [("md7", format!("md/{}", a.name)), (dev, called.clone())] {
            t.symlink(&format!("/dev/{link}"), &format!("../{dev}"))
                .file(
                    &format!("/run/udev/data/b{}", devno(dev)),
                    format!("S:{link}\n"),
                );
        }
        for place in &on {
            let mut names = Self {
                count: self.count,
                ..Self::default()
            };
            names.add(t, m, &a.holds, dev, &called, place);
            self.called.append(&mut names.called);
            let others = std::mem::take(&mut self.names);
            if place == &on[0] {
                self.fstab += &names.fstab;
                self.crypttab += &names.crypttab;
                self.mounts += &names.mounts;
                self.pools.append(&mut names.pools);
            } else {
                self.count = names.count;
            }
            self.names = [others, names.names].concat();
        }
    }

    /// The multipath disk whose paths hold PATH.
    fn multipath(&mut self, t: &Tree, m: &Machine, path: &Slot) {
        let (uuid, on) = ("mpath-3600", ["sde", "sdf"]);
        let img = m.thing(&path.holds);
        let mut dev = ("dm-90", "mapper/mp");
        if path.number == 0 {
            mapping(t, "dm-90", "mp", uuid, &on, &alone(&img));
        } else {
            mapping(t, "dm-90", "mp", uuid, &on, &parted(2, &img));
            let uuid = format!("part1-{uuid}");
            mapping(t, "dm-91", "mp1", &uuid, &["dm-90"], &alone(&img));
            dev = ("dm-91", "mapper/mp1");
        }
        for disk in on {
            self.add(t, m, &path.holds, dev.0, dev.1, &path.dev(disk));
        }
    }

    /// What ZFS says of the pools.
    fn runner(&self) -> FakeRunner {
        let mut r = FakeRunner::default();
        let (mut names, mut list, mut local) = (String::new(), String::new(), String::new());
        for (id, dev, sets, volume) in &self.pools {
            let guid = guid(*id);
            _ = writeln!(names, "p{id}");
            r = r
                .with(
                    &format!("zpool get -H -p -o property,value,source all p{id}"),
                    &format!("size\t8388608\t-\nguid\t{guid}\t-\nashift\t12\tlocal\n"),
                )
                .with(
                    &format!("zpool status -j --json-int -P p{id}"),
                    &format!(
                        r#"{{"pools": {{"p{id}": {{"name": "p{id}", "state": "ONLINE", "vdevs": {{"p{id}": {{"name": "p{id}", "vdev_type": "root",
                            "vdevs": {{"/dev/{dev}": {{"name": "/dev/{dev}", "vdev_type": "disk", "path": "/dev/{dev}"}}}}}}}}}}}}}}"#
                    ),
                );
            for (n, set) in (0..).zip(sets) {
                let ds = dataset(*id, n);
                let (at, mounts, mounted, size) = match set {
                    Set::Mounted => (format!("/{ds}"), "on", "yes", 9_000_000),
                    Set::Noauto => (format!("/{ds}"), "noauto", "no", 9_000_000),
                    Set::Legacy => ("legacy".into(), "on", "no", 106_496),
                    Set::Small => ("legacy".into(), "on", "no", 98304),
                };
                _ = writeln!(
                    list,
                    "{ds}\tfilesystem\t9\t9\t{size}\t{at}\t{mounts}\t{mounted}\toff\t-\tnone\tnone\t-\t-\toff\t131072\t-\t-\toff\ton\tlegacy\tnone\toff\tsensitive\ton\ton\t1\t-"
                );
                _ = writeln!(local, "{ds}\tmountpoint\t{at}\tlocal");
            }
            if *volume {
                _ = writeln!(
                    list,
                    "p{id}/vm\tvolume\t9\t9\t9\t-\t-\t-\toff\t-\tnone\tnone\t-\t-\toff\t-\t8388608\t16384\t-\t-\t-\t-\t-\t-\t-\t-\t1\t-"
                );
                _ = writeln!(local, "p{id}/vm\tvolsize\t8388608\tlocal");
            }
        }
        if self.pools.is_empty() {
            return r;
        }
        r.with("zpool list -H -o name", &names)
            .with(ZFS_LIST, &list)
            .with(ZFS_GET, &local)
    }

    /// What a question may call ID, or, where it is on PLACE, that.
    fn called(&self, id: u32, place: Option<&str>) -> Vec<&str> {
        let its = self.names.iter().filter(|(n, ..)| *n == id);
        its.filter(|(_, at, _)| place.is_none_or(|p| p == at))
            .map(|(.., name)| name.as_str())
            .collect()
    }
}

/// The name of dataset N of pool ID.
fn dataset(id: u32, n: u32) -> String {
    match n {
        0 => format!("p{id}"),
        n => format!("p{id}/d{n}"),
    }
}

/// Makes machines.
struct Maker {
    r: Random,
    id: u32,
}

impl Maker {
    fn id(&mut self) -> u32 {
        self.id += 1;
        self.id
    }

    fn one(&mut self) -> Thing {
        // (File systems more often than the rest.)
        let among = if self.r.yes(45) { 4 } else { Kind::ALL.len() };
        let kind = self.r.pick(&Kind::ALL[..among]);
        let used = match kind {
            Kind::Ext4 | Kind::Ntfs | Kind::Fat => self.r.pick(&[
                Use::Mounted,
                Use::Mounted,
                Use::Fstab("nofail"),
                Use::Fstab("noauto"),
                Use::Not,
                Use::Not,
            ]),
            _ => Use::Not,
        };
        Thing::One(self.id(), kind, used)
    }

    /// Something DEEP within other things.
    fn thing(&mut self, deep: usize) -> Thing {
        if deep > 2 || self.r.yes(50 + 10 * deep.min(1)) {
            return self.one();
        }
        let id = self.id();
        match self.r.below(3) {
            0 => Thing::Open(id, Box::new(self.thing(deep + 1))),
            1 => {
                let on = |m: &mut Self| loop {
                    // (With another, setup stops: load has no other volumes.)
                    let x = m.thing(deep + 1);
                    let taken = |k| {
                        matches!(
                            k,
                            Kind::Ext4
                                | Kind::Luks
                                | Kind::Member
                                | Kind::Pool
                                | Kind::Destroyed
                                | Kind::Swap
                        )
                    };
                    if x.is(taken) || !matches!(x, Thing::One(..)) {
                        break (m.id(), x);
                    }
                };
                let volumes = (0..=self.r.below(2)).map(|_| on(self)).collect();
                let pv = id + 500;
                Thing::Group { id, pv, volumes }
            }
            _ => {
                let set = |m: &mut Self| {
                    m.r.pick(&[
                        Set::Mounted,
                        Set::Mounted,
                        Set::Noauto,
                        Set::Legacy,
                        Set::Small,
                    ])
                };
                Thing::Pool {
                    id,
                    sets: (0..=self.r.below(3)).map(|_| set(self)).collect(),
                    volume: self.r.yes(50).then(|| Box::new(self.thing(deep + 1))),
                }
            }
        }
    }

    fn disk(&mut self, n: usize, gpt: bool) -> Disk {
        let id = 0xb0 + u32::try_from(n).unwrap();
        Disk {
            serial: self.r.yes(80).then(|| format!("S-{n}")),
            size: 40 * MIB,
            unit: 1,
            table: Some(Table {
                gpt,
                id,
                extended: false,
            }),
            slots: Vec::new(),
            remains: Vec::new(),
            lost: None,
            stale: None,
            hidden: false,
        }
    }

    /// The machine of SEED, and what the random numbers go on with.  Some have
    /// sectors of 4096 bytes, some MBRs without an identifier, some old MBRs
    /// under what is on all of a disk.
    fn made(seed: u64) -> (Machine, Random) {
        let mut maker = Self {
            r: Random::new(seed),
            id: 1,
        };
        let mut m = maker.machine();
        for disk in m.disks.iter_mut().take(PATHS).filter(|_| seed % 5 == 0) {
            disk.unit = 8;
            // (Its entry is beyond where 512-byte sectors have the last.)
            let gpt = disk.table.is_some_and(|t| t.gpt);
            if let Some(slot) = disk.slots.last_mut().filter(|_| gpt) {
                slot.number = 100;
            }
        }
        for disk in m.disks[1..3].iter_mut().filter(|_| seed % 7 == 0) {
            if let Some(Table { gpt: false, id, .. }) = &mut disk.table {
                *id = 0;
            }
        }
        if seed % 6 == 2 {
            maker.over(&mut m);
        }
        (m, maker.r)
    }

    /// M with a mirror on two whole disks, and an old MBR under that and under
    /// what else is on all of a disk, as mdadm leaves it, with a partition
    /// which may still have something on it.
    fn over(&mut self, m: &mut Machine) {
        let id = self.id();
        for (disk, role) in m.disks[1..3].iter_mut().zip(0..) {
            disk.fill(Thing::Half { id, role });
        }
        let holds = self.thing(1);
        m.disks[0]
            .slots
            .retain(|s| !matches!(s.holds, Thing::Half { .. }));
        m.mirror = Some(Mirror {
            name: "data",
            at: 4096,
            metadata: "1.2",
            parted: self.r.yes(30),
            holds,
        });
        for n in 1..PATHS {
            let Some(whole) = m.disks[n].slots.iter().find(|s| s.number == 0) else {
                continue;
            };
            // (On a disk with a table, what isn't recognised is a boot loader.)
            if whole.holds.is(|k| k.nameless() || k == Kind::Zeros) || m.first(whole) {
                continue;
            }
            let old = self.r.pick(&[
                Kind::Zeros,
                Kind::Zeros,
                Kind::Swap,
                Kind::EmptyFat,
                Kind::Ntfs,
                Kind::HfsPlus,
            ]);
            let (old, hidden) = (Thing::One(self.id(), old, Use::Not), self.r.yes(50));
            let disk = &mut m.disks[n];
            disk.table = Some(Table {
                gpt: false,
                id: 0xa0 + u32::try_from(n).unwrap(),
                extended: false,
            });
            disk.add(old, SECTORS);
            // (mdadm has the kernel take them away.)
            disk.hidden = hidden && n < 3;
        }
    }

    #[allow(clippy::too_many_lines, reason = "disk after disk")]
    #[allow(clippy::many_single_char_names, reason = "its three disks")]
    fn machine(&mut self) -> Machine {
        let mut m = Machine {
            disks: Vec::new(),
            mirror: None,
        };
        for n in 0..3 {
            let gpt = n > 0 && self.r.yes(30);
            let mut disk = self.disk(n, gpt);
            let extended = !gpt && self.r.yes(30);
            if let Some(t) = &mut disk.table {
                t.extended = extended;
            }
            if n == 0 {
                disk.add(Thing::One(1, Kind::Ext4, Use::Mounted), SECTORS);
            }
            for _ in 0..(self.r.below(3) + n.min(1)) {
                let x = self.thing(0);
                // (One that --fit may make larger.)
                let big =
                    !extended && disk.slots.is_empty() && matches!(x, Thing::One(_, Kind::Ext4, _));
                disk.add(x, if big { SECTORS + 8192 } else { SECTORS });
            }
            if n > 0 && self.r.yes(25) {
                const FIT: [Kind; 6] = [
                    Kind::Btrfs,
                    Kind::Pool,
                    Kind::Ext4,
                    Kind::Luks,
                    Kind::Bare,
                    Kind::Member,
                ];
                disk.stale = Some((self.id(), self.r.pick(&FIT[..if gpt { 2 } else { 6 }])));
            }
            m.disks.push(disk);
        }
        let [a, b, c] = &mut m.disks[..] else {
            unreachable!()
        };
        match self.r.below(4) {
            0 => {
                let id = self.id();
                let (at, metadata) = self.r.pick(&[
                    (4096, "1.2"),
                    (0, "1.1"),
                    (((ROOM / 512 - 16) & !7) * 512, "1.0"),
                ]);
                for (disk, role) in [(b, 0), (c, 1)] {
                    disk.slots.truncate(2);
                    disk.add(Thing::Half { id, role }, SECTORS);
                }
                if self.r.yes(30) {
                    a.slots.truncate(2);
                    a.add(Thing::Half { id, role: OLD }, SECTORS);
                }
                m.mirror = Some(Mirror {
                    name: "data",
                    at,
                    metadata,
                    parted: self.r.yes(40),
                    holds: self.thing(1),
                });
            }
            1 => {
                let id = self.id();
                for (disk, device) in [(b, 1), (c, 2)] {
                    disk.slots.truncate(2);
                    disk.add(Thing::Btrfs { id, device }, SECTORS);
                }
            }
            // A copy of something, by dd: closed, if it is a container.
            2 => {
                let from = self.r.below(b.slots.len());
                let copy = match b.slots[from].holds {
                    Thing::One(_, Kind::Linear | Kind::Mirrored | Kind::Bare, _) => {
                        Thing::One(self.id(), Kind::Zeros, Use::Not)
                    }
                    Thing::One(id, kind, _) => Thing::One(id, kind, Use::Not),
                    Thing::Open(id, _) => Thing::One(id, Kind::Luks, Use::Not),
                    _ => self.one(),
                };
                c.slots.truncate(2);
                c.add(copy, SECTORS);
            }
            _ => {}
        }
        let whole = |m: &mut Self| loop {
            let x = m.thing(0);
            // (That is just a disk with a partition.)
            if !x.is(|k| k == Kind::Image) {
                break x;
            }
        };
        let mut disk = self.disk(3, false);
        disk.fill(if self.r.yes(50) {
            whole(self)
        } else {
            Thing::One(self.id(), Kind::Zeros, Use::Not)
        });
        m.disks.push(disk);
        if self.r.yes(40) {
            let part = self.r.yes(70);
            let holds = loop {
                match self.one() {
                    Thing::One(_, Kind::RandomSwap | Kind::Image, _) => {}
                    Thing::One(id, kind, _) => break Thing::One(id, kind, Use::Not),
                    _ => {}
                }
            };
            let serial = self.r.yes(50);
            for n in [PATHS, PATHS + 1] {
                let mut disk = self.disk(n, false);
                disk.serial = serial.then(|| format!("S-{n}"));
                disk.table = Some(Table {
                    gpt: false,
                    id: 0xbe,
                    extended: false,
                });
                if part {
                    disk.add(holds.clone(), SECTORS);
                } else {
                    disk.fill(holds.clone());
                }
                m.disks.push(disk);
            }
        }
        m
    }
}

/// A restore of a machine's backup.
struct Restore {
    /// The disks that are there now.
    disks: Vec<Disk>,
    /// Which of them each disk of the machine goes to.
    onto: Vec<usize>,
    options: Vec<&'static str>,
}

/// The number of what comes after the backup.
const NEW: u32 = 900;

/// What happens to M's disks before a restore: change N, when M has what
/// that takes.  What is new has numbers from NEXT on.
#[allow(clippy::too_many_lines, reason = "change after change")]
#[allow(clippy::many_single_char_names, reason = "a disk and a place, twice")]
fn change(n: usize, r: &mut Random, m: &Machine, next: u32) -> Option<(&'static str, Restore)> {
    let mut now = Restore {
        disks: m.disks.clone(),
        onto: (0..m.disks.len()).collect(),
        options: Vec::new(),
    };
    let disks = &mut now.disks;
    let new = |id: u32| Thing::One(next + id, Kind::Ext4, Use::Not);
    // A place, and another.
    let places: Vec<(usize, usize)> = (0..disks.len().min(PATHS))
        .flat_map(|d| (0..disks[d].slots.len()).map(move |s| (d, s)))
        .filter(|&(d, s)| (d, s) != (0, 0))
        .collect();
    if places.is_empty() {
        return None;
    }
    let ((d, s), (e, f)) = (r.pick(&places), r.pick(&places));
    // (A disk's image on a disk is just that.)
    let image = |x: &Thing, to: &Slot| to.number == 0 && x.is(|k| k == Kind::Image);
    let keep = r.yes(50);
    let what = match n {
        0 => "as it was",
        1 => {
            for (n, disk) in (0..).zip(disks.iter_mut()) {
                let Some(last) = disk.slots.last_mut().filter(|s| s.number > 0) else {
                    continue;
                };
                // (A dump has no partitions of a multipath disk's paths.)
                if keep && n < PATHS {
                    disk.remains.push(last.clone());
                }
                last.start += 2048;
            }
            "each disk's last partition moved"
        }
        2 => {
            for disk in &mut disks[1..3] {
                let parts = usize::from(disk.whole())..;
                if let [first, .., last] = &mut disk.slots[parts] {
                    std::mem::swap(&mut first.number, &mut last.number);
                }
            }
            "two partitions renumbered"
        }
        3 => {
            let kind = if keep { Kind::HfsPlus } else { Kind::Ext4 };
            disks[d].slots[s].holds = Thing::One(next + 1, kind, Use::Not);
            "a new file system in a place"
        }
        4 => {
            let Thing::Open(_, inside) = &m.disks[d].slots[s].holds else {
                return None;
            };
            if image(inside, &disks[d].slots[s]) {
                return None;
            }
            disks[d].slots[s].holds = Thing::clone(inside);
            "decrypted"
        }
        5 => {
            match &mut disks[d].slots[s].holds {
                Thing::Open(id, _) | Thing::Pool { id, .. } => *id = next,
                // (vgcreate keeps the physical volume there is.)
                Thing::Group { id, .. } if keep => *id = next,
                Thing::Group { id, pv, .. } => (*id, *pv) = (next, next + 1),
                _ => return None,
            }
            "a container made again"
        }
        6 => {
            // (A superblock at a member's end isn't at a larger place's.)
            let end = m.mirror.as_ref().is_some_and(|a| a.at > ROOM / 2);
            let half = matches!(disks[d].slots[s].holds, Thing::Half { .. });
            if (d, s) == (e, f)
                || half && end && disks[e].slots[f].sectors != SECTORS
                || image(&disks[d].slots[s].holds, &disks[e].slots[f])
            {
                return None;
            }
            disks[e].slots[f].holds = disks[d].slots[s].holds.clone();
            if keep {
                disks[d].slots[s].holds = new(1);
            }
            "copied elsewhere"
        }
        7 => {
            for disk in disks.iter_mut() {
                if let Some(t) = &mut disk.table {
                    t.id += 0x10;
                }
            }
            "new tables"
        }
        8 => {
            if disks[1].whole() || disks[1].slots.first()?.sectors == SECTORS {
                return None;
            }
            disks[1].size += 20 * MIB;
            now.options = vec!["--fit", "sdb=fill"];
            "a larger disk, --fit"
        }
        9 => {
            now.options = vec!["--only", "assemble"];
            "--only assemble"
        }
        10 => {
            now.options = vec!["--only", "format"];
            "--only format"
        }
        11 => {
            for (n, disk) in (0..).zip(disks.iter_mut()) {
                disk.serial = Some(format!("NEW-{n}"));
            }
            "copies of the disks"
        }
        12 => {
            let Thing::One(_, Kind::Linear | Kind::Mirrored | Kind::Bare, _) =
                disks[d].slots[s].holds
            else {
                return None;
            };
            disks[d].slots[s].holds = Thing::One(next, Kind::Linear, Use::Not);
            "another volume group"
        }
        13 => {
            let Thing::Group { pv, .. } = &mut disks[d].slots[s].holds else {
                return None;
            };
            *pv = next;
            "a group on another physical volume"
        }
        14 => {
            for disk in disks[..PATHS].iter_mut().filter(|d| d.table.is_some()) {
                disk.lost = disk.table.take().map(|t| (t, keep));
                let whole = usize::from(disk.whole());
                disk.remains.append(&mut disk.slots.split_off(whole));
            }
            "tables lost"
        }
        15 => {
            for (n, disk) in (0..).zip(disks.iter_mut()) {
                disk.fill(Thing::One(next, Kind::Zeros, Use::Not));
                disk.stale = None;
                if keep {
                    disk.serial = Some(format!("NEW-{n}"));
                }
            }
            "blank disks"
        }
        16 => {
            now.onto.swap(1, 2);
            "each onto the other's disk"
        }
        17 => {
            // Another machine's disks.
            let mut other = Maker {
                r: Random::new(r.below(1 << 30) as u64),
                id: next,
            };
            *disks = other.machine().disks;
            while disks.len() < m.disks.len() {
                disks.push(disks[3].clone());
            }
            for (n, disk) in (0..).zip(disks.iter_mut()) {
                disk.unit = m.disks.get(n).map_or(1, |d| d.unit);
                disk.serial = Some(format!("OTHER-{n}"));
                if let Some(t) = &mut disk.table {
                    t.id += 0x20;
                }
            }
            disks[0].slots[0].holds = new(99);
            // (The mirror is the machine's.)
            for slot in disks.iter_mut().flat_map(|d| &mut d.slots) {
                if let Thing::Half { id, role } = slot.holds {
                    let device = u64::from(role % 2) + 1;
                    slot.holds = Thing::Btrfs { id, device };
                }
            }
            "another machine's disks"
        }
        18 => {
            for slot in disks.iter_mut().flat_map(|d| &mut d.slots) {
                if let Thing::Half { id, role: 0 | 1 } = &mut slot.holds {
                    *id = next;
                }
            }
            m.mirror.as_ref()?;
            "the mirror made again"
        }
        19 => {
            let slot = disks[d].slots.remove(s);
            if slot.number == 0 {
                return None;
            }
            disks[d].remains.push(slot);
            "a partition deleted"
        }
        20 => {
            let slot = &mut disks[d].slots[s];
            (slot.holds, slot.over) = (Thing::One(next, Kind::Zeros, Use::Not), None);
            "a place wiped"
        }
        21 => {
            let tables = disks[..3].iter_mut().filter(|d| d.table.is_some());
            for disk in tables.filter(|d| !d.whole()) {
                disk.add(new(2), SECTORS);
            }
            "a new partition behind the others"
        }
        22 => {
            let disk = &mut disks[d.clamp(1, 2)];
            disk.slots.retain(|s| s.number > 0);
            disk.remains.append(&mut disk.slots);
            disk.stale = None;
            disk.fill(if keep {
                new(3)
            } else {
                let kind = r.pick(&[Kind::HfsPlus, Kind::EmptyFat, Kind::Swap]);
                Thing::One(next + 3, kind, Use::Not)
            });
            "a file system on a whole disk"
        }
        23 => {
            // Its disk was replaced.
            let Thing::Group { pv, .. } = &mut disks[d].slots[s].holds else {
                return None;
            };
            *pv = next;
            disks[d].serial = Some("NEW".into());
            if let Some(t) = &mut disks[d].table {
                t.id += 0x10;
            }
            "a group on another disk"
        }
        24 => {
            let id = disks[1].table?.id;
            if let Some(t) = &mut disks[2].table {
                t.id = id;
            }
            "two disks with one table identifier"
        }
        25 => {
            let front = |k| {
                matches!(
                    k,
                    Kind::Pool
                        | Kind::Destroyed
                        | Kind::Member
                        | Kind::Luks
                        | Kind::Linear
                        | Kind::Geli
                        | Kind::Swap
                )
            };
            let slot = &mut disks[d].slots[s];
            let behind = matches!(slot.holds, Thing::Pool { .. } | Thing::Open(..));
            if !behind && !slot.holds.is(front) {
                return None;
            }
            slot.over = Some(next + 4);
            "a new file system, the old signature left"
        }
        26 => {
            // (Load leaves it alone by itself.)
            disks.get(PATHS)?.table?;
            if disks[1].unit != disks[PATHS].unit {
                return None;
            }
            now.onto.swap(1, PATHS);
            "onto a path of the multipath disk"
        }
        27 => {
            now.options = vec!["--reformat", "/=xfs"];
            "--reformat"
        }
        28 => {
            let tables = disks[..PATHS].iter_mut().filter(|d| d.table.is_some());
            for disk in tables.filter(|d| d.slots.len() > 1 && !d.whole()) {
                let second = disk.slots.remove(1);
                let first = &mut disk.slots[0];
                (first.holds, first.over) = (Thing::One(next, Kind::Zeros, Use::Not), None);
                // (Without the end, where some things have a signature.)
                first.sectors = second.start + second.sectors - 2048 - first.start;
                disk.remains.push(second);
            }
            "two partitions made one, blank"
        }
        29 => {
            disks.get(PATHS)?;
            for path in &mut disks[PATHS..] {
                path.slots.first_mut()?.holds = new(5);
            }
            "a new file system on the multipath disk"
        }
        30 => {
            for disk in &mut disks[1..3] {
                disk.slots.retain(|s| s.number > 0);
                disk.remains.append(&mut disk.slots);
                disk.stale = None;
                if let Some(t) = &mut disk.table {
                    (t.gpt, t.id) = (true, t.id + 0x10);
                }
            }
            "a new GPT with no partition"
        }
        31 => {
            let disk = &mut disks[d];
            disk.table?;
            if keep {
                // (Its first MiBs were wiped.)
                for slot in disk.slots.iter_mut().filter(|s| s.number > 0) {
                    (slot.holds, slot.over) = (Thing::One(next, Kind::Zeros, Use::Not), None);
                }
            }
            let kind = r.pick(&[
                Kind::Ext4,
                Kind::Linear,
                Kind::Member,
                Kind::Bcache,
                Kind::Pool,
                Kind::Luks,
                Kind::Swap,
            ]);
            disk.cover(Thing::One(next + 6, kind, Use::Not));
            "something on all of a disk, over its table"
        }
        _ => return None,
    };
    for disk in &mut now.disks {
        // (A new table is where a file system on all of the disk began.)
        disk.remains.retain(|s| s.number > 0);
        // (Of two in one place, the last is there.)
        let mut there = BTreeSet::new();
        disk.remains.reverse();
        disk.remains.retain(|s| there.insert(s.start));
        disk.remains.reverse();
        // (Logical partitions are counted by their place.)
        if disk.logical() {
            let parts = disk.slots.iter_mut().filter(|s| s.number > 0);
            (5..).zip(parts).for_each(|(n, s)| s.number = n);
        }
        // (An MBR is gone where something begins, and the rest of a GPT isn't
        // read behind another's boot sector.)
        let sector = |s: &Slot| m.image(s).get(510..512) == Some(&[0x55, 0xaa]);
        let over = |t: Table| match t.gpt {
            true => sector(&disk.slots[0]),
            false => m.first(&disk.slots[0]),
        };
        if disk.whole() && disk.table.is_some_and(over) {
            disk.table = None;
            disk.remains.append(&mut disk.slots.split_off(1));
        }
    }
    Some((what, now))
}

const CHANGES: usize = 31;

/// The change after those, by itself: with it among them each seed had other
/// machines.
const COVERED: usize = CHANGES;

/// What happens to them in two changes, FIRST and another after it.
fn two(r: &mut Random, m: &Machine, first: usize) -> Option<(String, Restore)> {
    let (first, then) = change(first, r, m, NEW)?;
    let m = Machine {
        disks: then.disks,
        mirror: m.mirror.clone(),
    };
    // (What --fit makes larger is on the disk as it was.)
    let n = Some(r.below(CHANGES)).filter(|n| *n != 8)?;
    let (second, mut now) = change(n, r, &m, NEW + 100)?;
    now.onto = then.onto.iter().map(|&n| now.onto[n]).collect();
    if now.options.is_empty() {
        now.options = then.options;
    } else if !then.options.is_empty() {
        return None;
    }
    // (An MBR has four, and nothing is behind the end.)
    let fits = |d: &Disk| {
        let mbr = d.table.is_some_and(|t| !t.gpt && !t.extended);
        let fits = |s: &Slot| (s.start + s.sectors) as usize * 512 <= d.size;
        d.slots.iter().all(|s| fits(s) && !(mbr && s.number > 4))
    };
    let fit = now.disks.iter().all(fits);
    fit.then(|| (format!("{first}, then {second}"), now))
}

/// What was backed up of one machine, whose setup asked about ASKED.
struct Backup<'a> {
    m: &'a Machine,
    open: Open,
    asked: Vec<String>,
    kept: Value,
}

/// What no backup has of THING, by number, and whether it is a container
/// that setup left out closed.  WITHIN another nobody sees by now that a FAT
/// is empty.
fn lost(m: &Machine, thing: &Thing, within: bool) -> (Vec<u32>, bool) {
    let all = |xs: &[&Thing]| {
        let each = xs.iter().map(|x| lost(m, x, true));
        each.fold((Vec::new(), false), |(ids, closed), (x, y)| {
            ([ids, x].concat(), closed || y)
        })
    };
    match thing {
        Thing::One(_, _, Use::Mounted) => (Vec::new(), false),
        Thing::One(id, Kind::EmptyFat, _) if within => (vec![*id], false),
        Thing::One(_, kind, _) if kind.empty() || *kind == Kind::RandomSwap => (Vec::new(), false),
        Thing::One(_, kind, _) if kind.closed() => (Vec::new(), true),
        Thing::One(id, ..) | Thing::Btrfs { id, .. } | Thing::Half { id, role: OLD } => {
            (vec![*id], false)
        }
        Thing::Open(_, inside) => all(&[inside]),
        Thing::Group { volumes, .. } => all(&volumes.iter().map(|(_, x)| x).collect::<Vec<_>>()),
        Thing::Half { .. } => all(&[&m.mirror.as_ref().unwrap().holds]),
        Thing::Pool { id, sets, volume } => {
            let sets = (0..).zip(sets).filter(|(_, s)| **s != Set::Mounted);
            let ids = sets.map(|(n, _)| id * 1000 + n).collect();
            let (more, closed) = all(&volume.iter().map(|x| &**x).collect::<Vec<_>>());
            ([ids, more].concat(), closed)
        }
    }
}

/// Whether the backup has something of THING, or load makes it all the same.
fn used(m: &Machine, thing: &Thing) -> bool {
    match thing {
        Thing::One(_, _, how) => *how == Use::Mounted,
        Thing::Open(_, x) => used(m, x),
        Thing::Group { volumes, .. } => volumes.iter().any(|(_, x)| used(m, x)),
        Thing::Half { role: OLD, .. } | Thing::Btrfs { .. } => false,
        Thing::Half { .. } => used(m, &m.mirror.as_ref().unwrap().holds),
        // (A run only says that it hasn't got the legacy ones.)
        Thing::Pool { sets, volume, .. } => {
            sets[0] != Set::Noauto
                || sets.contains(&Set::Mounted)
                || volume.iter().any(|x| used(m, x))
        }
    }
}

/// Thing ID, when it is in THING.
fn find<'m>(m: &'m Machine, thing: &'m Thing, id: u32) -> Option<&'m Thing> {
    let within = |x: &'m Thing| Some(x).filter(|x| x.id() == id).or_else(|| find(m, x, id));
    match thing {
        Thing::Open(_, x) => within(x),
        Thing::Group { volumes, .. } => volumes.iter().find_map(|(_, x)| within(x)),
        Thing::Half { .. } => within(&m.mirror.as_ref()?.holds),
        Thing::Pool { volume, .. } => within(volume.as_deref()?),
        Thing::One(..) | Thing::Btrfs { .. } => None,
    }
}

/// A name a question may have, one of these.
type Names = Vec<String>;

impl Backup<'_> {
    /// The disks of the machine that NOW, the target of disk OWN, is: by the
    /// first of these that tells, and by any.
    fn are(&self, now: &Disk, own: usize) -> [Vec<usize>; 2] {
        let all = |is: &dyn Fn(&Disk) -> bool| -> Vec<usize> {
            let disks = (0..).zip(&self.m.disks);
            disks.filter(|(_, was)| is(was)).map(|(n, _)| n).collect()
        };
        // (A new file system is over the UUID of swap.)
        let told = |s: &&Slot| {
            let swap = s.over.is_some() && s.holds.is(|k| k == Kind::Swap);
            !swap && !s.holds.is(|k| k.nameless() || k == Kind::Zeros)
        };
        let bare = |s: &&Slot| {
            let places = now.places("");
            places.iter().any(|(x, ..)| std::ptr::eq(*x, *s))
        };
        let holds = |was: &Disk| {
            // (What was in something else may be there by itself.)
            let has = |s: &Slot, x: &Slot| {
                let id = s.holds.id();
                x.holds.id() == id || find(self.m, &x.holds, id).is_some()
            };
            let there = |s: &Slot, x: &Slot| x.holds.id() == s.holds.id() && x.start == s.start;
            // (The dump has no old signature of a GPT's disk.)
            let mbr = was.table.is_some_and(|t| !t.gpt);
            let old = mbr && now.old().is_some() && now.old() == was.stale;
            let mut left = now.remains.iter().filter(told).filter(bare);
            let known = || was.slots.iter().filter(|x| was.shows(x));
            now.slots
                .iter()
                .filter(told)
                .any(|s| known().any(|x| has(s, x)))
                || left.any(|s| known().any(|x| there(s, x)))
                || old
        };
        let was = &self.m.disks[own];
        // (An MBR with neither partitions nor boot code is none.)
        let luks = now.old().is_some_and(|(_, k)| k == Kind::Luks);
        let read = |d: &Disk, t: &Table| t.gpt || t.extended || luks || d.parts().count() > 0;
        let table = |d: &Disk| {
            let its = d.table.filter(|t| t.id != 0 && read(d, t));
            its.map(|t| (t.gpt, t.id))
        };
        // (A table with no partition says nothing of what was there.)
        let bare = now.slots.iter().all(|s| s.number == 0);
        let blind = (now.serial.is_none() || was.serial.is_none())
            && (table(now).is_none() || bare || table(was).is_none())
            && now.size == was.size;
        let ways = [
            all(&|was| now.serial.is_some() && now.serial == was.serial),
            all(&|was| table(now).is_some() && table(now) == table(was)),
            all(&holds),
            blind.then_some(own).into_iter().collect(),
        ];
        let first = ways.iter().find(|w| !w.is_empty()).cloned();
        [first.unwrap_or_default(), ways.concat()]
    }

    /// Whether anything on disk N of the machine was left out, an empty FAT
    /// too.
    fn touched(&self, n: usize) -> bool {
        let disk = &self.m.disks[n];
        let slots = disk.slots.iter().filter(|s| disk.shows(s));
        slots
            .map(|s| lost(self.m, &s.holds, true))
            .any(|(ids, closed)| closed || !ids.is_empty())
    }

    /// What the plan has to ask about at SLOT, which it calls NEW there, of a
    /// disk that is the machine's disks IS.
    fn asks(&self, slot: &Slot, new: &str, is: &[usize]) -> Vec<Names> {
        let mut out = Vec::new();
        if slot.over.is_some() {
            out.push(vec![new.to_string()]);
        }
        let thing = &slot.holds;
        if thing.is(Kind::empty) {
            return out;
        }
        // Where it was, and what each of those is called.
        let mut was: Vec<(usize, &Slot, String)> = Vec::new();
        for (n, disk) in self.m.disks.iter().enumerate() {
            let its = |s: &&Slot| s.holds.id() == thing.id();
            let known = disk.slots.iter().filter(|s| disk.shows(s));
            was.extend(known.filter(its).map(|s| (n, s, s.dev(&name("sd", n)))));
        }
        if was.is_empty() {
            // (What was in a container is on the partition itself by now.)
            let mut slots = self.m.disks.iter().flat_map(|d| &d.slots);
            if let Some(x) = slots.find_map(|s| find(self.m, &s.holds, thing.id())) {
                let ids = lost(self.m, x, true).0;
                out.extend(ids.iter().map(|&id| {
                    let mut names = self.named(id, None);
                    names.extend(thing.is(Kind::nameless).then(|| new.to_string()));
                    names
                }));
                return out;
            }
        }
        let here = |(n, s, _): &&(usize, &Slot, String)| s.start == slot.start && is.contains(n);
        let in_place: Vec<_> = was.iter().filter(here).cloned().collect();
        if thing.is(Kind::nameless) && in_place.is_empty() {
            // It, or another that says nothing and was there.
            let mut names = vec![new.to_string()];
            names.extend(self.named(thing.id(), None));
            names.extend(self.nameless(slot.start, is));
            out.push(names);
            return out;
        }
        if !in_place.is_empty() {
            was = in_place;
        }
        let states: Vec<_> = was
            .iter()
            .map(|(_, s, _)| lost(self.m, &s.holds, false))
            .collect();
        // Which disk is it?  Or what is left of it, where it was?  (No dump
        // says where a partition of a multipath disk is.)
        let path = slot.number > 0 && is.iter().any(|&n| n >= PATHS);
        let unsure = thing.is(Kind::nameless) && (is.len() > 1 || path || new.contains(':'));
        match (&was[..], &states[..]) {
            ([], _) => out.push(vec![new.to_string()]),
            ([(_, _, at)], [(ids, _)]) => out.extend(ids.iter().map(|&id| {
                let mut names = self.named(id, Some(at));
                names.extend(unsure.then(|| new.to_string()));
                names
            })),
            // One of several, and only some of them left out: which is it?
            _ if states.iter().all(|(ids, _)| ids.is_empty()) => {}
            _ => {
                let mut names = vec![new.to_string()];
                for (ids, _) in &states {
                    names.extend(ids.iter().flat_map(|&id| self.named(id, None)));
                }
                out.push(names);
            }
        }
        out
    }

    /// What a question may call each thing that says nothing and was at START
    /// of the machine's disks IS.
    fn nameless(&self, start: u32, is: &[usize]) -> Names {
        let slots = is.iter().flat_map(|&n| &self.m.disks[n].slots);
        let its = slots.filter(|s| s.start == start && s.holds.is(Kind::nameless));
        its.flat_map(|s| self.named(s.holds.id(), None)).collect()
    }

    /// What a question may call thing ID, or, where it is on AT, that.
    fn named(&self, id: u32, at: Option<&str>) -> Names {
        let names = self.open.called(id, at).into_iter().map(str::to_string);
        // (What is under a dataset goes with it.)
        names.chain(self.parent(id)).collect()
    }

    /// The names of pool ID's datasets.
    fn datasets(&self, id: u32) -> Names {
        let all = (0..3).flat_map(|n| self.open.called(id * 1000 + n, None));
        all.map(str::to_string).collect()
    }

    /// The left-out dataset that thing ID, one under it or on a volume of it,
    /// goes with.
    fn parent(&self, id: u32) -> Option<String> {
        fn within(m: &Machine, thing: &Thing, id: u32) -> Option<String> {
            match thing {
                Thing::Pool {
                    id: pool,
                    sets,
                    volume,
                } => {
                    let on = volume.as_deref();
                    let its = |x: &Thing| lost(m, x, true).0.contains(&id);
                    let under = id / 1000 == *pool || on.is_some_and(its);
                    if under && sets[0] != Set::Mounted {
                        Some(dataset(*pool, 0))
                    } else {
                        within(m, on?, id)
                    }
                }
                Thing::Open(_, x) => within(m, x, id),
                Thing::Group { volumes, .. } => volumes.iter().find_map(|(_, x)| within(m, x, id)),
                Thing::Half { .. } => within(m, &m.mirror.as_ref()?.holds, id),
                _ => None,
            }
        }
        let slots = self.m.disks.iter().flat_map(|d| &d.slots);
        slots.into_iter().find_map(|s| within(self.m, &s.holds, id))
    }

    /// What the kept layout marks as left out, for a report.
    fn marks(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut one = |d: &Value| {
            if let Some(mark) = d.get("left_out") {
                let held = mark.get_str("type").or(d.str_at(&["content", "type"]));
                let name = d.get_str("name").unwrap_or_default();
                out.push(format!("{name} {}", held.unwrap_or("-")));
            }
        };
        for list in ["disks", "md_arrays", "dm_devices"] {
            for d in self.kept.arr_at(&["storage", list]) {
                one(d);
                d.arr_at(&["partitions"]).iter().for_each(&mut one);
            }
        }
        let sets = self.kept.arr_at(&["storage", "zfs", "tools", "datasets"]);
        sets.iter().for_each(one);
        out
    }

    /// Whether load leaves disk N alone.
    fn idle(&self, n: usize) -> bool {
        let disks = self.kept.arr_at(&["storage", "disks"]);
        let d = disks
            .iter()
            .find(|d| d.get_str("name") == Some(&name("sd", n)));
        let none = |k: &str| d.is_none_or(|d| d.get(k).is_none_or(Value::is_null));
        none("partition_table") && none("content")
    }

    /// The plan of NOW, its partitions SHOWN on the rescue system, with
    /// ACCEPT's --accept-empty.
    fn check(&self, now: &Restore, shown: bool, accept: &[String]) -> Planned {
        let t = Tree::new("left-out-model-here");
        t.debian13()
            .file("/proc/self/mountinfo", "")
            .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
        for (n, disk) in now.disks.iter().enumerate() {
            disk.show(self.m, &t, &name("vd", n), shown);
        }
        let mut args = vec!["layout.json".to_string()];
        for (from, &to) in now.onto.iter().enumerate().filter(|(n, _)| !self.idle(*n)) {
            args.extend([
                "--map".into(),
                format!("{}={}", name("sd", from), name("vd", to)),
            ]);
            args.extend(["--erase".into(), format!("/dev/{}", name("vd", to))]);
        }
        for x in accept {
            args.extend(["--accept-empty".into(), x.clone()]);
        }
        args.extend(now.options.iter().map(ToString::to_string));
        let Ok(Parsed::Run(o)) = parse_args(&args) else {
            panic!("{args:?}");
        };
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        load::plan::check(&Layout::from_json(self.kept.clone()).unwrap(), &o, &sys)
    }

    /// The machine's disks whose targets that plan makes something anew on:
    /// all, or, of one stage, those that a step of it is on.
    fn erased(&self, now: &Restore, p: &Planned) -> Vec<usize> {
        let stage = match now.options[..] {
            ["--only", stage] => Stage::parse(stage),
            _ => None,
        };
        let on = |n: usize| {
            let step = |c: &Cmd| !c.argv.is_empty() && c.on.contains(&name("sd", n));
            stage.is_none_or(|s| p.built.stage(s).iter().any(step))
        };
        let disks = 0..self.m.disks.len();
        disks.filter(|&n| !self.idle(n) && on(n)).collect()
    }

    /// What it says.
    fn plan(&self, now: &Restore, shown: bool, accept: &[String]) -> Vec<Said> {
        self.said(&self.check(now, shown, accept))
    }

    fn said(&self, p: &Planned) -> Vec<Said> {
        let all = p.problems.iter().map(|x| {
            let (code, dev) = (x.code.as_str(), x.str_field("dev"));
            let dev = dev.or_else(|| x.str_field("lv")).unwrap_or_default();
            // It and those that come back empty with it.  (Load's other
            // questions have the kernel's names.)
            let (from, to) = match code {
                "only_copy" => ("bring ", " back EMPTY"),
                _ => ("make nothing on ", ";"),
            };
            let all = x.text.split(from).nth(1).and_then(|t| t.split(to).next());
            let all = all.unwrap_or_default().split(", ").chain([dev]);
            // (A dataset's with its size.)
            let all = all.filter_map(|d| d.split(" (").next());
            let called = |d: &str| {
                let called = self.open.called.get(d).filter(|_| code != "only_copy");
                called.map_or(d, |c| c).to_string()
            };
            Said {
                code,
                dev: dev.into(),
                names: all.map(called).collect(),
                text: x.text.clone(),
            }
        });
        all.filter(|x| !x.beside()).collect()
    }
}

/// A problem of a plan.
#[derive(Clone, Debug)]
struct Said {
    code: &'static str,
    /// What answers it, and all that a person knows it is about.
    dev: String,
    names: Names,
    text: String,
}

impl Said {
    /// A made-up machine has no boot loader, and a made-up rescue system no
    /// tools.
    fn beside(&self) -> bool {
        let boot = ["no initramfs generator", "boot loader unknown"];
        self.code == "tool_missing" || boot.iter().any(|x| self.text.contains(x))
    }

    fn asks(&self) -> bool {
        const ASK: [&str; 5] = [
            "only_copy",
            "fs_unrecognised",
            "lv_unread",
            "zfs_not_imported",
            "zfs_stale_pool",
        ];
        ASK.contains(&self.code)
    }

    /// Whether it says that something is on PLACE.
    fn on(&self, place: &str) -> bool {
        let said = self.text.split("copy off").next().unwrap_or_default();
        said.match_indices(place).any(|(at, _)| {
            let next = said[at + place.len()..].chars().next();
            !next.is_some_and(|c| c.is_ascii_alphanumeric() || c == ':')
                && !said[..at].ends_with(" of ")
        })
    }
}

/// What the plan calls each place of NOW that has a member of the new thing
/// ID.
fn all_new(now: &Restore, id: u32) -> Vec<String> {
    let mut out = Vec::new();
    for (n, disk) in now.disks.iter().enumerate() {
        let places = disk.places(&name("vd", n));
        // (What is over one is a thing of its own.)
        let its = places
            .into_iter()
            .filter(|(s, ..)| s.holds.id() == id && s.over.is_none());
        out.extend(its.map(|(.., new)| new));
    }
    out
}

/// What went wrong, by its kind: how often, and one of them.
type Wrong = BTreeMap<String, (usize, String)>;

/// How often something came up.
type Count = BTreeMap<&'static str, usize>;

/// The machine of SEED, all that happens to it, and what is wrong with it.
struct Round {
    seed: u64,
    wrong: Wrong,
    count: Count,
}

impl Round {
    fn add(&mut self, what: &'static str) {
        *self.count.entry(what).or_default() += 1;
    }

    fn wrong(&mut self, kind: String, eg: impl FnOnce() -> String) {
        let seed = self.seed;
        let one = self
            .wrong
            .entry(kind)
            .or_insert_with(|| (0, format!("seed {seed}: {}", eg())));
        one.0 += 1;
    }

    fn run(seed: u64, only: Option<usize>) -> Self {
        let mut round = Self {
            seed,
            wrong: Wrong::new(),
            count: Count::new(),
        };
        let (m, mut r) = Maker::made(seed);
        let (l, open) = m.dump();
        if special::refused(&l, &special::Live::default()).is_some() {
            round.add("setup refuses");
            return round;
        }
        // Every question answered with "leave it out".
        let mut left_out: Vec<LeftOut> = Vec::new();
        let kept = loop {
            let setup = Setup {
                left_out: &left_out,
                target_uuid: None,
            };
            let Some(i) = uncovered(&l, &setup).unwrap().into_iter().next() else {
                let stop = plan_restorable(&l, &setup).err().map(|s| s.text);
                let beside = |x: &str| {
                    x.contains("initramfs generator") || x.contains("boot loader unknown")
                };
                let stop = stop.iter().flat_map(|s| s.lines()).find(|x| !beside(x));
                if stop.is_some() || plan(&l, &setup).is_err() {
                    round.add("setup stops");
                    return round;
                }
                break stored(&l, &setup);
            };
            if left_out.iter().any(|x| x.id == i.id) {
                round.wrong("setup asks again".into(), || {
                    format!("{:?}, {}\n{}", i.id, i.why, m.shown())
                });
                return round;
            }
            left_out.push(LeftOut {
                id: i.id,
                path: i.path,
            });
        };
        let mut b = Backup {
            m: &m,
            open,
            asked: left_out.iter().map(LeftOut::shown).collect(),
            kept,
        };
        round.add("machine");
        let disks = b.kept.at_mut(&["storage", "disks"]);
        let disks = disks.and_then(Value::as_array_mut);
        for d in disks.into_iter().flatten().filter(|_| seed % 2 == 0) {
            // (As sfdisk writes it.)
            let guid = d.str_at(&["partition_table", "disk_guid"]);
            let guid = guid.map(str::to_uppercase);
            if let (Some(guid), Some(t)) = (guid, d.at_mut(&["partition_table"])) {
                t.put("disk_guid", guid);
            }
        }
        // (Load would stop at one, the targets wiped.  So it does where what is
        // on the disk is in use.)
        let in_use = |n: usize| m.disks[n].slots.iter().any(|s| used(&m, &s.holds));
        for n in (0..m.disks.len()).filter(|&n| b.touched(n) && !in_use(n)) {
            let disks = b.kept.arr_at(&["storage", "disks"]).iter();
            let mut its = disks.filter(|d| d.get_str("name") == Some(&name("sd", n)));
            let bare = |d: &Value| {
                let dos = d.str_at(&["partition_table", "type"]) == Some("dos");
                dos && d.arr_at(&["partitions"]).is_empty()
            };
            if let Some(d) = its.find(|d| bare(d)) {
                round.wrong("A TABLE WITHOUT PARTITIONS".into(), || {
                    format!("{}\n{}", m.shown(), d.pretty())
                });
            }
        }
        for n in (0..CHANGES).filter(|n| only.is_none_or(|x| x == *n)) {
            let Some((what, now)) = change(n, &mut r, &m, NEW) else {
                continue;
            };
            round.judge(&mut r, &b, &now, &format!("{what} ({n})"));
        }
        for _ in (0..CHANGES).filter(|_| only.is_none()) {
            let first = r.below(CHANGES);
            if let Some((what, now)) = two(&mut r, &m, first) {
                round.judge(&mut r, &b, &now, &what);
            }
        }
        let mut own = Random::new(seed + 1);
        for _ in (0..4).filter(|_| only.is_none_or(|x| x == COVERED)) {
            if let Some((what, now)) = change(COVERED, &mut own, &m, NEW) {
                round.judge(&mut own, &b, &now, &format!("{what} ({COVERED})"));
            }
            if let Some((what, now)) = two(&mut own, &m, COVERED) {
                round.judge(&mut own, &b, &now, &what);
            }
        }
        // A setup from before it asked about everything left out only what its
        // runs would be refused for.
        let mut before = Config::parse(&minimal()).unwrap();
        before.left_out = left_out;
        for x in before.left_out.clone() {
            let all = before.left_out.clone();
            before.left_out.retain(|l| l.id != x.id);
            if plan_run(&l, &before).is_err() {
                before.left_out = all;
            }
        }
        if plan_run(&l, &before).is_ok_and(|(_, again)| !again.is_empty()) {
            b.kept = of_run(&l, &before);
            b.asked = before.left_out.iter().map(LeftOut::shown).collect();
            for n in [0, 3, 22] {
                if let Some((what, now)) = change(n, &mut r, &m, NEW) {
                    round.add("older setup");
                    round.judge(&mut r, &b, &now, &format!("{what} ({n}), an older setup"));
                }
            }
        }
        round
    }

    /// Whether the plan of NOW asks about what it has to, and nothing else.
    #[allow(clippy::too_many_lines, reason = "one check after the other")]
    fn judge(&mut self, r: &mut Random, b: &Backup<'_>, now: &Restore, what: &str) {
        let shown = r.yes(70);
        let planned = b.check(now, shown, &[]);
        let said = b.said(&planned);
        let eg = |x: &str| {
            let disks: Vec<String> = (0..)
                .zip(&now.disks)
                .map(|(n, d)| {
                    let holds = |s: &Slot| {
                        format!(
                            "{}@{} {:?}{}",
                            s.number,
                            s.start,
                            s.holds,
                            s.over.map_or("", |_| " + ext4")
                        )
                    };
                    let slots: Vec<String> = d.slots.iter().map(holds).collect();
                    let remains: Vec<String> = d.remains.iter().map(holds).collect();
                    format!(
                        "  {} is {}, {:?}, {:?}, stale {:?}: {slots:?} remains {remains:?}",
                        name("vd", n),
                        name("sd", n),
                        d.serial,
                        d.table,
                        d.stale
                    )
                })
                .collect();
            let asks: Vec<String> = said
                .iter()
                .map(|s| format!("  [{}] {}: {}", s.code, s.dev, s.text))
                .collect();
            format!(
                "{what}: {x}\n{}\n  left out: {}\n  marked: {}\n{}\n{}",
                b.m.shown(),
                b.asked.join(", "),
                b.marks().join(", "),
                disks.join("\n"),
                asks.join("\n"),
            )
        };
        if let Some(no) = said.iter().find(|x| !x.asks()) {
            // (A group is on a disk that stays, too; and load makes no GELI
            // and no bcache, which an older setup doesn't leave out.)
            let known: &[&str] = if what.ends_with("an older setup") {
                &["unsupported", "other"]
            } else {
                &["duplicate_vg"]
            };
            if !known.contains(&no.code) {
                self.wrong(format!("REFUSED {what}: {}", no.code), || eg(&no.text));
            }
            self.add("plan refused");
            return;
        }
        self.add("plan");
        // What it has to ask about, what it may, and where it has nothing to
        // ask.
        let (mut asks, mut quiet): (Vec<(Names, String)>, Vec<String>) = (Vec::new(), Vec::new());
        let mut may = Names::new();
        let targets = b.erased(now, &planned).into_iter();
        for (from, to) in targets.map(|n| (n, now.onto[n])) {
            let disk = &now.disks[to];
            let [first, all] = b.are(disk, from);
            let judged = all.iter().any(|&n| b.touched(n));
            // An old signature of all of it.  (Pools have a label at their
            // start, too.)  The dump has that of an MBR's disk, and of no
            // GPT's; it is nothing of its own beside a partition in use.
            let stale = disk.old().filter(|(_, k)| judged && *k != Kind::Pool);
            let its = |&&n: &&usize| {
                let was = &b.m.disks[n];
                was.table.is_some_and(|t| !t.gpt) && was.stale == stale
            };
            let mut known: Vec<usize> = first.iter().filter(its).copied().collect();
            if known.is_empty() {
                known = (0..b.m.disks.len()).filter(|n| its(&n)).collect();
            }
            let in_use = |s: &Slot| used(b.m, &s.holds);
            let in_use = known.iter().any(|&n| b.m.disks[n].slots.iter().any(in_use));
            let old = stale.is_some() && !in_use;
            if old && known.is_empty() {
                let place = format!("/dev/{}", name("vd", to));
                asks.push((vec![place.clone()], place));
            } else if old {
                may.extend(known.iter().map(|&n| name("sd", n)));
            }
            let disks = first.iter().map(|&n| &b.m.disks[n]);
            let was = disks.flat_map(|d| d.slots.iter().filter(|s| d.shows(s)));
            let was: Vec<&Slot> = was.collect();
            // (Those of logical partitions that are gone.  With no partition
            // left they are something that is on the disk, but where the
            // machine's disk had one.)
            let tables = if disk.logical() {
                Vec::new()
            } else {
                disk.chain()
            };
            let mut its = first.iter().filter_map(|&n| b.m.disks[n].table);
            if disk.slots.is_empty() && !tables.is_empty() && !its.any(|t| t.extended) {
                may.push(format!("/dev/{}", name("vd", to)));
            }
            // (An old signature may outlive what is over it, and tell whose
            // disk this is.)
            let mut told = false;
            for old in &disk.remains {
                if disk.slots.iter().any(|s| s.start == old.start) {
                    may.extend(b.asks(old, "", &all).concat());
                    let is = |s: &Slot| s.holds.id() == old.holds.id();
                    let mut disks = (0..).zip(&b.m.disks);
                    told |= disks.any(|(n, d)| b.touched(n) && d.slots.iter().any(is));
                }
            }
            for (slot, place, new) in disk.places(&name("vd", to)) {
                if judged && new.contains(':') {
                    let on = format!("/dev/{}", name("vd", to));
                    let others = was.iter().filter(|s| s.start != slot.start);
                    for s in others.filter(|s| s.has(slot.start) || slot.has(s.start)) {
                        may.push(format!("{on}:{}", s.start / disk.unit));
                        may.extend(b.nameless(s.start, &first));
                    }
                    // (No table says that anything is there.)
                    if was.iter().all(|s| s.start != slot.start) {
                        may.push(on);
                        continue;
                    }
                }
                // (One question for all the members of one new thing.)
                let one = matches!(slot.holds, Thing::Half { .. } | Thing::Btrfs { .. });
                if !judged {
                    if told {
                        may.push(new);
                    } else {
                        quiet.extend((!one).then_some(place));
                    }
                    continue;
                }
                let its = b.asks(slot, &new, &first).into_iter().map(|mut names| {
                    if slot.holds.several() && names.contains(&new) {
                        names.extend(all_new(now, slot.holds.id()));
                    }
                    names
                });
                let mut its: Vec<Names> = its.collect();
                let mut others = b.asks(slot, &new, &all).concat();
                if slot.holds.is(Kind::nameless) {
                    others.extend(b.nameless(slot.start, &all));
                }
                if new.contains(':') && tables.iter().any(|(at, _)| slot.has(*at)) {
                    others.push(new.clone());
                }
                // (It is random bytes, and nothing lost.  Or it may be a part
                // of what is on the whole disk, but where such a thing was.)
                // Behind an MBR it is a boot loader.
                let mbr = disk.table.is_some_and(|t| !t.gpt);
                if slot.number == 0 && slot.holds.is(Kind::vague) && mbr {
                    others.extend(its.drain(..).flatten().chain([new.clone()]));
                }
                let there = was
                    .iter()
                    .any(|s| s.start == slot.start && s.holds.id() == slot.holds.id());
                let part = !there && slot.holds.is(Kind::nameless) && new.contains(':');
                let on = |s: &Slot| s.number == 0 && !s.holds.is(Kind::vague);
                let whole = old || disk.slots.iter().any(on);
                if slot.holds.is(|k| k == Kind::RandomSwap) || part && whole {
                    others.extend(its.drain(..).flatten().chain([new.clone()]));
                }
                // What is on a mirror is in front of a superblock at the end,
                // which is lost under the next partition, as is a FAT's root
                // directory.
                let on = b.m.mirror.as_ref().filter(|a| a.at > ROOM / 2);
                let half = matches!(slot.holds, Thing::Half { .. });
                if let (true, Some(on)) = (half, on) {
                    let ids = lost(b.m, &on.holds, true).0;
                    others.extend(ids.iter().flat_map(|&id| b.named(id, None)));
                }
                let next = disk.slots.iter().any(|s| slot.has(s.start));
                let gone = half && on.is_some() || slot.holds.is(|k| k == Kind::EmptyFat);
                if next && new.contains(':') && gone {
                    others.extend(its.drain(..).flatten().chain([new.clone()]));
                    others.extend(b.named(slot.holds.id(), None));
                }
                if its.is_empty() && others.is_empty() && !one {
                    quiet.push(place.clone());
                }
                may.extend(others);
                asks.extend(its.into_iter().map(|names| (names, place.clone())));
            }
        }
        quiet.retain(|p| !may.contains(p));
        let only = |x: &&Said| x.code == "only_copy";
        for (names, place) in &asks {
            let mut its = said
                .iter()
                .filter(|x| names.iter().any(|n| x.names.contains(n)));
            self.add("asked");
            if its.clone().next().is_none() {
                self.wrong(format!("NOT ASKED {what}"), || {
                    eg(&format!("{names:?} at {place}"))
                });
            } else if its.all(|x| x.code == "only_copy" && !x.on(place)) {
                self.wrong(format!("NOT SAID WHERE {what}"), || {
                    eg(&format!("{names:?} at {place}"))
                });
            }
        }
        for x in said.iter().filter(only) {
            if !may.contains(&x.dev) && !asks.iter().any(|(names, _)| names.contains(&x.dev)) {
                self.wrong(format!("ASKED FOR NOTHING {what}"), || eg(&x.dev));
            } else if let Some(place) = quiet.iter().find(|p| x.on(p)) {
                self.wrong(format!("NOTHING IS LOST THERE {what}"), || {
                    eg(&format!("{} at {place}", x.dev))
                });
            }
        }
        // One thing is one question, with all its parts and what goes with
        // it.  (What the next partition cut off may say no more what it is.)
        let slots = b.m.disks.iter().chain(&now.disks).flat_map(|d| &d.slots);
        let part = |s: &&Slot| matches!(s.holds, Thing::Btrfs { .. } | Thing::Half { .. });
        let parts: BTreeSet<u32> = slots.filter(part).map(|s| s.holds.id()).collect();
        for id in b.m.once().into_iter().chain(parts.iter().copied()) {
            let its = b.open.called(id, None).into_iter().map(str::to_string);
            let mut names: Names = its.chain(b.datasets(id)).collect();
            if parts.contains(&id) {
                names.extend(all_new(now, id).into_iter().filter(|x| !x.contains(':')));
            }
            let its = said.iter().filter(only).filter(|x| names.contains(&x.dev));
            if its.count() > 1 {
                self.wrong(format!("TWO QUESTIONS {what}"), || eg(&names.join(", ")));
            }
        }
        let mut devs: Vec<String> = said.iter().map(|x| x.dev.clone()).collect();
        let all = devs.len();
        devs.sort();
        devs.dedup();
        if devs.len() != all {
            self.wrong(format!("ONE NAME TWICE {what}"), || {
                eg(&format!("{devs:?}"))
            });
        }
        if devs.is_empty() {
            return;
        }
        // One yes answers one question; one to each answers them all.
        let one = devs[r.below(devs.len())].clone();
        let after = b.plan(now, shown, std::slice::from_ref(&one));
        let mut left: Vec<&str> = after.iter().map(|x| x.dev.as_str()).collect();
        left.sort_unstable();
        // (Any device of a pool that wasn't imported answers for it, and then
        // it may be asked about by the name of another.)
        let pool = |x: &Said| x.code == "zfs_not_imported" && x.dev != one && x.on(&one);
        if left != devs.iter().filter(|d| **d != one).collect::<Vec<_>>() && !said.iter().any(pool)
        {
            self.wrong(format!("AFTER ONE YES {what}"), || {
                eg(&format!("{one}: {left:?}"))
            });
        }
        let after = b.plan(now, shown, &devs);
        if let Some(x) = after.first() {
            self.wrong(format!("AFTER EVERY YES {what}"), || {
                eg(&format!("[{}] {}", x.code, x.text))
            });
        }
    }
}

/// The rounds of SEEDS: what is wrong, and what there was.
fn rounds(seeds: &[u64], only: Option<usize>) -> (Wrong, Count) {
    let (mut wrong, mut count) = (Wrong::new(), Count::new());
    let next = AtomicUsize::new(0);
    let lane = || {
        let of = || seeds.get(next.fetch_add(1, Ordering::Relaxed));
        let all = std::iter::from_fn(of);
        all.map(|seed| Round::run(*seed, only)).collect::<Vec<_>>()
    };
    let mut done: Vec<Round> = std::thread::scope(|s| {
        let lanes = std::thread::available_parallelism().map_or(4, usize::from);
        let running: Vec<_> = (0..lanes).map(|_| s.spawn(lane)).collect();
        let done = running.into_iter().flat_map(|r| r.join().unwrap());
        done.collect()
    });
    done.sort_by_key(|r| r.seed);
    for round in done {
        for (kind, (n, eg)) in round.wrong {
            wrong.entry(kind).or_insert((0, eg)).0 += n;
        }
        for (what, n) in round.count {
            *count.entry(what).or_default() += n;
        }
    }
    (wrong, count)
}

fn report(wrong: &Wrong) -> String {
    let lines = wrong
        .iter()
        .map(|(kind, (n, eg))| format!("{n:5} {kind}\n{eg}\n"));
    lines.collect::<Vec<_>>().concat()
}

#[test]
fn all_that_no_backup_has_is_asked_about() {
    let (wrong, count) = rounds(&SEEDS, None);
    assert!(wrong.is_empty(), "{count:?}\n{}", report(&wrong));
    println!("{count:?}");
}

/// `LEFT_OUT_SEEDS=1000..3000 LEFT_OUT_CHANGE=6 cargo test --lib -- --ignored --nocapture`.
#[test]
#[ignore = "long: thousands of machines"]
fn all_that_no_backup_has_is_asked_about_at_length() {
    let env = |k: &str| std::env::var(k).ok();
    let seeds = env("LEFT_OUT_SEEDS").unwrap_or_else(|| "1000..3000".into());
    let (from, to) = seeds.split_once("..").unwrap();
    let only = env("LEFT_OUT_CHANGE").and_then(|n| n.parse().ok());
    let seeds: Vec<u64> = (from.parse().unwrap()..to.parse().unwrap()).collect();
    let (wrong, count) = rounds(&seeds, only);
    println!("{count:?}\n{}", report(&wrong));
    assert!(wrong.is_empty());
}
