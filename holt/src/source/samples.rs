//! Where the disks of a RAID1 are compared before they are opened as one
//! (`halves`, QA 25, docs/design/stick-stacks.md).

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use crate::bytes::{ByteSource, be16, be32, le16, le32, le64, u8_at};
use crate::fatfs::used::used;
use crate::json::Value;
use crate::probe::lvm;
use std::cell::RefCell;

/// Part of a device: where it starts, and its length.
pub(super) type Stretch = (u64, u64);

/// How much is read at one place: a hard disk takes as long to get there.
const PLACE: u64 = 1 << 20;

/// In how many places the disks of an array are compared, shared out by size
/// over the volumes on it, and in how many more each volume is, however small.
const PLACES: u64 = 512;
const MORE: u64 = 64;

/// Why a big one can't be: as of LUKS, and of an XFS whose log is empty.
const UNSEEN: &str = "where its files are can't be seen";
const UNSAID: &str = "the log of its XFS doesn't say when that was last written to";

/// A device of which the last few places that were read are kept: what a file
/// system says of itself is a few bytes at a time, many of them in one place.
pub(super) struct Kept<'a> {
    device: &'a dyn ByteSource,
    last: RefCell<Vec<(u64, Vec<u8>)>>,
}

impl<'a> Kept<'a> {
    pub(super) fn new(device: &'a dyn ByteSource) -> Self {
        let last = RefCell::default();
        Self { device, last }
    }

    /// What is in the place START, from AT up to END.
    fn within(&self, start: u64, at: u64, end: u64) -> Option<Vec<u8>> {
        let mut last = self.last.borrow_mut();
        let place = if let Some(i) = last.iter().position(|p| p.0 == start) {
            last.remove(i)
        } else {
            if last.len() >= 16 {
                last.remove(0);
            }
            let len = usize::try_from(PLACE).ok()?;
            (start, self.device.read_at(start, len))
        };
        let of = |at: u64| usize::try_from(at.checked_sub(start)?).ok();
        let got = place.1.get(of(at)?..of(end)?).map(<[u8]>::to_vec);
        last.push(place);
        got
    }
}

impl ByteSource for Kept<'_> {
    fn size(&self) -> u64 {
        self.device.size()
    }
    fn read_at(&self, at: u64, len: usize) -> Vec<u8> {
        let end = at.saturating_add(len as u64).min(self.size());
        let (mut from, mut got) = (at, Vec::new());
        while len as u64 <= PLACE && from < end {
            let start = from.saturating_sub(from % PLACE);
            let to = end.min(start.saturating_add(PLACE));
            // (Of a place with a bad sector a disk gives nothing.)
            let Some(some) = self.within(start, from, to) else {
                break;
            };
            got.extend(some);
            from = to;
        }
        if from < end {
            return self.device.read_at(at, len);
        }
        got
    }
}

/// What is compared by itself: a partition or, in LVM, a logical volume.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Volume {
    /// Where on the partition it is.
    pub(super) extents: Vec<Stretch>,
    /// What it holds.
    pub(super) kind: String,
    /// When that says it was last written to (`halves::when`).
    pub(super) when: Option<u64>,
}

impl Volume {
    pub(super) fn size(&self) -> u64 {
        size(&self.extents)
    }
}

fn size(extents: &[Stretch]) -> u64 {
    extents.iter().fold(0, |n, e| n.saturating_add(e.1))
}

/// In how many places to compare each of an array's volumes, which have these
/// SIZES (`places` takes half as many again).  At one a hard disk takes 22 ms,
/// 15 of them to get there: 19 seconds for one volume, and no more than some
/// 30 for any number of them.  To see what is on a volume takes a few places
/// too, so there are fewer to compare where there are many.
pub(super) fn shares(sizes: &[u64]) -> Vec<u64> {
    let n = sizes.len() as u64;
    let more = (4 * MORE).checked_div(n).unwrap_or(0).min(MORE);
    let less = n.saturating_sub(1).saturating_mul(6);
    let by_size = PLACES.saturating_sub(less);
    let all = sizes.iter().fold(0u64, |n, size| n.saturating_add(*size));
    let share = |size: &u64| {
        let share = by_size.saturating_mul(*size).checked_div(all);
        share.unwrap_or(0).saturating_add(more)
    };
    sizes.iter().map(share).collect()
}

/// Where to compare PART, on which these VOLUMES are, each in N places: all of
/// it, where that takes no longer than N and a half as many apart do, else so
/// many of those where it notes what changes, and where its files are.  In
/// order, and nothing twice.  Or why not, of a bigger one in which that can't
/// be seen, as in LUKS: few of its blocks change, so what a copy left out would
/// mostly lie between the places.
pub(super) fn places(
    part: &dyn ByteSource,
    volumes: &[(&Volume, u64)],
) -> Result<Vec<Stretch>, &'static str> {
    let mut all = Vec::new();
    let mut each = volumes.iter().map(|(v, n)| {
        let on = On {
            device: part,
            extents: &v.extents,
        };
        let within = within(&on, v, *n)?;
        all.extend(within.into_iter().flat_map(|(at, len)| on.at(at, len)));
        Ok(())
    });
    if let Err(why) = each.try_for_each(|x| x) {
        // (LVM on a small partition: that whole, whatever is in it.)
        let whole = volumes.iter().fold(0u64, |n, v| n.saturating_add(v.1));
        let whole = whole.saturating_mul(3);
        if part.size().div_ceil(PLACE) > whole {
            return Err(why);
        }
        all = spread(&[(0, part.size())], whole);
    }
    all.sort_unstable();
    let mut done = 0;
    all.retain_mut(|(at, len)| {
        let end = at.saturating_add(*len).min(part.size());
        *at = done.max(*at);
        *len = end.saturating_sub(*at);
        done = done.max(end);
        *len > 0
    });
    Ok(all)
}

/// The same of one VOLUME, which is read through DEVICE, in any order.
fn within(device: &dyn ByteSource, volume: &Volume, n: u64) -> Result<Vec<Stretch>, &'static str> {
    let all = [(0, device.size())];
    // What a hard disk reads in one go while it gets to N places and a half.
    let whole = n.saturating_mul(3);
    let places = match volume.kind.as_str() {
        // (systemd-boot writes a random seed to the disk it starts from, and
        // the system then a new one, elsewhere: what is free may differ.)
        "vfat" => Some(used(device).map_or_else(|_| spread(&all, n), |u| spread(&u.spans, n))),
        _ if device.size().div_ceil(PLACE) <= whole => Some(spread(&all, whole)),
        "ext2" | "ext3" | "ext4" => ext(device, n),
        // (Nor does one whose log is empty tell whether it was in use since.)
        "xfs" if volume.when.is_none() => return Err(UNSAID),
        "xfs" => xfs(device, n),
        "btrfs" => btrfs(device, n),
        "crypto_LUKS" | "LVM2_member" => None,
        // (What this program doesn't open.)
        _ => Some(spread(&all, n)),
    };
    places.ok_or(UNSEEN)
}

/// What is in some EXTENTS of a device, one after the other.
pub(super) struct On<'a> {
    pub(super) device: &'a dyn ByteSource,
    pub(super) extents: &'a [Stretch],
}

impl On<'_> {
    /// Where on the device its LEN bytes at AT are.
    fn at(&self, at: u64, len: u64) -> Vec<Stretch> {
        let (mut skip, mut left) = (at, len);
        let mut on = Vec::new();
        for &(start, size) in self.extents {
            let n = size.saturating_sub(skip).min(left);
            if n > 0 {
                on.push((start.saturating_add(skip), n));
            }
            skip = skip.saturating_sub(size);
            left = left.saturating_sub(n);
        }
        on
    }
}

impl ByteSource for On<'_> {
    fn size(&self) -> u64 {
        size(self.extents)
    }
    fn read_at(&self, at: u64, len: usize) -> Vec<u8> {
        let mut got = Vec::new();
        for (at, len) in self.at(at, len as u64) {
            let len = usize::try_from(len).unwrap_or(0);
            let b = self.device.read_at(at, len);
            let short = b.len() < len;
            got.extend(b);
            if short {
                break;
            }
        }
        got
    }
}

/// The extents of each logical volume on PART, an LVM physical one.  None where
/// its metadata doesn't say where what is in them is, as of those in a thin
/// pool or on another physical volume too, or of too many.
pub(super) fn volumes(part: &dyn ByteSource) -> Option<Vec<Vec<Stretch>>> {
    let pv = lvm::probe(part)?;
    let vg = pv.extra?;
    let int = |v: &Value, key| v.get(key).and_then(Value::as_u64);
    let extent = int(&vg, "extent_size_bytes")?;
    let own = |v: &&Value| v.get("id").and_then(Value::as_str) == pv.uuid.as_deref();
    let own = vg.get("physical_volumes")?.as_array()?.iter().find(own)?;
    let (name, first) = (own.get("name")?, int(own, "pe_start_bytes")?);
    let mut volumes = Vec::new();
    for lv in vg.get("logical_volumes")?.as_array()? {
        let (mut extents, mut away) = (Vec::new(), false);
        for seg in lv.get("segments")?.as_array()? {
            let len = int(seg, "extent_count")?.checked_mul(extent)?;
            match seg.get("stripes")?.as_array()?.as_slice() {
                [on, at] if on == name => {
                    let at = at.as_u64()?.checked_mul(extent)?;
                    extents.push((at.checked_add(first)?, len));
                }
                on if on.contains(name) => return None,
                _ => away = true,
            }
        }
        if extents.is_empty() {
            continue;
        }
        if away || volumes.len() >= 64 {
            return None;
        }
        volumes.push(extents);
    }
    Some(volumes)
}

/// Some N places, evenly over STRETCHES; all of them where there are no more.
fn spread(stretches: &[Stretch], n: u64) -> Vec<Stretch> {
    let places = |s: &Stretch| s.1.div_ceil(PLACE);
    let all = stretches.iter().map(places).fold(0, u64::saturating_add);
    let step = all.div_ceil(n.max(1)).max(1);
    let mut taken = Vec::new();
    // Which of the next stretch's places is the next to take.
    let mut next = 0u64;
    for s in stretches {
        while next < places(s) {
            let at = next.saturating_mul(PLACE);
            taken.push((s.0.saturating_add(at), PLACE.min(s.1.saturating_sub(at))));
            next = next.saturating_add(step);
        }
        next = next.saturating_sub(places(s));
    }
    taken
}

/// Some N of the places NOTES, where a file system notes each file that comes,
/// goes or changes, and half as many of what is in use, or more where the notes
/// are fewer.
fn both(mut notes: Vec<Stretch>, used: &[Stretch], n: u64) -> Vec<Stretch> {
    // What lies together is one.
    notes.sort_unstable();
    let mut apart: Vec<Stretch> = Vec::new();
    for (at, len) in notes {
        let far = |s: &Stretch| at.saturating_sub(s.0);
        match apart.last_mut().filter(|s| far(s) <= s.1) {
            Some(s) => s.1 = s.1.max(far(s).saturating_add(len)),
            None => apart.push((at, len.max(PLACE))),
        }
    }
    let notes = spread(&apart, n);
    let rest = n.saturating_add(n / 2).saturating_sub(notes.len() as u64);
    [notes, spread(used, rest)].concat()
}

/// Some places of an ext file system: its block groups' bitmaps and the inodes
/// in use, and what is in use of each group.  Of a group's blocks and inodes,
/// those in use are taken to be the first.  None where the groups' descriptors
/// aren't all at its start (`meta_bg`).
fn ext(part: &dyn ByteSource, n: u64) -> Option<Vec<Stretch>> {
    let sb = part.read_exact_at(1024, 1024)?;
    let block = 1024u64.checked_shl(le32(&sb, 24))?;
    let (first, per) = (u64::from(le32(&sb, 20)), u64::from(le32(&sb, 32)));
    let (inodes, inode) = (u64::from(le32(&sb, 40)), u64::from(le16(&sb, 88)));
    let features = le32(&sb, 96);
    // (64bit: a high half further on.)
    let wide = features & 0x80 != 0;
    let long = |b: &[u8], low, high| {
        let high = if wide { u64::from(le32(b, high)) } else { 0 };
        u64::from(le32(b, low)) | high << 32
    };
    let short = |b: &[u8], low, high| {
        let high = if wide { u64::from(le16(b, high)) } else { 0 };
        u64::from(le16(b, low)) | high << 16
    };
    let blocks = long(&sb, 4, 336).checked_sub(first).filter(|&n| n > 0)?;
    let size = if wide { le16(&sb, 254) } else { 32 };
    if features & 0x10 != 0 || per == 0 || size < 32 {
        return None;
    }
    let len = blocks.div_ceil(per).checked_mul(size.into())?;
    let len = usize::try_from(len).ok().filter(|&n| n < 1 << 26)?;
    let table = part.read_exact_at(first.checked_add(1)?.checked_mul(block)?, len)?;
    let (mut notes, mut used) = (Vec::new(), Vec::new());
    for (no, group) in (0u64..).zip(table.chunks_exact(size.into())) {
        let at = |low, high| long(group, low, high).checked_mul(block);
        notes.extend([(at(0, 32)?, block), (at(4, 36)?, block)]);
        let taken = inodes.saturating_sub(short(group, 14, 46));
        if taken > 0 {
            notes.push((at(8, 40)?, taken.checked_mul(inode)?));
        }
        let start = no.checked_mul(per)?;
        let taken = blocks.checked_sub(start)?.min(per);
        let taken = taken.saturating_sub(short(group, 12, 44));
        let start = start.checked_add(first)?.checked_mul(block)?;
        used.push((start, taken.checked_mul(block)?));
    }
    Some(both(notes, &used, n))
}

/// Some places of an XFS: the start of each of its allocation groups (of some,
/// where a small one was made big and has many), which says what is free there;
/// its inodes; and what is in use of each group, taken to be its start.
fn xfs(part: &dyn ByteSource, n: u64) -> Option<Vec<Stretch>> {
    let sb = part.read_exact_at(0, 512)?;
    let block = u64::from(be32(&sb, 4));
    let group = u64::from(be32(&sb, 84)).checked_mul(block)?;
    let groups = Some(be32(&sb, 88)).filter(|n| (1..=1 << 20).contains(n))?;
    // (To look at one takes a hard disk as long as to compare a place or two,
    // and so does each block of its inodes' tree.)
    let some = u32::try_from(n / 8).ok()?.max(4);
    let step = groups.div_ceil(some);
    let each = n.div_ceil(u64::from(groups.div_ceil(step)).saturating_mul(4));
    let (mut starts, mut notes, mut used) = (Vec::new(), Vec::new(), Vec::new());
    let mut taken = 0;
    for no in 0..groups {
        let start = group.checked_mul(no.into())?;
        let mut first = 0;
        if no.checked_rem(step) == Some(0) {
            let free = part.read_exact_at(start.checked_add(be16(&sb, 102).into())?, 64)?;
            let blocks = be32(&free, 12).checked_sub(be32(&free, 52));
            let blocks = blocks.filter(|_| free.starts_with(b"XAGF"))?;
            taken = u64::from(blocks).checked_mul(block)?;
            starts.push((start, PLACE));
            first = PLACE;
            let inodes = xfs_inodes(part, &sb, start, each)?.into_iter();
            notes.extend(inodes.filter(|x| x.0.saturating_sub(start) >= first));
        }
        // (Of one that isn't looked at, as much as of the last that was.)
        used.push((start.checked_add(first)?, taken.saturating_sub(first)));
    }
    // (`both` takes half as many again.)
    let n = n.saturating_sub((starts.len() as u64).saturating_mul(2) / 3);
    Some([starts, both(notes, &used, n)].concat())
}

/// Where the allocation group at START of an XFS with the superblock SB has
/// inodes, 64 in each place: all that the first level of their tree with N or
/// more names, or else its last.
fn xfs_inodes(part: &dyn ByteSource, sb: &[u8], start: u64, n: u64) -> Option<Vec<Stretch>> {
    let size = usize::try_from(be32(sb, 4)).ok().filter(|&n| n <= 65536)?;
    let inode = u64::from(be16(sb, 104));
    let at = |block: u32| {
        let at = u64::from(block).checked_mul(size as u64)?;
        at.checked_add(start)
    };
    let head = start.checked_add(u64::from(be16(sb, 102)).checked_mul(2)?)?;
    let head = part.read_exact_at(head, 32)?;
    if !head.starts_with(b"XAGI") {
        return None;
    }
    let mut blocks = vec![be32(&head, 20)];
    for height in (0..be32(&head, 24).min(9)).rev() {
        let (mut first, mut below) = (Vec::new(), Vec::new());
        for no in blocks {
            let b = part.read_exact_at(at(no)?, size)?;
            // (Its header is longer where it has a checksum.)
            let rows = match b.get(..4)? {
                b"IABT" => b.get(16..)?,
                b"IAB3" => b.get(56..)?,
                _ => return None,
            };
            if u32::from(be16(&b, 4)) != height {
                return None;
            }
            let n = usize::from(be16(&b, 6));
            if height == 0 {
                first.extend(rows.chunks_exact(16).take(n).map(|r| be32(r, 0)));
                continue;
            }
            // One half has room for keys, the other for their blocks.
            let (keys, nos) = rows.split_at(rows.len() / 2);
            first.extend(keys.chunks_exact(4).take(n).map(|k| be32(k, 0)));
            below.extend(nos.chunks_exact(4).take(n).map(|b| be32(b, 0)));
        }
        if height == 0 || first.len() as u64 >= n {
            let bits = u32::from(u8_at(sb, 123));
            let place = |no: u32| {
                let block = no.checked_shr(bits)?;
                let within = u64::from(no.checked_sub(block.checked_shl(bits)?)?);
                let at = at(block)?.checked_add(within.checked_mul(inode)?)?;
                Some((at, inode.checked_mul(64)?))
            };
            return first.into_iter().map(place).collect();
        }
        blocks = below;
    }
    None
}

/// Some places of a btrfs: all over it; the copies of its superblock; and in
/// what it has taken of the device, which it does from the start on.
fn btrfs(part: &dyn ByteSource, n: u64) -> Option<Vec<Stretch>> {
    let sb = part.read_exact_at(0x10000, 4096)?;
    let copies = [(64 << 20, 4096), (256 << 30, 4096)];
    let half = n.div_ceil(2);
    let used = [(0, le64(&sb, 0xd9))];
    Some(
        [
            spread(&[(0, part.size())], half),
            copies.into(),
            spread(&used, half),
        ]
        .concat(),
    )
}

#[cfg(test)]
pub(super) mod sample {
    use super::super::logged::sample::{inode, record};
    use crate::bytes::{ByteSource, MemSource};
    use std::sync::{Arc, Mutex};

    /// A big device: zeros but for some bytes at some places.  Notes where it
    /// is read.
    #[derive(Clone)]
    pub(crate) struct Big {
        pub(crate) size: u64,
        pub(crate) has: Vec<(u64, Vec<u8>)>,
        pub(crate) reads: Arc<Mutex<Vec<(u64, usize)>>>,
    }

    impl ByteSource for Big {
        fn size(&self) -> u64 {
            self.size
        }
        fn read_at(&self, at: u64, len: usize) -> Vec<u8> {
            self.reads.lock().unwrap().push((at, len));
            let room = |n: u64| usize::try_from(n).unwrap_or(usize::MAX);
            let mut b = vec![0; len.min(room(self.size.saturating_sub(at)))];
            for (from, bytes) in &self.has {
                let (skip, into) = (at.saturating_sub(*from), from.saturating_sub(at));
                let part = MemSource(bytes.clone()).read_at(skip, len);
                let there = b.iter_mut().skip(room(into));
                there.zip(part).for_each(|(x, y)| *x = y);
            }
            b
        }
    }

    /// What an ext4 starts with whose block GROUPS are 128 MiB, with a half
    /// of the first TAKEN in use.  Each 16 keep their bitmaps together, and
    /// their inodes, of which the first of those has 6000 in use.
    #[allow(clippy::arithmetic_side_effects)]
    pub(crate) fn ext4(groups: u32, taken: u32) -> Vec<u8> {
        let mut img = crate::probe::ext::sample::image(0x4, 0x2c2, 0x46b, "root");
        img.resize(4096, 0);
        // (A low half here, a high one further on.)
        let blocks = (u64::from(groups) * 32768).to_le_bytes();
        img[1024 + 4..][..4].copy_from_slice(&blocks[..4]);
        img[1024 + 336..][..4].copy_from_slice(&blocks[4..]);
        img[1024 + 40..][..4].copy_from_slice(&8192u32.to_le_bytes());
        img[1024 + 88..][..2].copy_from_slice(&256u16.to_le_bytes());
        img[1024 + 254] = 64;
        for no in 0..groups {
            let (of, no_in) = (u64::from(no / 16 * 16) * 32768 + 1250, u64::from(no % 16));
            let mut group = [0; 64];
            for (field, at) in [(0, no_in), (4, 16 + no_in), (8, 32 + 512 * no_in)] {
                let at = (of + at).to_le_bytes();
                group[field..][..4].copy_from_slice(&at[..4]);
                group[32 + field..][..4].copy_from_slice(&at[4..]);
            }
            let free = if no < taken { 16384u16 } else { 32768 };
            let inodes = if no < taken && no_in == 0 {
                2192u16
            } else {
                8192
            };
            group[12..14].copy_from_slice(&free.to_le_bytes());
            group[14..16].copy_from_slice(&inodes.to_le_bytes());
            img.extend(group);
        }
        img
    }

    /// The start of an XFS whose GROUPS are of BLOCKS each, and that of its
    /// log, which has an inode.
    pub(crate) fn xfs_head(groups: u32, blocks: u32) -> Vec<(u64, Vec<u8>)> {
        let mut head = crate::probe::xfs::sample::image("data");
        head[48..56].copy_from_slice(&100_000_u64.to_be_bytes());
        head[240..248].copy_from_slice(&[0, 0, 0, 1, 0, 0, 0, 1]);
        head[84..88].copy_from_slice(&blocks.to_be_bytes());
        head[88..92].copy_from_slice(&groups.to_be_bytes());
        (head[123], head[124]) = (3, 26);
        let log = record(1, 32 << 10, &inode(7, [5, 4, 6]));
        vec![(0, head), (100_000 * 4096, log)]
    }

    /// What the allocation group of an XFS at START says: how many of its
    /// BLOCKS are in use, and how high the tree of its inodes is, whose root
    /// is block 3.
    #[allow(clippy::arithmetic_side_effects)]
    pub(crate) fn xfs_group(start: u64, blocks: u32, used: u32, levels: u8) -> [(u64, Vec<u8>); 2] {
        let mut agf = [&b"XAGF"[..], &[0; 60]].concat();
        agf[12..16].copy_from_slice(&blocks.to_be_bytes());
        agf[52..56].copy_from_slice(&(blocks - used).to_be_bytes());
        let mut agi = [&b"XAGI"[..], &[0; 28]].concat();
        (agi[23], agi[27]) = (3, levels);
        [(start + 512, agf), (start + 1024, agi)]
    }

    /// A block of that tree: a leaf with 64 inodes at the start of each of the
    /// 256 MiB FIRST, or a root that names the first of each leaf's EACH, from
    /// block 40000 on.
    #[allow(clippy::arithmetic_side_effects)]
    pub(crate) fn xfs_tree(magic: [u8; 4], first: std::ops::Range<u32>, each: u32) -> Vec<u8> {
        let mut b = [magic, [0, u8::from(each > 0), 0, 0]].concat();
        b[6..8].copy_from_slice(&u16::try_from(first.len()).unwrap().to_be_bytes());
        b.resize(if magic == *b"IAB3" { 56 } else { 16 }, 0);
        let blocks = b.len().midpoint(4096);
        for no in first.clone() {
            b.extend((no * each.max(1) * (8 << 16)).to_be_bytes());
            b.resize(b.len() + if each > 0 { 0 } else { 12 }, 0);
        }
        b.resize(4096, 0);
        for (i, no) in (40_000..).zip(first).filter(|_| each > 0) {
            let at = blocks + 4 * no as usize;
            b[at..at + 4].copy_from_slice(&u32::to_be_bytes(i));
        }
        b
    }

    /// An XFS whose GROUPS are of BLOCKS each, a half of them in use, with 64
    /// inodes every 256 MiB.
    #[allow(clippy::arithmetic_side_effects)]
    pub(crate) fn xfs_of(groups: u32, blocks: u32) -> Vec<(u64, Vec<u8>)> {
        let mut has = xfs_head(groups, blocks);
        for start in (0..groups).map(|no| u64::from(no) * u64::from(blocks) * 4096) {
            has.extend(xfs_group(start, blocks, blocks / 2, 1));
            let tree = xfs_tree(*b"IAB3", 0..blocks.div_ceil(1 << 16), 0);
            has.push((start + 3 * 4096, tree));
        }
        has
    }

    /// What an XFS of a terabyte says of where its files are.  Four allocation
    /// groups of 250 GiB, with 200, 10, 10 and 10 of it in use, and the inodes
    /// 256 MiB apart: 750 times 64 in the first group, in a tree with three
    /// leaves, two in the next, then 200, and none.
    #[allow(clippy::arithmetic_side_effects)]
    pub(crate) fn xfs() -> Vec<(u64, Vec<u8>)> {
        let mut has = xfs_head(4, 250 << 18);
        for (no, used, levels) in [(0, 200, 2), (1, 10, 1), (2, 10, 2), (3, 10, 1)] {
            has.extend(xfs_group((no * 250) << 30, 250 << 18, used << 18, levels));
        }
        let block = |group: u64, no: u64| ((group * 250) << 30) + no * 4096;
        // A tree of three leaves, one leaf, a root that names enough of them,
        // and none.
        has.push((block(0, 3), xfs_tree(*b"IAB3", 0..3, 250)));
        for (no, leaf) in [(40_000, 0..250), (40_001, 250..500), (40_002, 500..750)] {
            has.push((block(0, no), xfs_tree(*b"IAB3", leaf, 0)));
        }
        has.push((block(1, 3), xfs_tree(*b"IABT", 0..2, 0)));
        has.push((block(2, 3), xfs_tree(*b"IABT", 0..200, 1)));
        has.push((block(3, 3), xfs_tree(*b"IAB3", 0..0, 0)));
        has
    }
}

#[cfg(test)]
mod tests {
    use super::super::{halves::compared, logged::Log};
    use super::sample::{Big, ext4, xfs, xfs_group, xfs_head, xfs_tree};
    use super::*;
    use crate::bytes::MemSource;
    use crate::probe::probe_all;
    use std::cell::Cell;
    use std::sync::Arc;

    const G: u64 = 1 << 30;

    /// N places on a device of SIZE bytes that HAS a KIND.
    fn of(
        size: u64,
        has: Vec<(u64, Vec<u8>)>,
        kind: &str,
        n: u64,
    ) -> Result<Vec<Stretch>, &'static str> {
        let reads = Arc::default();
        let device = Big { size, has, reads };
        let volume = Volume {
            extents: vec![(0, size)],
            kind: kind.into(),
            when: Log::read(&device).and_then(|log| log.when()),
        };
        places(&Kept::new(&device), &[(&volume, n)])
    }

    /// The places on a device of SIZE bytes that starts with HEAD.
    #[allow(clippy::arithmetic_side_effects)]
    fn on(size: u64, head: Vec<u8>, kind: &str, n: u64) -> Vec<Stretch> {
        let all = of(size, vec![(0, head)], kind, n).unwrap();
        // In order, apart, none empty, none past the end.
        let mut done = 0;
        for (at, len) in &all {
            assert!(
                *at >= done && (1..=PLACE).contains(len),
                "{kind}: {at}+{len}"
            );
            done = at + len;
        }
        assert!(done <= size);
        all
    }

    /// The most that lies between two places of ALL within FROM and TO.
    #[allow(clippy::arithmetic_side_effects)]
    fn gap(all: &[Stretch], from: u64, to: u64) -> u64 {
        let within = all.iter().filter(|(at, len)| at + len > from && *at < to);
        let (mut last, mut most) = (from, 0);
        for (at, len) in within {
            most = most.max(at.saturating_sub(last));
            last = at + len;
        }
        most.max(to.saturating_sub(last))
    }

    /// Whether it is said where to compare a device of SIZE bytes that starts
    /// with HEAD.
    fn seen(size: u64, head: Vec<u8>, kind: &str) -> bool {
        of(size, vec![(0, head)], kind, 576).is_ok()
    }

    /// What is read of a device in pieces is what it has, and each place is
    /// read once.  One with a bad sector has the rest.
    #[test]
    fn a_place_is_read_once_and_right() {
        struct Device(Vec<u8>, Cell<u32>);
        impl ByteSource for Device {
            fn size(&self) -> u64 {
                self.0.len() as u64
            }
            fn read_at(&self, at: u64, len: usize) -> Vec<u8> {
                self.1.set(self.1.get() + 1);
                let got = MemSource(self.0.clone()).read_at(at, len);
                let bad = (2 << 20) + 5000;
                if (at..at + got.len() as u64).contains(&bad) {
                    return Vec::new();
                }
                got
            }
        }
        let bytes = (0..5_500_000u32)
            .flat_map(|n| (n / 4).to_le_bytes())
            .step_by(4);
        let device = Device(bytes.collect(), Cell::default());
        let kept = Kept::new(&device);
        for (at, len) in [
            (0, 512),
            (1000, 5000),
            (PLACE - 100, 200),
            (PLACE - 7, 1 << 20),
            (3 * PLACE - 1, 1),
            (2 * PLACE + 4096, 512),
            (2 * PLACE + 4608, 512),
            (5 * PLACE, 1 << 20),
            (5_499_999, 512),
            (6 * PLACE, 10),
            (0, 3 << 20),
            (3 * PLACE, 2 << 20),
        ] {
            assert_eq!(kept.read_at(at, len), device.read_at(at, len), "{at}+{len}");
        }
        let device = Device(vec![7; 5 << 20], Cell::default());
        let kept = Kept::new(&device);
        for at in [0, 3 * PLACE, 4 * PLACE, 0, 3 * PLACE + 9] {
            for at in (at..at + 90_000).step_by(1000) {
                assert_eq!(kept.read_at(at, 512), [7; 512]);
            }
        }
        assert_eq!(device.1.get(), 3);
    }

    /// One of no more than three times N places is compared whole.  A bigger
    /// one isn't where it doesn't say where its files are.
    #[test]
    fn a_small_partition_is_compared_whole_and_a_big_one_where_its_files_are() {
        for kind in ["ext4", "xfs", "btrfs", "vfat", "crypto_LUKS", "LVM2_member"] {
            let size = 100 * PLACE - 512;
            for n in [34, 100] {
                let all = on(size, vec![], kind, if kind == "vfat" { 100 } else { n });
                assert_eq!((all.len(), gap(&all, 0, size)), (100, 0), "{kind}");
            }
            // Without a word that makes sense from its superblock too.
            for head in [vec![], vec![0xff; 0x20000]] {
                let evenly = matches!(kind, "btrfs" | "vfat");
                assert_eq!(seen(500 * G, head, kind), evenly, "{kind}");
            }
        }
        assert!(seen(3 * 576 * PLACE, vec![], "crypto_LUKS"));
        assert!(!seen(3 * 576 * PLACE + 1, vec![], "crypto_LUKS"));
        // What this program doesn't open: evenly.
        let all = on(500 * G, vec![], "ntfs", 576);
        assert_eq!(all.len(), 576);
        assert!(gap(&all, 0, 500 * G) < G);
        assert_eq!(on(0, vec![], "ext4", 64), []);
    }

    /// An ext4 of a terabyte: at its groups' bitmaps, all over it, and where
    /// most of its files are.
    #[test]
    fn an_ext_file_system_is_compared_where_it_notes_and_keeps_its_files() {
        const GROUP: u64 = 128 << 20;
        // (The second past 16 TiB, where block numbers have a high half.)
        for (groups, taken, apart) in [(7451, 1600, 2 * G), (150_000, 50_000, 45 * G)] {
            let size = u64::from(groups) * GROUP;
            let all = on(size, ext4(groups, taken), "ext4", 576);
            assert!((800..=864).contains(&all.len()), "{}", all.len());
            let most = gap(&all, 0, size);
            assert!(most < apart, "{groups}: {most}");
            // Of each 16 groups, the bitmaps and the inodes in use.
            for no in (0..466).filter(|_| groups == 7451) {
                let at = no * 16 * GROUP + 1250 * 4096;
                let inodes = if no < 100 { 6000 * 256 } else { 0 };
                let left_out = gap(&all, at, at + (128 << 10) + inodes);
                assert_eq!(left_out, 0, "{no}");
            }
            // What is in use lies in the first half of the first groups.
            let files = |(at, _): &&Stretch| at / GROUP < taken.into() && at % GROUP < GROUP / 2;
            let n = all.iter().filter(files).count();
            assert!(n >= 288, "{groups}: {n}");
            let most = gap(&all, 0, u64::from(taken) * GROUP);
            assert!(most < u64::from(taken) * GROUP / 200, "{groups}: {most}");
        }
        // Of 4 GiB, one of two places in use.
        let all = on(32 * GROUP, ext4(32, 16), "ext4", 576);
        for no in 0..16 {
            assert!(gap(&all, no * GROUP, no * GROUP + GROUP / 2) <= PLACE);
        }
        // One whose groups have their descriptors elsewhere, and one of none.
        let mut apart = ext4(7451, 1600);
        assert!(seen(7451 * GROUP, apart.clone(), "ext4"));
        apart[1024 + 96] |= 0x10;
        assert!(!seen(7451 * GROUP, apart, "ext4"));
        assert!(!seen(7451 * GROUP, ext4(0, 0), "ext4"));
    }

    /// An XFS and a btrfs of a terabyte.
    #[test]
    fn an_xfs_and_a_btrfs_are_compared_all_over_and_more_where_their_files_are() {
        let size = 1000 * G;
        let xfs = of(size, xfs(), "xfs", 576).unwrap();
        let block = |group: u64, no: u64| group * 250 * G + no * 4096;
        // 300 GiB, taken from its start.
        let mut head = crate::probe::btrfs::sample::image("root", 0);
        head[0x100d9..0x100e1].copy_from_slice(&(300 * G).to_le_bytes());
        let btrfs = on(size, head, "btrfs", 576);
        assert!((400..=580).contains(&btrfs.len()), "{}", btrfs.len());
        assert!(gap(&btrfs, 0, size) < 4 * G);
        assert!((700..=868).contains(&xfs.len()), "{}", xfs.len());
        for (all, at, len) in [
            (&btrfs, 0, 300),
            (&xfs, 0, 200),
            (&xfs, 250, 10),
            (&xfs, 500, 10),
            (&xfs, 750, 10),
        ] {
            assert!(gap(all, at * G, (at + len) * G) < 3 * G / 2, "{at}");
        }
        // One of two pieces with inodes.
        for (group, n) in [(0, 750), (1, 2), (2, 200)] {
            for no in 0..n - 1 {
                let some = [no, no + 1].iter().any(|no| {
                    let at = block(group, no * 65536);
                    gap(&xfs, at, at + 64 * 512) == 0
                });
                assert!(some, "{group}: {no}");
            }
        }
        for no in 0..4 {
            assert!(xfs.contains(&(no * 250 * G, PLACE)));
        }
        for at in [64 << 20, 256 << 30] {
            assert!(btrfs.contains(&(at, 4096)));
        }
    }

    /// One whose log says nothing of when it was last written to, as after
    /// `xfs_repair -L`, is as LUKS is.
    #[test]
    fn an_xfs_whose_log_is_empty_is_compared_whole_or_not_at_all() {
        let mut has = xfs();
        let of = |has: &Vec<_>, size| of(size, has.clone(), "xfs", 576);
        assert!(of(&has, 1000 * G).is_ok());
        // (A log with no inode in it, and all of its operations' room empty.)
        has[1].1 = super::super::logged::sample::record(1, 32 << 10, &[]);
        assert_eq!(of(&has, 1000 * G), Err(UNSAID));
        has[1].1.clear();
        assert_eq!(of(&has, 1000 * G), Err(UNSAID));
        assert_eq!(of(&has, 1728 * PLACE + 1), Err(UNSAID));
        assert_eq!(of(&has, 1728 * PLACE).unwrap().len(), 1728);
    }

    /// One that was made small, and big since, has many groups: some of them
    /// are looked at, and the others taken to be like them.
    #[test]
    fn an_xfs_of_many_groups_is_compared_in_some_of_them() {
        let mut has = xfs_head(1000, 1 << 18);
        for start in (0..1000).step_by(14).map(|no| no * G) {
            has.extend(xfs_group(start, 1 << 18, 1 << 17, 1));
            has.push((start + 3 * 4096, xfs_tree(*b"IAB3", 1..3, 0)));
        }
        let all = of(1000 * G, has, "xfs", 576).unwrap();
        assert!((700..=864).contains(&all.len()), "{}", all.len());
        assert!(gap(&all, 0, 1000 * G) < 2 * G);
        for start in (0..1000).step_by(14).map(|no| no * G) {
            for at in [start, start + 256 * PLACE] {
                assert_eq!(gap(&all, at, at + 64 * 512), 0, "{at}");
            }
        }
    }

    /// A volume group's: in each logical volume by what it holds, wherever
    /// its extents are, and not in the swap.
    #[test]
    fn an_lvm_physical_volume_is_compared_in_its_logical_volumes() {
        const E: u64 = 4 << 20;
        // Each LV's (first extent on the PV, how many), of a terabyte.
        let (root, swap) = ([(100_000, 4000), (0, 3680)], [(200_000, 2048)]);
        let home = [(4000, 90_000)];
        let lv = |name: &str, segments: &[(&str, u64)]| {
            let segments = segments.iter().enumerate().map(|(i, (stripes, n))| {
                format!(
                    "segment{i} {{\nextent_count = {n}\ntype = \"striped\"\nstripes = [ {stripes} ]\n}}\n"
                )
            });
            format!("{name} {{\n{}}}\n", segments.collect::<String>())
        };
        let here = |name: &str, segments: &[(u64, u64)]| {
            let on = |(at, n): &(u64, u64)| (format!("\"pv0\", {at}"), *n);
            let on: Vec<_> = segments.iter().map(on).collect();
            let on: Vec<_> = on.iter().map(|(at, n)| (at.as_str(), *n)).collect();
            lv(name, &on)
        };
        let at = |first: u64| (1 << 20) + first * E;
        let luks = crate::probe::luks::sample::luks2("6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a", "");
        // With MORE beside root, swap and home.
        let of = |more: &str, size: u64| {
            let all = [
                here("root", &root),
                here("swap", &swap),
                here("home", &home),
            ];
            let (start, _) = (lvm::sample::METADATA.split_once("logical_volumes {")).unwrap();
            let text = format!("{start}logical_volumes {{\n{}{more}}}\n}}\n", all.concat());
            let has = vec![
                (0, lvm::sample::pv_with(512, 1 << 20, &text)),
                // (30 GiB: 240 groups of 128 MiB, all in the first 200 of them.)
                (at(root[0].0), ext4(240, 200)),
                (at(swap[0].0), crate::probe::misc::sample::swap(8, "swap")),
                (at(210_000), luks.clone()),
                (at(220_000), xfs_head(4, 1 << 18).remove(0).1),
            ];
            let reads = Arc::default();
            let part = Big { size, has, reads };
            let volumes = compared(&part, &probe_all(&part));
            let sizes: Vec<u64> = volumes.iter().map(Volume::size).collect();
            let volumes: Vec<_> = volumes.iter().zip(shares(&sizes)).collect();
            places(&part, &volumes)
        };
        // (And one on another disk.)
        let places = of(&lv("lost", &[("\"pv1\", 300", 10)]), 1000 * G).unwrap();
        let within = |of: &[(u64, u64)]| -> Vec<Stretch> {
            let is = |x: &&Stretch| (of.iter()).any(|(a, n)| (at(*a)..at(a + n)).contains(&x.0));
            places.iter().filter(is).copied().collect()
        };
        let (root_in, home_in) = (within(&root), within(&home));
        assert_eq!(places.len(), root_in.len() + home_in.len(), "{places:?}");
        assert!(root_in.len() > 90 && home_in.len() > 400);
        assert!(gap(&home_in, at(4000), at(94_000)) < G);
        // Its bitmaps, and past what lies first on the disk but not in it.
        for no in 0..15 {
            let in_lv = no * 16 * 128 * (1 << 20) + 1250 * 4096;
            let (e, off) = (in_lv / E, in_lv % E);
            let e = if e < 4000 { 100_000 + e } else { e - 4000 };
            let at = at(e) + off;
            assert_eq!(gap(&root_in, at, at + (128 << 10)), 0, "{no}");
        }
        // One whose files can't be seen: in a thin pool, partly on another
        // disk, and in LUKS, but for one of a few places.
        let pool = "pool {\nsegment1 {\nextent_count = 9\ntype = \"thin-pool\"\n}\n}\n";
        let crypt = |n: u64| here("crypt", &[(210_000, n)]);
        for more in [
            pool.to_string(),
            lv("spans", &[("\"pv0\", 210000", 10), ("\"pv1\", 300", 10)]),
            lv("two", &[("\"pv0\", 210000, \"pv1\", 300", 10)]),
            crypt(1000),
        ] {
            assert_eq!(of(&more, 1000 * G), Err(UNSEEN), "{more}");
        }
        assert!(of(&crypt(10), 1000 * G).is_ok());
        // An XFS with an empty log.
        let empty = |n: u64| here("empty", &[(220_000, n)]);
        assert_eq!(of(&empty(1024), 1000 * G), Err(UNSAID));
        assert!(of(&empty(10), 1000 * G).is_ok());
        let whole = of(pool, 576 << 20).unwrap();
        assert_eq!((whole.len(), whole[0]), (576, (0, PLACE)));
    }
}
