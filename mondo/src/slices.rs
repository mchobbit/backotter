//! Big files: slice 0 says what the file is, the slices after it are its
//! data, an empty one ends it.  docs/design/mondo-unpack.md, "Big files".

use crate::afio::unpack;
use crate::codec::{Codec, Tools};
use crate::entry::{RelPath, Time};
use crate::md5::Md5;
use crate::media::{Media, Place};
use crate::set::{DataError, DataSink, SinkError, push};
use crate::source::Range;
use std::sync::Arc;

/// The machine that made the backup, by the shape of its `struct stat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Abi {
    /// 736 bytes.  ia64's is as long; `parse_slice0` tells them apart and
    /// refuses ia64's.
    X86_64,
    /// 720 bytes.
    Arm64,
    /// 680 bytes, with 64-bit file sizes.
    I386,
}

/// What slice 0 says of the file, as `lstat` gave it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Slice0 {
    pub abi: Abi,
    /// As it stands there, up to its first NUL.  It is absolute; nothing else
    /// about it is checked here.  One below `/dev` is an image's.
    pub name: Vec<u8>,
    /// `None`: Mondo has none (an NTFS image, or `md5sum` failed).
    pub md5: Option<[u8; 16]>,
    pub dev: u64,
    pub ino: u64,
    pub nlink: u64,
    /// With the type bits: a directory can be here too.
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub size: u64,
    /// The file system's, on ext2 to ext4 and XFS.
    pub block_size: u64,
    /// In 512-byte units.  What the file system needs to find the file's
    /// blocks is in it.
    pub blocks: u64,
    pub atime: Time,
    pub mtime: Time,
    pub ctime: Time,
    pub ntfs: bool,
}

/// Whether NAME is below `/dev`, however it is spelled: `//dev/sda` is made
/// as `dev/sda` too.  One that can't be made, as `/dev/../x`, goes by its
/// first bytes.
pub fn is_device(name: &[u8]) -> bool {
    let below = |p: RelPath| p.bytes().starts_with(b"dev/");
    name.starts_with(b"/dev/") || RelPath::clean(name).is_ok_and(below)
}

impl Slice0 {
    /// A raw partition image: listed, never written.
    pub fn is_image(&self) -> bool {
        self.ntfs || is_device(&self.name)
    }

    /// Whether the file took less room than a full one of its length.
    ///
    /// The file system's own blocks for the file count too, and can hide
    /// small holes.  On ext2 and ext3, for which `on_map` stands, a full file
    /// has a certain number of them: `map_blocks`.  On ext4 that number goes
    /// by the pieces the file is in, which nothing in the backup tells: the
    /// same file with the same count had a hole on one machine and none on
    /// another.  It counts as full there.
    ///
    /// `on_map` is only what Mondo's list of mounts says.  A file on another
    /// file system that isn't in it has hardly ever two such blocks: that
    /// takes over 340 pieces.
    pub fn had_holes(&self, on_map: bool) -> bool {
        let bytes = self.blocks.saturating_mul(512);
        if bytes < self.size {
            return true;
        }
        let data = self.size.div_ceil(self.block_size);
        let took = bytes / self.block_size;
        // A single block over the data's can be an attribute's.
        on_map && took >= data + 2 && took < data + map_blocks(data, self.block_size / 4)
    }

    /// How what the slices gave isn't the file this describes.
    pub fn differs(&self, got: &BigEnd) -> Option<String> {
        // autorewritten
        if got.bytes != self.size {
            Some(format!(
                "it has {} bytes, and had {} when Mondo began with it",
                got.bytes, self.size
            ))
        } else if self.md5.is_some_and(|md5| md5 != got.md5) {
            Some("its MD5 isn't the one Mondo took before reading it".into())
        } else {
            None
        }
    }
}

/// The blocks that ext2 and ext3 need to find N blocks of a full file, with
/// PER of them in one: the first 12 are in the inode, then come trees of one,
/// two and three levels.
pub(crate) fn map_blocks(n: u64, per: u64) -> u64 {
    // autorewritten
    let mut left = n.saturating_sub(12);
    let mut all = 0;
    for levels in 1..=3 {
        let mut blocks = left.min(per.saturating_pow(levels));
        left -= blocks;
        // From the data up: each level finds the blocks of the one below it.
        for _ in 0..levels {
            blocks = blocks.div_ceil(per);
            all += blocks;
        }
    }
    all
}

/// # Errors
///
/// A length no known machine's has, ia64's shape, or values that can't be a
/// file's.  The run is refused: a guess would give wrong owners and times.
pub fn parse_slice0(b: &[u8]) -> Result<Slice0, String> {
    // autoreviewed: original kept
    let l = match b.len() {
        736 => &X86_64,
        720 => &ARM64,
        680 => &I386,
        n => {
            return Err(format!(
                "it has {n} bytes, which fits no machine known here"
            ));
        }
    };
    // Both of these are inside every one of the three lengths.
    let name = b[..512].split(|&c| c == 0).next().unwrap_or_default();
    let md5 = b[512..576].split(|&c| c == 0).next().unwrap_or_default();
    if name.len() == 512 || !name.starts_with(b"/") {
        return Err("its name isn't an absolute path".into());
    }
    let block_size = l.block_size.get(b);
    if !block_size.is_power_of_two() || !(512..=16 << 20).contains(&block_size) {
        return Err(if l.abi == Abi::X86_64 {
            "it isn't laid out as on x86-64; it may come from ia64, which can't be read".into()
        } else {
            format!("a block size of {block_size} can't be right")
        });
    }
    let time = |f: Field| {
        let half = f.1 / 2;
        let nsec = Field(f.0 + half, half).get(b);
        match u32::try_from(nsec) {
            Ok(nsec) if nsec < 1_000_000_000 => Ok(Time {
                sec: Field(f.0, half).signed(b),
                nsec,
            }),
            _ => Err("a time with over a billion nanoseconds"),
        }
    };
    let positive =
        |f: Field, what: &str| u64::try_from(f.signed(b)).map_err(|_| format!("a negative {what}"));
    let mode = l.mode.small(b);
    let types = [0o010, 0o020, 0o040, 0o060, 0o100, 0o120, 0o140];
    // Without setuid, setgid and the sticky bit.
    if mode > 0xffff || !types.contains(&(mode >> 9 & 0o170)) {
        return Err(format!("a file of no known type ({mode:o})"));
    }
    Ok(Slice0 {
        abi: l.abi,
        name: name.to_vec(),
        md5: digest(md5),
        dev: l.dev.get(b),
        ino: l.ino.get(b),
        nlink: l.nlink.get(b),
        mode,
        uid: l.uid.small(b),
        gid: l.gid.small(b),
        size: positive(l.size, "size")?,
        block_size,
        blocks: positive(l.blocks, "number of blocks")?,
        atime: time(l.atime)?,
        mtime: time(l.mtime)?,
        ctime: time(l.ctime)?,
        ntfs: l.ntfs.get(b) != 0,
    })
}

/// Where a number is, and its length.
#[derive(Clone, Copy)]
struct Field(usize, usize);

impl Field {
    /// Little-endian, as all three machines are.
    fn get(self, b: &[u8]) -> u64 {
        let bytes = b.get(self.0..self.0 + self.1).unwrap_or_default();
        bytes.iter().rev().fold(0, |v, &c| v << 8 | u64::from(c))
    }

    fn signed(self, b: &[u8]) -> i64 {
        let v = i64::from_ne_bytes(self.get(b).to_ne_bytes());
        // Brings a shorter number's sign to the top, and back down.
        let unused = 64 - 8 * self.1.min(8);
        v << unused >> unused
    }

    /// Of at most 4 bytes.
    fn small(self, b: &[u8]) -> u32 {
        u32::try_from(self.get(b)).unwrap_or(u32::MAX)
    }
}

/// Where slice 0 has each number: name (512), MD5 (64), a byte, then the
/// machine's `struct stat` at its own alignment, then an int.  Seconds and
/// nanoseconds are one field here, half each.
struct Layout {
    abi: Abi,
    dev: Field,
    ino: Field,
    nlink: Field,
    mode: Field,
    uid: Field,
    gid: Field,
    size: Field,
    block_size: Field,
    blocks: Field,
    atime: Field,
    mtime: Field,
    ctime: Field,
    ntfs: Field,
}

const X86_64: Layout = Layout {
    abi: Abi::X86_64,
    dev: Field(584, 8),
    ino: Field(592, 8),
    nlink: Field(600, 8),
    mode: Field(608, 4),
    uid: Field(612, 4),
    gid: Field(616, 4),
    size: Field(632, 8),
    // A time on ia64, whose slice 0 is as long.
    block_size: Field(640, 8),
    blocks: Field(648, 8),
    atime: Field(656, 16),
    mtime: Field(672, 16),
    ctime: Field(688, 16),
    ntfs: Field(728, 4),
};

const ARM64: Layout = Layout {
    abi: Abi::Arm64,
    dev: Field(584, 8),
    ino: Field(592, 8),
    mode: Field(600, 4),
    nlink: Field(604, 4),
    uid: Field(608, 4),
    gid: Field(612, 4),
    size: Field(632, 8),
    block_size: Field(640, 4),
    blocks: Field(648, 8),
    atime: Field(656, 16),
    mtime: Field(672, 16),
    ctime: Field(688, 16),
    ntfs: Field(712, 4),
};

/// `struct stat` with 64-bit sizes: its real inode number is at the end.
const I386: Layout = Layout {
    abi: Abi::I386,
    dev: Field(580, 8),
    mode: Field(596, 4),
    nlink: Field(600, 4),
    uid: Field(604, 4),
    gid: Field(608, 4),
    size: Field(624, 8),
    block_size: Field(632, 4),
    blocks: Field(636, 8),
    atime: Field(644, 8),
    mtime: Field(652, 8),
    ctime: Field(660, 8),
    ino: Field(668, 8),
    ntfs: Field(676, 4),
};

/// `md5sum`'s first word.  It has a backslash before it where the name is an
/// odd one, "IGNORE" stands for an NTFS image's, and nothing for one that
/// failed.
fn digest(text: &[u8]) -> Option<[u8; 16]> {
    let text = text.strip_prefix(b"\\").unwrap_or(text);
    if text.len() != 32 || !text.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let text = std::str::from_utf8(text).ok()?;
    u128::from_str_radix(text, 16).ok().map(u128::to_be_bytes)
}

/// One data slice: which medium has it, its name there, how it's packed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub medium: usize,
    pub rel: String,
    pub codec: Option<Codec>,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BigFile {
    /// The number in the slices' names.
    pub number: u32,
    pub info: Slice0,
    /// Slices 1, 2, ... up to the end or the first one missing.
    pub parts: Vec<Part>,
    /// Why the parts aren't all of it: a slice missing before the empty one
    /// that ends a file.
    pub cut: Option<String>,
    /// `Slice0::had_holes`, by the file system it was on.
    pub had_holes: bool,
}

/// What `copy` found, for the comparison with slice 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BigEnd {
    pub bytes: u64,
    pub md5: [u8; 16],
}

/// Every slice of BIG into OUT, in order.  A damaged slice ends it: what
/// came before is in OUT, and nothing after it is, since it would be in the
/// wrong place.
///
/// # Errors
///
/// See `DataError`; `Bad` also where `cut` is set.
pub fn copy(
    media: &Media,
    big: &BigFile,
    tools: &Tools,
    out: &mut dyn DataSink,
) -> Result<BigEnd, DataError> {
    // autorewritten
    let mut out = Summed {
        out,
        md5: Md5::new(),
        bytes: 0,
    };
    for (part, n) in big.parts.iter().zip(1u64..) {
        copy_part(media, part, tools, &mut out).map_err(|e| match e {
            // Which slice it was is the only place there is for damage.
            DataError::Bad(why) => DataError::Bad(format!("slice {n}: {why}")),
            DataError::Sink(_) => e,
        })?;
    }
    // Only here, so that what there is of the file is in OUT.
    if let Some(why) = &big.cut {
        return Err(DataError::Bad(why.clone()));
    }
    Ok(BigEnd {
        bytes: out.bytes,
        md5: out.md5.finish(),
    })
}

/// One slice into OUT, unpacked.
fn copy_part(
    media: &Media,
    part: &Part,
    tools: &Tools,
    out: &mut dyn DataSink,
) -> Result<(), DataError> {
    // autorewritten
    let place = Place {
        medium: part.medium,
        rel: part.rel.clone(),
    };
    let file = media
        .file(&place)
        .map_err(|e| DataError::Bad(e.to_string()))?;
    let mut data = Range::whole(Arc::new(file));
    if let Some(codec) = part.codec {
        unpack(data, codec, tools, out)?;
    } else {
        push(&mut data, out)?;
    }
    Ok(())
}

/// A sink that sums what goes through it.
struct Summed<'a> {
    out: &'a mut dyn DataSink,
    md5: Md5,
    bytes: u64,
}

impl DataSink for Summed<'_> {
    fn data(&mut self, buf: &[u8]) -> Result<(), SinkError> {
        self.md5.update(buf);
        self.bytes = self.bytes.saturating_add(buf.len() as u64);
        self.out.data(buf)
    }
    /// No slice has one.
    fn hole(&mut self, len: u64) -> Result<(), SinkError> {
        self.out.hole(len)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::gzip::tests::pack;
    use crate::media::Medium;
    use crate::render::tests::no_media;
    use crate::target::testing::Tmp;

    pub(crate) const REAL: &[u8] = include_bytes!("../tests/fixtures/slices/x86_64.dat");
    const MADE: &[u8] = include_bytes!("../tests/fixtures/slices/arm64.dat");

    const ABIS: [Abi; 3] = [Abi::X86_64, Abi::Arm64, Abi::I386];

    /// A file with another value in each field, and with a number over 32
    /// bits wherever all three machines have the room.
    fn sample(abi: Abi) -> Slice0 {
        // autorewritten
        let time = |sec, nsec| Time { sec, nsec };
        Slice0 {
            abi,
            name: b"//srv/./big".to_vec(),
            md5: Some(*b"sixteen bytes..."),
            dev: (0x0801 << 32) | 1,
            ino: (7 << 32) | 2,
            nlink: 4_000_000_003,
            mode: 0o100_640,
            uid: 4_000_000_004,
            gid: 4_000_000_005,
            size: 5_000_000_000_000,
            block_size: 4096,
            blocks: 9_000_000_000,
            atime: time(-5, 999_999_999),
            mtime: time(1_614_740_583, 0),
            ctime: time(1_614_740_584, 1),
            ntfs: true,
        }
    }

    /// Slice 0 as Mondo on that machine writes it: one C field after the
    /// other, and junk in every byte that nothing sets.  No i386 was here to
    /// write a real one.
    fn written(s: &Slice0) -> Vec<u8> {
        // autorewritten
        let junk = |n: usize| vec![0xa5; n];
        let text = |t: &[u8], room: usize| [t, &[0], &junk(room - t.len() - 1)].concat();
        let long = |v: u64| v.to_le_bytes().to_vec();
        let int = |v: u64| v.to_le_bytes()[..4].to_vec();
        let half = if s.abi == Abi::I386 { 4 } else { 8 };
        let time = |t: Time| {
            let nsec = u64::from(t.nsec).to_le_bytes();
            [&t.sec.to_le_bytes()[..half], &nsec[..half]].concat()
        };
        let md5 = s.md5.map(u128::from_be_bytes);
        let md5 = md5.map_or(String::new(), |m| format!("{m:032x}"));
        let mode = int(s.mode.into());
        let owner = [int(s.uid.into()), int(s.gid.into())].concat();
        let rdev = junk(8);
        let times = [time(s.atime), time(s.mtime), time(s.ctime)].concat();
        // Any value but 0 says yes.
        let ntfs = int(u64::from(s.ntfs) << 31);
        let stat = match s.abi {
            Abi::X86_64 => [
                [junk(7), long(s.dev), long(s.ino), long(s.nlink)].concat(),
                [mode, owner, junk(4), rdev, long(s.size)].concat(),
                [long(s.block_size), long(s.blocks), times].concat(),
                [junk(24), ntfs, junk(4)].concat(),
            ],
            Abi::Arm64 => [
                [junk(7), long(s.dev), long(s.ino), mode, int(s.nlink)].concat(),
                [owner, rdev, junk(8), long(s.size)].concat(),
                [int(s.block_size), junk(4), long(s.blocks), times].concat(),
                [junk(8), ntfs, junk(4)].concat(),
            ],
            // What stands before the mode is no real inode number.
            Abi::I386 => [
                [junk(3), long(s.dev), junk(4 + 4), mode, int(s.nlink)].concat(),
                [owner, rdev, junk(4), long(s.size)].concat(),
                [int(s.block_size), long(s.blocks), times].concat(),
                [long(s.ino), ntfs].concat(),
            ],
        };
        let texts = [text(&s.name, 512), text(md5.as_bytes(), 64)].concat();
        [texts, junk(1), stat.concat()].concat()
    }

    /// REAL with V at AT.
    fn real_with(at: usize, v: &[u8]) -> Result<Slice0, String> {
        let mut b = REAL.to_vec();
        b[at..at + v.len()].copy_from_slice(v);
        parse_slice0(&b)
    }

    #[test]
    fn a_real_slice_0_says_what_the_file_was() {
        // autorewritten
        let s = parse_slice0(REAL).unwrap();
        assert_eq!(
            (s.abi, &s.name[..]),
            (Abi::X86_64, &b"/srv/marks/a/big"[..])
        );
        assert_eq!((s.mode, s.uid, s.gid, s.nlink), (0o100_640, 1, 4, 1));
        assert_eq!(s.size, 6 * (16 << 20) + (4 << 20));
        let mtime = Time {
            sec: 1_614_740_583,
            nsec: 987_654_321,
        };
        assert_eq!(s.mtime, mtime);
        let md5 = 0x92dc_5401_c1d9_1c52_3f09_debf_c0be_77be_u128;
        assert_eq!(s.md5, Some(md5.to_be_bytes()));
        assert!(!s.is_image() && !s.had_holes(false));
    }

    #[test]
    fn one_from_arm64_says_what_stat_did() {
        // autorewritten
        let s = parse_slice0(MADE).unwrap();
        assert_eq!((s.abi, &s.name[..]), (Abi::Arm64, &b"/mnt/file"[..]));
        assert_eq!(
            (s.mode, s.uid, s.gid, s.nlink, s.ino),
            (0o100_640, 1, 4, 1, 2)
        );
        assert_eq!((s.size, s.blocks, s.had_holes(false)), (100_001, 8, true));
        assert_eq!(s.block_size, 4096);
        let when = Time {
            sec: 1_580_702_706,
            nsec: 123_456_789,
        };
        assert_eq!((s.atime, s.mtime), (when, when));
        assert_eq!(s.ctime.nsec, 347_412_716);
        let md5 = 0x0011_2233_4455_6677_8899_aabb_ccdd_eeff_u128;
        assert_eq!(s.md5, Some(md5.to_be_bytes()));
        assert!(!s.ntfs);
    }

    #[test]
    fn each_machine_has_its_own_places() {
        // autorewritten
        for abi in ABIS {
            let mut s = sample(abi);
            assert_eq!(parse_slice0(&written(&s)), Ok(s.clone()));
            (s.md5, s.ntfs) = (None, false);
            // Wider than on the others.
            if abi != Abi::I386 {
                s.mtime.sec = -5 << 32;
            }
            if abi == Abi::X86_64 {
                s.nlink = 5 << 32;
            }
            assert_eq!(parse_slice0(&written(&s)), Ok(s));
        }
    }

    #[test]
    fn a_slice_0_of_another_length_is_refused() {
        for n in (0..800).filter(|n| ![680, 720, 736].contains(n)) {
            let mut b = REAL.to_vec();
            b.resize(n, 0);
            let told = format!("it has {n} bytes, which fits no machine known here");
            assert_eq!(parse_slice0(&b), Err(told));
        }
    }

    #[test]
    fn ia64s_is_told_from_x86_64s_and_refused() {
        // Its times come where x86-64 has the block size.
        let mut b = REAL.to_vec();
        b[640..704].rotate_left(16);
        assert_eq!(
            parse_slice0(&b).unwrap_err(),
            "it isn't laid out as on x86-64; it may come from ia64, which can't be read"
        );
    }

    /// All of it is wrong, and then put right from the front.
    #[test]
    fn the_first_wrong_value_is_told_of() {
        // autorewritten
        let never = Time {
            sec: 0,
            nsec: 1_000_000_000,
        };
        for abi in ABIS {
            let told = |s: &Slice0| parse_slice0(&written(s)).unwrap_err();
            let good = sample(abi);
            let mut s = Slice0 {
                name: b"srv/big".to_vec(),
                block_size: 1000,
                mode: 0o170_640,
                size: 1 << 63,
                blocks: u64::MAX,
                atime: never,
                mtime: never,
                ctime: never,
                ..good.clone()
            };
            assert_eq!(told(&s), "its name isn't an absolute path");
            s.name.clone_from(&good.name);
            match abi {
                Abi::X86_64 => assert!(told(&s).contains("ia64")),
                _ => assert_eq!(told(&s), "a block size of 1000 can't be right"),
            }
            s.block_size = good.block_size;
            assert_eq!(told(&s), "a file of no known type (170640)");
            s.mode = good.mode;
            assert_eq!(told(&s), "a negative size");
            s.size = good.size;
            assert_eq!(told(&s), "a negative number of blocks");
            for i in 0..3 {
                let mut s = good.clone();
                *[&mut s.atime, &mut s.mtime, &mut s.ctime][i] = never;
                assert_eq!(told(&s), "a time with over a billion nanoseconds");
            }
        }
    }

    #[test]
    fn a_value_is_taken_up_to_its_limit() {
        // autorewritten
        for abi in ABIS {
            let taken = |change: &dyn Fn(&mut Slice0)| {
                let mut s = sample(abi);
                change(&mut s);
                let got = parse_slice0(&written(&s));
                assert!(got.is_err() || got == Ok(s));
                got.is_ok()
            };
            for shift in 9..=24 {
                assert!(taken(&|s| s.block_size = 1 << shift), "{shift}");
            }
            for wrong in [0, 256, 4095, 12 << 10, 32 << 20] {
                assert!(!taken(&|s| s.block_size = wrong), "{wrong}");
            }
            for kind in 0..=0o20 {
                let known = [0o1, 0o2, 0o4, 0o6, 0o10, 0o12, 0o14].contains(&kind);
                for rights in [0, 0o755, 0o1777, 0o2750, 0o6755, 0o7777] {
                    let mode = (kind << 12) | rights;
                    assert_eq!(taken(&|s| s.mode = mode), known, "{mode:o}");
                }
            }
            // A file's type, and more above it.
            for mode in [0x0001_81a0, 0x0010_81a0, 0x8000_81a0] {
                assert!(!taken(&|s| s.mode = mode), "{mode:x}");
            }
            assert!(taken(&|s| (s.size, s.blocks) = (0, 0)));
            assert!(taken(
                &|s| (s.size, s.blocks) = (u64::MAX >> 1, u64::MAX >> 1)
            ));
            assert!(taken(&|s| s.name = [b'/'; 511].to_vec()));
            assert!(!taken(&|s| s.name.clear()));
        }
        // No NUL: it goes on into the MD5.
        assert!(real_with(0, &[b'/'; 512]).unwrap_err().contains("absolute"));
        // Numbers of 8 bytes that would do if only 4 of them were read.
        assert!(real_with(644, &[1]).unwrap_err().contains("ia64"));
        for (at, v) in [(684, &[1][..]), (680, &[0xff; 8])] {
            assert!(real_with(at, v).unwrap_err().contains("nanoseconds"));
        }
    }

    #[test]
    fn no_wrong_bit_makes_it_panic() {
        // autorewritten
        for abi in ABIS {
            let mut b = written(&sample(abi));
            for bit in 0..b.len() * 8 {
                let mask = 1 << (bit % 8);
                b[bit / 8] ^= mask;
                let _ = parse_slice0(&b);
                b[bit / 8] ^= mask;
            }
        }
    }

    #[test]
    fn a_digest_is_32_digits_or_none() {
        // autorewritten
        // Without a NUL where TEXT fills its 64 bytes.
        let md5 = |text: &[u8]| {
            let mut b = [text, b"\0"].concat();
            b.truncate(64);
            real_with(512, &b).unwrap().md5
        };
        let good = b"00112233445566778899aabbccddeeff";
        let want = 0x0011_2233_4455_6677_8899_aabb_ccdd_eeff_u128.to_be_bytes();
        assert_eq!(md5(good), Some(want));
        assert_eq!(md5(&good.to_ascii_uppercase()), Some(want));
        assert_eq!(md5(&[b"\\", &good[..]].concat()), Some(want));
        for none in [
            &b""[..],
            b"IGNORE",
            &good[1..],
            b"+0112233445566778899aabbccddeeff",
            b"\\\\00112233445566778899aabbccddeeff",
            &[&good[..], b"0"].concat(),
            &[&good[..], good].concat(),
        ] {
            assert_eq!(md5(none), None, "{}", crate::entry::show(none));
        }
    }

    #[test]
    fn an_image_is_one_by_its_name_or_its_flag() {
        // autorewritten
        let mut s = parse_slice0(REAL).unwrap();
        s.ntfs = true;
        assert!(s.is_image());
        s.ntfs = false;
        for (name, image) in [
            // The first four would be made as `dev/sda`.
            (&b"/dev/sda"[..], true),
            (b"//dev/sda", true),
            (b"/./dev//sda", true),
            (b"dev/sda", true),
            (b"/dev/../x", true),
            (b"/dev/", true),
            (b"/dev", false),
            (b"//dev/", false),
            (b"//dev/../x", false),
            (b"/device", false),
            (b"/a/dev/sda", false),
        ] {
            s.name = name.to_vec();
            assert_eq!(s.is_image(), image, "{}", crate::entry::show(name));
        }
    }

    /// The files over 64 MiB of mx25, whose `/` is ext2, of devuan6 (ext3) and of
    /// systems with ext4: size, blocks, and whether it had holes there.
    #[test]
    fn the_map_of_ext2_tells_of_small_holes() {
        // autorewritten
        let had = |size, blocks, on_map| {
            let mut s = parse_slice0(REAL).unwrap();
            (s.size, s.blocks) = (size, blocks);
            s.had_holes(on_map)
        };
        for (size, blocks, holes) in [
            // locale-archive, 36 KiB of holes.
            (74_216_944, 145_040, true),
            (314_572_800, 615_008, false),
            (389_740_544, 761_968, false),
            (70_828_753, 138_488, false),
            (96_173_872, 188_032, false),
            (196_910_712, 384_976, false),
            (191_973_944, 375_328, false),
        ] {
            assert_eq!(had(size, blocks, true), holes, "{size}");
            // Elsewhere nobody can say.
            assert!(!had(size, blocks, false), "{size}");
        }
        // libwebkit2gtk: a hole on mint22, none on elementary8, and the same count.
        assert!(!had(94_901_008, 185_360, false));
        // On ext4 after all, in one piece or in some, though the list has ext3.
        for blocks in [185_360, 185_368] {
            assert!(!had(94_901_008, blocks, true));
        }
        let (data, map) = (23_170, 24);
        for (blocks, holes) in [
            // The least and the most that can't be a full file's.
            (data + 2, true),
            (data + map - 1, true),
            (data + map, false),
            // An attribute's block on top.
            (data + map + 1, false),
        ] {
            assert_eq!(had(94_901_008, blocks * 8, true), holes, "{blocks}");
        }
        // Less than its length is one with holes anywhere.
        for on_map in [false, true] {
            assert!(had(5_000_000_000, 9_765_624, on_map));
            assert!(!had(5_000_000_000, 9_765_625, on_map));
        }
        // 2^64 bytes, one more than a number holds.
        assert!(!had(5_000_000_000, 1 << 55, true));
    }

    #[test]
    fn a_full_files_map_has_so_many_blocks() {
        // autorewritten
        for (n, want) in [
            (0, 0),
            (12, 0),
            (13, 1),
            (12 + 1024, 1),
            (12 + 1024 + 1, 3),
            (18_120, 19),
            (76_800, 76),
            (12 + 1024 + (1 << 20), 1 + 1 + 1024),
            (12 + 1024 + (1 << 20) + 1, 1 + 1025 + 3),
        ] {
            assert_eq!(map_blocks(n, 1024), want, "{n}");
        }
        assert_eq!(map_blocks(12 + 256 + 1, 256), 3);
        // Blocks of 16 MiB: three levels would find more than a number holds.
        assert_eq!(map_blocks(13, 4 << 20), 1);
        // There is no fourth level.
        assert_eq!(map_blocks(u64::MAX, 2), 1 + (2 + 1) + (4 + 2 + 1));
    }

    #[test]
    fn another_length_is_told_before_another_md5() {
        // autorewritten
        let mut s = sample(Abi::X86_64);
        let same = BigEnd {
            bytes: s.size,
            md5: s.md5.unwrap(),
        };
        let md5 = BigEnd {
            md5: [0; 16],
            ..same
        };
        let both = BigEnd { bytes: 7, ..md5 };
        let length = "it has 7 bytes, and had 5000000000000 when Mondo began with it";
        assert_eq!(s.differs(&same), None);
        assert_eq!(
            s.differs(&md5).unwrap(),
            "its MD5 isn't the one Mondo took before reading it"
        );
        assert_eq!(s.differs(&both).unwrap(), length);
        let longer = BigEnd {
            bytes: s.size + 1,
            ..same
        };
        assert!(s.differs(&longer).is_some());
        // Mondo had none to compare with.
        s.md5 = None;
        assert_eq!(s.differs(&md5), None);
        assert_eq!(s.differs(&both).unwrap(), length);
    }

    /// A big file on a medium of its own.
    struct Disc {
        dir: Tmp,
        media: Media,
        big: BigFile,
    }

    impl Disc {
        /// SLICES are the bytes of the slices 1, 2, ... and what their names
        /// say they are packed with.
        fn new(test: &str, slices: &[(Option<Codec>, &[u8])]) -> Self {
            // autorewritten
            let dir = Tmp::new(test);
            let mut media = no_media();
            media.discs.push(Medium {
                number: 1,
                dir: dir.0.clone(),
            });
            let part = |(&(codec, bytes), n): (&(Option<Codec>, &[u8]), u32)| {
                std::fs::write(dir.0.join(n.to_string()), bytes).unwrap();
                Part {
                    medium: 0,
                    rel: n.to_string(),
                    codec,
                    size: bytes.len() as u64,
                }
            };
            let big = BigFile {
                number: 0,
                info: sample(Abi::X86_64),
                parts: slices.iter().zip(1..).map(part).collect(),
                cut: None,
                had_holes: false,
            };
            Self { dir, media, big }
        }

        /// What `copy` says when each buffer goes to TAKE.
        fn copy(
            &self,
            take: impl FnMut(&[u8]) -> Result<(), SinkError>,
        ) -> Result<BigEnd, DataError> {
            copy(&self.media, &self.big, &Tools::default(), &mut To(take))
        }

        /// The text of the damage, and what the sink had by then.
        fn damage(&self) -> (String, String) {
            // autorewritten
            let mut got = Vec::new();
            let end = self.copy(|buf| {
                got.extend_from_slice(buf);
                Ok(())
            });
            let Err(DataError::Bad(why)) = end else {
                panic!("{end:?}");
            };
            (why, String::from_utf8(got).unwrap())
        }
    }

    struct To<F>(F);

    impl<F: FnMut(&[u8]) -> Result<(), SinkError>> DataSink for To<F> {
        fn data(&mut self, buf: &[u8]) -> Result<(), SinkError> {
            self.0(buf)
        }
        fn hole(&mut self, _: u64) -> Result<(), SinkError> {
            unreachable!("no slice has one")
        }
    }

    const GZ: Option<Codec> = Some(Codec::Gzip);

    #[test]
    fn the_slices_are_summed_as_one_file() {
        // autorewritten
        let slices: [(_, &[u8]); 3] = [(None, b"123"), (GZ, &pack(b"4567")), (None, b"8")];
        let mut d = Disc::new("slices-sum", &slices);
        let mut got = Vec::new();
        let end = d.copy(|buf| {
            got.extend_from_slice(buf);
            Ok(())
        });
        let md5 = 0x25d5_5ad2_83aa_400a_f464_c76d_713c_07ad_u128.to_be_bytes();
        assert_eq!(end, Ok(BigEnd { bytes: 8, md5 }));
        assert_eq!(got, b"12345678");
        // An empty file has no slice with data.
        d.big.parts.clear();
        let md5 = 0xd41d_8cd9_8f00_b204_e980_0998_ecf8_427e_u128.to_be_bytes();
        assert_eq!(d.copy(|_| unreachable!()), Ok(BigEnd { bytes: 0, md5 }));
    }

    #[test]
    fn a_damaged_slice_is_named_and_ends_the_file() {
        // autorewritten
        let mut crc = pack(b"4567");
        let at = crc.len() - 8;
        crc[at] ^= 1;
        let slices: [(_, &[u8]); 3] = [(None, b"123"), (GZ, &crc), (None, b"8")];
        let mut d = Disc::new("slices-damage", &slices);
        // The damage is the news, not that there is no more after it.
        d.big.cut = Some("slice 4 is missing".into());
        let (why, got) = d.damage();
        assert!(why.starts_with("slice 2: "), "{why}");
        // What came out before the sum was seen to be wrong stays.
        assert_eq!(got, "1234567");
        // Named as packed, an empty one is damage too.
        std::fs::write(d.dir.0.join("2"), b"").unwrap();
        let (why, got) = d.damage();
        assert!(why.starts_with("slice 2: "), "{why}");
        assert_eq!(got, "123");
        std::fs::remove_file(d.dir.0.join("2")).unwrap();
        let (why, got) = d.damage();
        assert!(why.starts_with("slice 2: "), "{why}");
        assert_eq!(got, "123");
        d.big.parts[1].medium = 1;
        let told = "slice 2: a medium that isn't there";
        assert_eq!(d.damage(), (told.into(), "123".into()));
    }

    #[test]
    fn what_there_is_of_a_cut_file_is_copied_first() {
        let mut d = Disc::new("slices-cut", &[(None, b"123"), (None, b"45")]);
        d.big.cut = Some("slice 3 is missing".into());
        assert_eq!(d.damage(), ("slice 3 is missing".into(), "12345".into()));
    }

    #[test]
    fn the_sinks_own_error_is_no_damage() {
        // autorewritten
        let slices: [(_, &[u8]); 3] = [(None, b"123"), (GZ, &pack(b"45")), (None, b"6")];
        let mut d = Disc::new("slices-sink", &slices);
        d.big.cut = Some("slice 4 is missing".into());
        for e in [
            SinkError::File("big".into()),
            SinkError::Stop("full".into()),
        ] {
            // From a slice as it is, and from a packed one.
            for last in [&b"123"[..], b"45"] {
                let mut full = false;
                let end = d.copy(|buf| {
                    assert!(!full, "it goes on after an error");
                    full = buf == last;
                    if full { Err(e.clone()) } else { Ok(()) }
                });
                assert_eq!(end, Err(DataError::Sink(e.clone())));
            }
        }
    }

    /// A file can have thousands of them.
    #[test]
    fn a_slice_is_opened_when_its_turn_comes() {
        // autorewritten
        let d = Disc::new("slices-turn", &[(None, b"123"), (None, b"old")]);
        let mut got = Vec::new();
        let end = d.copy(|buf| {
            if got.is_empty() {
                let two = d.dir.0.join("2");
                std::fs::remove_file(&two).unwrap();
                std::fs::write(two, b"45").unwrap();
            }
            got.extend_from_slice(buf);
            Ok(())
        });
        assert_eq!((end.unwrap().bytes, &got[..]), (5, &b"12345"[..]));
    }
}
