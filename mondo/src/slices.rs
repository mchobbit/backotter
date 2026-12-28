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
    /// Absolute, and otherwise as it stands there: one below `/dev` is an
    /// image's.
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

    pub(crate) const REAL: &[u8] = include_bytes!("../tests/fixtures/slices/x86_64.dat");
    const MADE: &[u8] = include_bytes!("../tests/fixtures/slices/arm64.dat");

    /// As i386's `struct stat64` has them, which no such machine was here to
    /// write.
    fn i386() -> Vec<u8> {
        let mut b = vec![0xa5; 680];
        b[..6].copy_from_slice(b"/file\0");
        b[512] = 0;
        let mut put = |at: usize, v: &[u8]| b[at..at + v.len()].copy_from_slice(v);
        put(580, &0x0801u64.to_le_bytes());
        put(596, &0o100_640u32.to_le_bytes());
        put(600, &1u32.to_le_bytes());
        put(604, &1000u32.to_le_bytes());
        put(608, &100u32.to_le_bytes());
        put(624, &5_000_000_000u64.to_le_bytes());
        put(632, &4096u32.to_le_bytes());
        put(636, &9_765_600u64.to_le_bytes());
        for at in [644, 652, 660] {
            put(at, &(-5i32).to_le_bytes());
            put(at + 4, &999_999_999u32.to_le_bytes());
        }
        put(668, &(7u64 << 32).to_le_bytes());
        put(676, &0u32.to_le_bytes());
        b
    }

    #[test]
    fn a_real_slice_0_says_what_the_file_was() {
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
        assert!(s.md5.is_some() && !s.is_image() && !s.had_holes(false));
    }

    /// The files over 64 MiB of mx25, whose `/` is ext2, of devuan6 (ext3) and of
    /// systems with ext4: size, blocks, and whether it had holes there.
    #[test]
    fn the_map_of_ext2_tells_of_small_holes() {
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
        // One block fewer than the whole map, and all of it.
        let full = 23_170 + 24;
        assert!(had(94_901_008, (full - 1) * 8, true));
        assert!(!had(94_901_008, full * 8, true));
        // An attribute's block on top.
        assert!(!had(94_901_008, (full + 1) * 8, true));
    }

    #[test]
    fn a_full_files_map_has_so_many_blocks() {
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
    }

    #[test]
    fn one_from_arm64_says_what_stat_did() {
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
        assert_eq!(s.md5.unwrap()[..3], [0, 0x11, 0x22]);
        assert!(!s.ntfs);
    }

    #[test]
    fn one_from_i386_has_its_own_places() {
        let s = parse_slice0(&i386()).unwrap();
        assert_eq!((s.abi, s.dev, s.ino), (Abi::I386, 0x0801, 7 << 32));
        assert_eq!((s.mode, s.uid, s.gid), (0o100_640, 1000, 100));
        assert_eq!((s.size, s.blocks), (5_000_000_000, 9_765_600));
        assert!(s.had_holes(false));
        assert_eq!((s.mtime.sec, s.mtime.nsec), (-5, 999_999_999));
        assert_eq!(s.md5, None);
    }

    #[test]
    fn ia64s_is_told_from_x86_64s_and_refused() {
        // Its times come where x86-64 has the block size.
        let mut b = REAL.to_vec();
        let times = b[656..704].to_vec();
        let sizes = b[640..656].to_vec();
        b[640..688].copy_from_slice(&times);
        b[688..704].copy_from_slice(&sizes);
        assert!(parse_slice0(&b).unwrap_err().contains("ia64"));
    }

    #[test]
    fn a_slice_0_that_makes_no_sense_is_refused() {
        for n in (0..800).filter(|n| ![680, 720, 736].contains(n)) {
            let mut b = REAL.to_vec();
            b.resize(n, 0);
            assert!(parse_slice0(&b).is_err(), "{n}");
        }
        let with = |at: usize, v: &[u8]| {
            let mut b = REAL.to_vec();
            b[at..at + v.len()].copy_from_slice(v);
            parse_slice0(&b)
        };
        assert!(with(0, b"rel").unwrap_err().contains("absolute"));
        assert!(with(0, &[b'/'; 512]).unwrap_err().contains("absolute"));
        assert!(
            with(608, &0o170_000u32.to_le_bytes())
                .unwrap_err()
                .contains("type")
        );
        assert!(
            with(608, &0x0010_81a0u32.to_le_bytes())
                .unwrap_err()
                .contains("type")
        );
        for mode in [0o106_755u32, 0o041_777, 0o042_750] {
            assert_eq!(with(608, &mode.to_le_bytes()).unwrap().mode, mode);
        }
        assert!(with(632, &[0xff; 8]).unwrap_err().contains("size"));
        assert!(with(648, &[0xff; 8]).unwrap_err().contains("blocks"));
        assert!(
            with(680, &1_000_000_000u64.to_le_bytes())
                .unwrap_err()
                .contains("nanoseconds")
        );
        for i in 0..REAL.len() * 8 {
            let _ = with(i / 8, &[REAL[i / 8] ^ 1 << (i % 8)]);
        }
    }

    #[test]
    fn a_digest_is_32_digits_or_none() {
        let good = b"00112233445566778899aabbccddeeff";
        assert_eq!(digest(good).unwrap()[15], 0xff);
        assert_eq!(digest(&[b"\\", &good[..]].concat()), digest(good));
        for none in [
            &b""[..],
            b"IGNORE",
            &good[1..],
            b"+0112233445566778899aabbccddeeff",
        ] {
            assert_eq!(digest(none), None);
        }
    }

    #[test]
    fn an_image_is_one_by_its_name_or_its_flag() {
        let mut s = parse_slice0(REAL).unwrap();
        s.ntfs = true;
        assert!(s.is_image());
        s.ntfs = false;
        // Each of the first three would be made as `dev/sda`.
        for (name, image) in [
            (&b"/dev/sda"[..], true),
            (b"//dev/sda", true),
            (b"/./dev//sda", true),
            (b"/dev/../x", true),
            (b"/device", false),
            (b"/a/dev/sda", false),
        ] {
            s.name = name.to_vec();
            assert_eq!(s.is_image(), image, "{}", crate::entry::show(name));
        }
        s.ntfs = false;
        s.name = b"/dev/sda1".to_vec();
        assert!(s.is_image());
        s.name = b"/device".to_vec();
        assert!(!s.is_image());
    }
}
