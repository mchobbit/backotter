//! What the log of an XFS tells of when that was last written to (`halves`,
//! QA 25, docs/design/stick-stacks.md).  Each change of a file changes its
//! inode, which goes into the log, with its times, before it goes anywhere
//! else: the newest are at the log's end.

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use crate::bytes::{ByteSource, be32, be64, le32, le64, u8_at};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

/// A log: a ring of 512-byte blocks.  Each starts with the number of the round
/// it was written in, a record's first one with a magic number before that:
/// the newest ends where the number drops.
pub(super) struct Log<'a> {
    part: &'a dyn ByteSource,
    /// Where on it the log starts, in bytes, and how many blocks it has.
    start: u64,
    blocks: u64,
    /// The newest round, and the block that it has come to.
    round: u32,
    end: u64,
}

const MAGIC: u32 = 0xfeed_babe;

impl<'a> Log<'a> {
    /// That of the XFS on PART.  None for one whose log is on another device.
    pub(super) fn read(part: &'a dyn ByteSource) -> Option<Self> {
        let sb = part.read_exact_at(0, 512)?;
        let block = u64::from(be32(&sb, 4));
        let start = be64(&sb, 48);
        let ag_bits = u32::from(u8_at(&sb, 124));
        let ag = start.checked_shr(ag_bits)?;
        let in_ag = start.checked_sub(ag.checked_shl(ag_bits)?)?;
        let at = (ag.checked_mul(u64::from(be32(&sb, 84)))?)
            .checked_add(in_ag)?
            .checked_mul(block)?;
        let len = u64::from(be32(&sb, 96)).checked_mul(block)?;
        let blocks = len.checked_div(512).filter(|&n| n > 1 && start > 0)?;
        let round = |i: u64| {
            let b = part.read_exact_at(i.checked_mul(512)?.checked_add(at)?, 8)?;
            let first = be32(&b, 0);
            Some(if first == MAGIC { be32(&b, 4) } else { first })
        };
        // (An unmount logs the superblock almost last of all, and that says
        // where: a dozen places less for a hard disk to get to.)
        let near = u64::from(be32(&sb, 244));
        let near = (near, near.saturating_add(2048));
        let drops = |&(a, b): &(u64, u64)| a > 0 && b < blocks && round(a) != round(b);
        let all = (0, blocks.checked_sub(1)?);
        let (mut from, mut end) = Some(near).filter(drops).unwrap_or(all);
        let newest = round(from)?;
        if round(end)? == newest {
            end = blocks;
        } else {
            while from.checked_add(1)? < end {
                let mid = from.midpoint(end);
                if round(mid)? == newest {
                    from = mid;
                } else {
                    end = mid;
                }
            }
        }
        Some(Self {
            part,
            start: at,
            blocks,
            round: newest,
            end,
        })
    }

    /// How many blocks were ever written to it.
    pub(super) fn come(&self) -> Option<u64> {
        let rounds = u64::from(self.round).checked_mul(self.blocks)?;
        rounds.checked_add(self.end)
    }

    /// The last N blocks that were, or all there are.
    pub(super) fn last(&self, n: u64) -> Option<Vec<u8>> {
        let read = |from: u64, n: u64| {
            let at = from.checked_mul(512)?.checked_add(self.start)?;
            let len = usize::try_from(n.checked_mul(512)?).ok()?;
            self.part.read_exact_at(at, len)
        };
        // (What was written before its first block is at its end, but for in
        // the first round.)
        let n = n.min(if self.round > 1 {
            self.blocks
        } else {
            self.end
        });
        let before = n.saturating_sub(self.end);
        let old = read(self.blocks.checked_sub(before)?, before)?;
        let n = n.checked_sub(before)?;
        Some([old, read(self.end.checked_sub(n)?, n)?].concat())
    }

    /// When an inode was last changed or read, by the clock, in seconds since
    /// 1970.  None where the log says that of none, as after `xfs_repair -L`.
    pub(super) fn when(&self) -> Option<u64> {
        // Its last MiB has some, but for a machine that did nothing else last
        // than to delete a big file or the like.
        let mib = [1u64, 4, 16, 64].into_iter();
        mib.map_while(|n| self.last(n.checked_mul(2048)?))
            .find_map(|records| latest(&records))
    }
}

/// The latest time that the inodes have in RECORDS, some blocks of a log.
fn latest(records: &[u8]) -> Option<u64> {
    let mut time = None;
    // Of each transaction, what goes on in the next record, and whether it
    // logs an inode next.
    let mut cut: BTreeMap<u32, Vec<u8>> = BTreeMap::new();
    let mut inodes: BTreeSet<u32> = BTreeSet::new();
    let mut blocks = records;
    while let Some((head, after)) = blocks.split_at_checked(512) {
        blocks = after;
        let Some((data, after)) = Some(head)
            .filter(|b| be32(b, 0) == MAGIC)
            .and_then(|_| record(head, after))
        else {
            continue;
        };
        blocks = after;
        let mut left = data.as_slice();
        for _ in 0..be32(head, 40) {
            let Some((op, after)) = left.split_at_checked(12) else {
                break;
            };
            let len = usize::try_from(be32(op, 4)).unwrap_or(usize::MAX);
            let Some((region, after)) = after.split_at_checked(len) else {
                break;
            };
            left = after;
            let (of, flags) = (be32(op, 0), u8_at(op, 9));
            let mut region = Cow::Borrowed(region);
            // Its start is in the record before.
            if flags & 8 != 0 {
                let Some(mut start) = cut.remove(&of) else {
                    continue;
                };
                start.extend(region.iter());
                region = Cow::Owned(start);
            }
            if flags & 4 != 0 {
                cut.insert(of, region.into_owned());
                continue;
            }
            if inodes.remove(&of) {
                time = time.max(changed(&region));
            } else if matches!(region.get(..2), Some([0x3b, 0x12] | [0x12, 0x3b])) {
                inodes.insert(of);
            }
        }
    }
    time
}

/// What the record with the header HEAD holds, of the blocks AFTER that, and
/// the blocks after it.
fn record<'a>(head: &[u8], after: &'a [u8]) -> Option<(Vec<u8>, &'a [u8])> {
    let blocks = |n: u32| usize::try_from(n).ok()?.checked_mul(512);
    // The header has a block for each 32 KiB that a record can have.
    let heads = if be32(head, 8) & 2 != 0 {
        be32(head, 320).div_ceil(32 << 10).max(1)
    } else {
        1
    };
    let (more, after) = after.split_at_checked(blocks(heads.checked_sub(1)?)?)?;
    let (data, after) = after.split_at_checked(blocks(be32(head, 12).div_ceil(512))?)?;
    // Those have the first bytes of each block, where it has the round.
    let first = [head.get(44..300)?]
        .into_iter()
        .chain(more.chunks_exact(512).filter_map(|b| b.get(4..260)))
        .flat_map(|b| b.chunks_exact(4));
    let mut data = data.to_vec();
    for (block, first) in data.chunks_exact_mut(512).zip(first) {
        block.iter_mut().zip(first).for_each(|(b, f)| *b = *f);
    }
    Some((data, after))
}

/// When the INODE that a log holds was last changed or read.
fn changed(inode: &[u8]) -> Option<u64> {
    // In the byte order of the machine that wrote it.
    let little = match inode.get(..2)? {
        b"NI" => true,
        b"IN" => false,
        _ => return None,
    };
    let long = |at| {
        if little {
            le64(inode, at)
        } else {
            be64(inode, at)
        }
    };
    let time = |at| {
        // Nanoseconds since 1901, or seconds and nanoseconds.
        if u8_at(inode, 4) > 2 && long(120) & 8 != 0 {
            (long(at) / 1_000_000_000).saturating_sub(1 << 31)
        } else if little {
            le32(inode, at).into()
        } else {
            be32(inode, at).into()
        }
    };
    // (A program that sets a file's times mostly gives it one for both.)
    let read = (long(32) != long(40)).then(|| time(32));
    read.max(Some(time(48)))
}

#[cfg(test)]
pub(super) mod sample {
    /// An operation in a log: its transaction, its flags, and what it logs.
    pub(crate) type Op = (u32, u8, Vec<u8>);

    /// A record of OPS written in round ROUND, by a machine whose records have
    /// up to SIZE bytes.
    pub(crate) fn record(round: u32, size: u32, ops: &[Op]) -> Vec<u8> {
        let mut data = Vec::new();
        for (of, flags, region) in ops {
            data.extend(of.to_be_bytes());
            data.extend(u32::try_from(region.len()).unwrap().to_be_bytes());
            data.extend([0x69, *flags, 0, 0]);
            data.extend(region);
        }
        data.resize(data.len().next_multiple_of(512), 0);
        let blocks = size.div_ceil(32 << 10).max(1) as usize;
        let mut head = vec![0; blocks * 512];
        for (at, n) in [
            (0, super::MAGIC),
            (4, round),
            (8, 2),
            (12, u32::try_from(data.len()).unwrap()),
            (40, u32::try_from(ops.len()).unwrap()),
            (300, 1),
            (320, size),
        ] {
            head[at..at + 4].copy_from_slice(&n.to_be_bytes());
        }
        for no in 1..blocks {
            head[no * 512..][..4].copy_from_slice(&round.to_be_bytes());
        }
        for (i, block) in data.chunks_exact_mut(512).enumerate() {
            let at = if i < 64 { 44 } else { i / 64 * 512 + 4 };
            head[at + i % 64 * 4..][..4].copy_from_slice(&block[..4]);
            block[..4].copy_from_slice(&round.to_be_bytes());
        }
        [head, data].concat()
    }

    /// What transaction OF logs of an inode that was last read, written to and
    /// changed at TIMES, in seconds since 1970, as an XFS without `bigtime` on
    /// a little-endian machine does.
    pub(crate) fn inode(of: u32, times: [u32; 3]) -> [Op; 2] {
        let mut format = vec![0; 56];
        format[..2].copy_from_slice(&0x123b_u16.to_le_bytes());
        let mut core = vec![0; 176];
        core[..6].copy_from_slice(b"NI\xa4\x81\x03\x02");
        for (at, time) in [32, 40, 48].into_iter().zip(times) {
            core[at..at + 4].copy_from_slice(&time.to_le_bytes());
        }
        [(of, 0, format), (of, 0, core)]
    }
}

#[cfg(test)]
mod tests {
    use super::sample::{Op, inode, record};
    use super::*;
    use crate::bytes::MemSource;

    /// An XFS with a log of BLOCKS blocks, whose last RECORDS, written in round
    /// 3 and maybe the one before, end at block END.
    fn xfs(blocks: usize, end: usize, records: &[u8]) -> Vec<u8> {
        let mut img = crate::probe::xfs::sample::image("data");
        img.resize((32 + blocks) * 512, 0);
        img[48..56].copy_from_slice(&4u64.to_be_bytes());
        img[96..100].copy_from_slice(&u32::try_from(blocks / 8).unwrap().to_be_bytes());
        img[124] = 16;
        for (i, block) in records.rchunks_exact(512).enumerate() {
            let at = (end + blocks - 1 - i) % blocks;
            img[(32 + at) * 512..][..512].copy_from_slice(block);
        }
        for (i, block) in img[32 * 512..].chunks_exact_mut(512).enumerate() {
            let round = if i < end { 3u32 } else { 2 };
            let at = if be32(block, 0) == MAGIC { 4 } else { 0 };
            block[at..at + 4].copy_from_slice(&round.to_be_bytes());
        }
        img
    }

    fn when(img: &[u8]) -> Option<u64> {
        Log::read(&MemSource(img.to_vec())).unwrap().when()
    }

    /// The times of the inodes in a log, however a machine writes them there.
    #[test]
    fn the_last_inode_in_the_log_says_when_an_xfs_was_written_to() {
        // Another thing that is logged, of SIZE bytes.
        let other = |size: usize| (7, 0, vec![0x3c; size]);
        let of = |ops: &[Op]| when(&xfs(512, 100, &record(3, 32 << 10, ops)));
        let [format, core] = inode(7, [500, 400, 600]);
        assert_eq!(of(&[]), None);
        assert_eq!(of(&[other(128)]), None);
        assert_eq!(of(&[other(16), format.clone(), core.clone()]), Some(600));
        // The latest of all, and one that was read since.
        let more = [inode(7, [900, 100, 300]), inode(8, [100, 100, 700])].concat();
        assert_eq!(of(&more), Some(900));
        // But not where the time was set, with the other one, by a program.
        assert_eq!(of(&inode(7, [9000, 9000, 700])), Some(700));
        // By another machine: the other end first, and nanoseconds since 1901.
        let (mut far, mut big) = (format.clone(), core.clone());
        far.2[..2].reverse();
        big.2[..2].reverse();
        for at in [32, 40, 48] {
            big.2[at..at + 4].reverse();
        }
        assert_eq!(of(&[far.clone(), big.clone()]), Some(600));
        big.2[127] = 8;
        let time = ((1u64 << 31) + 1_798_070_112) * 1_000_000_000 + 7;
        big.2[48..56].copy_from_slice(&time.to_be_bytes());
        assert_eq!(of(&[far, big.clone()]), Some(1_798_070_112));
        big.2[..2].reverse();
        big.2[120..128].reverse();
        big.2[48..56].reverse();
        assert_eq!(of(&[format.clone(), big]), Some(1_798_070_112));
        // (A format of a 32-bit machine's, and an old inode, shorter ones.)
        let short = |op: &Op, n: usize| (op.0, op.1, op.2[..n].to_vec());
        assert_eq!(of(&[short(&format, 52), short(&core, 96)]), Some(600));
        // Two transactions at once, and an inode's that is none.
        let mixed = [format.clone(), (8, 0, vec![1; 200]), core.clone()];
        assert_eq!(of(&mixed), Some(600));
        assert_eq!(of(&[format, other(176), core]), None);
    }

    /// One that isn't in one piece: over the end of the ring, in a big record,
    /// whose blocks' first bytes are in more than one header, or in two.
    #[test]
    fn an_inode_is_found_wherever_in_the_log_it_is() {
        let [format, core] = inode(7, [500, 400, 600]);
        let other = |size: usize| (9, 0, vec![0x3c; size]);
        let ops = [other(3000), format.clone(), core.clone()];
        for end in [1, 2, 5, 8, 9, 512] {
            let img = xfs(512, end, &record(3, 32 << 10, &ops));
            assert_eq!(when(&img), Some(600), "{end}");
        }
        // Whatever the superblock says of where that is.
        for near in [0, 1, 1000, 3744, 3996, 4000, 4001, 6143, 8191, u32::MAX] {
            let mut img = xfs(8192, 4000, &record(3, 32 << 10, &ops));
            img[244..248].copy_from_slice(&near.to_be_bytes());
            assert_eq!(when(&img), Some(600), "{near}");
        }
        for before in (120_000..121_100).step_by(4) {
            let ops = [other(before), format.clone(), core.clone()];
            let img = xfs(512, 400, &record(3, 256 << 10, &ops));
            assert_eq!(when(&img), Some(600), "{before}");
        }
        for at in [1, 47, 48, 51, 100, 175] {
            let (start, end) = core.2.split_at(at);
            let (mid, end) = end.split_at(end.len() / 2);
            let records = [
                record(3, 32 << 10, &[format.clone(), (7, 4, start.to_vec())]),
                record(3, 32 << 10, &[(7, 12, mid.to_vec())]),
                record(3, 32 << 10, &[(7, 24, end.to_vec()), other(9)]),
            ];
            let img = xfs(512, 100, &records.concat());
            assert_eq!(when(&img), Some(600), "{at}");
            // Without its start.
            let img = xfs(512, 100, &records[1..].concat());
            assert_eq!(when(&img), None, "{at}");
        }
        // Far from the end, where nothing since was of an inode.
        for mib in [0, 1, 3, 15, 17] {
            let ops = [format.clone(), core.clone()];
            let more = record(3, 32 << 10, &[other(30_000)]);
            let more = more.repeat((mib << 20) / more.len() + 1);
            let records = [record(3, 32 << 10, &ops), more].concat();
            let img = xfs(20 << 11, 100, &records);
            assert_eq!(when(&img), Some(600), "{mib}");
        }
    }

    /// A log that makes no sense says nothing.
    #[test]
    fn a_log_that_is_damaged_says_nothing() {
        let good = record(3, 32 << 10, &inode(7, [500, 400, 600]));
        let put = |at: usize, n: u32| {
            let mut bad = good.clone();
            bad[at..at + 4].copy_from_slice(&n.to_be_bytes());
            when(&xfs(512, 100, &bad))
        };
        assert_eq!(put(300, 1), Some(600));
        // Its magic number, its length, how long a record can be, whose the
        // first operation is, and how long that is.
        for at in [0, 12, 320, 44, 512 + 4] {
            for n in [u32::MAX, u32::MAX - 511, 1 << 31] {
                assert_eq!(put(at, n), None, "{at}: {n}");
            }
        }
        assert_eq!(put(40, u32::MAX), Some(600));
        assert_eq!(put(40, 0), None);
        for len in 0..good.len() / 512 {
            assert_eq!(when(&xfs(512, 100, &good[..len * 512])), None);
        }
    }
}
