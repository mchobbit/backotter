//! Reading files off a FAT12, FAT16 or FAT32 file system without mounting
//! it: the rescue stick's config partition (stick.rs, holt-json.md's
//! `bko-holt-stick`), read through its own device or the boot disk's.
//!
//! Read-only, and nothing on the disk is trusted: every size and cluster
//! number is checked against the volume before it's used, a cluster chain
//! that loops or leaves the volume is an error, and the caller gives each
//! read its limit.  Long names (VFAT) are read when their checksum matches
//! the short entry after them, else the short name is used; names compare
//! without regard to ASCII case, as FAT's do.  `probe/fat.rs` reads only the
//! boot sector, for the dump; this reads directories and files.

use crate::bytes::{ByteSource, le16, le32, sub, u8_at};
use std::cell::OnceCell;

pub mod used;

// --- The volume --------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Fat12,
    Fat16,
    Fat32,
}

/// An open FAT volume.  On the disk: the reserved sectors (the boot sector
/// first), the FATs, FAT12/16's root directory, the data clusters.
pub struct Volume<'a> {
    src: &'a dyn ByteSource,
    pub kind: Kind,
    /// The boot sector's volume serial (`blkid`'s UUID, `XXXX-XXXX`).
    pub serial: Option<u32>,
    /// The boot sector's label, trailing spaces dropped.
    pub boot_label: Option<String>,
    cluster_bytes: u64,
    /// The first FAT's offset.
    fat_start: u64,
    /// The size of each FAT.
    fat_bytes: u64,
    /// FAT12/16's fixed root directory: its offset and size.
    root: (u64, u64),
    /// FAT32's root directory: its first cluster (0 on FAT12/16).
    root_cluster: u32,
    /// The offset of cluster 2, the first there is.
    data_start: u64,
    /// How many data clusters there are (2 to clusters + 1 are valid).
    clusters: u32,
    /// The first FAT, or why it can't be had, once it has been asked for.
    fat: OnceCell<Result<Vec<u8>, String>>,
}

impl<'a> Volume<'a> {
    /// The volume on SRC, from its boot sector.  An error says why it isn't
    /// a FAT file system this can read.
    pub fn open(src: &'a dyn ByteSource) -> Result<Self, String> {
        // autorewritten
        let boot = src
            .read_exact_at(0, 512)
            .ok_or("its first sector can't be read")?;
        if !matches!(boot[0], 0xeb | 0xe9) || boot[510..] != [0x55, 0xaa] {
            return Err("no FAT boot sector".into());
        }
        // Its fields, by offset.  In 64 bits, no sum or product below overflows.
        let byte = |at| u64::from(u8_at(&boot, at));
        let word = |at| u64::from(le16(&boot, at));
        let dword = |at| u64::from(le32(&boot, at));

        let sector_bytes = word(11);
        let cluster_sectors = byte(13);
        let reserved_sectors = word(14);
        let fats = byte(16);
        let root_entries = word(17);
        if !matches!(sector_bytes, 512 | 1024 | 2048 | 4096)
            || !cluster_sectors.is_power_of_two()
            || reserved_sectors == 0
            || !(1..=4).contains(&fats)
        {
            return Err("its boot sector's geometry isn't FAT's".into());
        }

        // Each size has a 16-bit field, and a 32-bit one used when that is 0.
        // Only FAT32 gives its FAT's size in 32 bits.
        let is_fat32 = word(22) == 0;
        let fat_sectors = if is_fat32 { dword(36) } else { word(22) };
        let total_sectors = if word(19) == 0 { dword(32) } else { word(19) };
        if fat_sectors == 0 || total_sectors == 0 {
            return Err("its boot sector gives no FAT size or no size".into());
        }

        let first_root_sector = reserved_sectors + fats * fat_sectors;
        let root_sectors = (root_entries * 32).div_ceil(sector_bytes);
        let first_data_sector = first_root_sector + root_sectors;
        let data_sectors = total_sectors
            .checked_sub(first_data_sector)
            .ok_or("its FATs are bigger than the volume")?;
        let volume_bytes = total_sectors * sector_bytes;
        if volume_bytes > src.size() {
            return Err(format!(
                "its boot sector says {volume_bytes} bytes, and the partition has {}",
                src.size()
            ));
        }
        let Ok(clusters @ 1..=0x0fff_fff5) = u32::try_from(data_sectors / cluster_sectors) else {
            return Err("no data clusters, or more than FAT32 has".into());
        };

        let (kind, entry_bits) = match clusters {
            _ if is_fat32 => (Kind::Fat32, 32),
            ..4085 => (Kind::Fat12, 12),
            _ => (Kind::Fat16, 16),
        };
        let fat_bytes = fat_sectors * sector_bytes;
        // The FAT itself must hold an entry for every cluster.
        if fat_bytes * 8 < (u64::from(clusters) + 2) * entry_bits {
            return Err("its FAT is too small for its clusters".into());
        }

        let (serial, boot_label) = boot_ids(&boot);
        Ok(Volume {
            src,
            kind,
            serial,
            boot_label,
            cluster_bytes: cluster_sectors * sector_bytes,
            fat_start: reserved_sectors * sector_bytes,
            fat_bytes,
            root: (
                first_root_sector * sector_bytes,
                root_sectors * sector_bytes,
            ),
            root_cluster: if is_fat32 {
                le32(&boot, 44) & 0x0fff_ffff
            } else {
                0
            },
            data_start: first_data_sector * sector_bytes,
            clusters,
            fat: OnceCell::new(),
        })
    }

    /// The volume serial as blkid shows it (`3F2A-9C71`).
    pub fn serial_text(&self) -> Option<String> {
        self.serial
            .map(|s| format!("{:04X}-{:04X}", s >> 16, s & 0xffff))
    }

    /// The root directory's volume-label entry, the label people see.
    pub fn dir_label(&self) -> Option<String> {
        // By its attributes: a label, not a directory, and not a piece of a
        // long name, which has all of the low four.
        let is_label = |attr: u8| attr & 0x18 == 0x08 && attr & 0x0f != 0x0f;
        self.root_bytes()
            .ok()?
            .chunks_exact(32)
            // A first byte of 0 ends the directory; 0xe5 marks a deleted entry.
            .take_while(|entry| entry[0] != 0)
            .find(|entry| entry[0] != 0xe5 && is_label(entry[11]))
            .and_then(|entry| crate::bytes::label(&entry[..11]))
    }
}

/// A FAT boot sector B's volume serial and label, from its extended boot
/// record: at FAT32's offsets when it gives no 16-bit FAT size (as
/// `Volume::open` tells FAT32), else FAT12/16's.  None for each without
/// the record's signature.  For a reader of the first sector only.
pub fn boot_ids(b: &[u8]) -> (Option<u32>, Option<String>) {
    let record = if le16(b, 22) == 0 { 64 } else { 36 };
    if u8_at(b, record + 2) != 0x29 {
        return (None, None);
    }
    let serial = le32(b, record + 3);
    let label = crate::bytes::label(sub(b, record + 7, 11));
    (Some(serial), label)
}

// --- Clusters ----------------------------------------------------------------

/// The most of the first FAT this reads into memory (a 256 MiB FAT16 has
/// 128 KiB of it; a FAT32 of 2 TiB with 32 KiB clusters 256 MiB).
const FAT_MAX: u64 = 16 << 20;

/// The most `read_chain` reads at once: two of the largest clusters.
const RUN_MAX: u64 = 1 << 20;

impl Volume<'_> {
    /// The first FAT, read when first asked for.  A failure is kept too: it
    /// isn't tried again.
    fn fat(&self) -> Result<&[u8], String> {
        self.fat
            .get_or_init(|| self.read_first_fat())
            .as_deref()
            .map_err(Clone::clone)
    }

    /// The first FAT, as much of it as the clusters have entries.
    fn read_first_fat(&self) -> Result<Vec<u8>, String> {
        // autorewritten
        // Entries 0 and 1 are no cluster's.
        let entries = u64::from(self.clusters) + 2;
        let need = match self.kind {
            Kind::Fat12 => entries * 3 / 2 + 1,
            Kind::Fat16 => entries * 2,
            Kind::Fat32 => entries * 4,
        };
        let need = need.min(self.fat_bytes);
        if need > FAT_MAX {
            return Err(format!(
                "its FAT is {need} bytes, more than this reads ({FAT_MAX})"
            ));
        }
        self.src
            .read_exact_at(self.fat_start, need as usize)
            .ok_or_else(|| "its FAT can't be read".into())
    }

    /// Whether the volume has a cluster C: they are numbered from 2.
    fn has_cluster(&self, c: u32) -> bool {
        (2..=self.clusters + 1).contains(&c)
    }

    /// The cluster after C, one the volume has, in its chain: None at the
    /// chain's end.  A free, bad or out-of-range entry is an error: a chain
    /// never reaches one.
    fn next(&self, c: u32) -> Result<Option<u32>, String> {
        // autorewritten
        let fat = self.fat()?;
        let i = c as usize;
        // C's entry is inside the FAT: `open` checked that every cluster's
        // is.  (Past its end le16 and le32 would give 0, a free cluster.)
        let (entry, end_mark) = match self.kind {
            Kind::Fat12 => {
                // Two entries share three bytes: the even one has the low bits.
                let bits = u32::from(le16(fat, i + i / 2));
                let entry = if i % 2 == 0 { bits & 0xfff } else { bits >> 4 };
                (entry, 0xff8)
            }
            Kind::Fat16 => (u32::from(le16(fat, i * 2)), 0xfff8),
            // The top four bits are reserved.
            Kind::Fat32 => (le32(fat, i * 4) & 0x0fff_ffff, 0x0fff_fff8),
        };
        if entry >= end_mark {
            Ok(None)
        } else if self.has_cluster(entry) {
            Ok(Some(entry))
        } else {
            Err(format!(
                "cluster {c}'s FAT entry ({entry:#x}) is free, bad or past the volume's end"
            ))
        }
    }

    /// The clusters of the chain from FIRST, at most MAX of them.
    fn chain(&self, first: u32, max: u64) -> Result<Vec<u32>, String> {
        // autorewritten
        if !self.has_cluster(first) {
            return Err(format!(
                "a file starts at cluster {first}, which the volume hasn't"
            ));
        }
        // A chain with more clusters than the volume must loop.
        let max = max.min(u64::from(self.clusters));
        let mut chain = vec![first];
        let mut last = first;
        while let Some(next) = self.next(last)? {
            if chain.len() as u64 >= max {
                return Err("a cluster chain is longer than its file, or loops".into());
            }
            chain.push(next);
            last = next;
        }
        Ok(chain)
    }

    /// Where cluster C (2 or more) starts.
    fn cluster_offset(&self, c: u32) -> u64 {
        self.data_start + u64::from(c - 2) * self.cluster_bytes
    }

    /// The bytes of the chain from FIRST, at most `MAX_CLUSTERS` long.
    ///
    /// Each run of adjacent clusters is one read, up to `RUN_MAX` bytes: on a
    /// BSD's or illumos' raw device, with no readahead, a 64 MiB
    /// system.json read a cluster at a time is 16384 USB reads.
    fn read_chain(&self, first: u32, max_clusters: u64) -> Result<Vec<u8>, String> {
        // autorewritten
        let chain = self.chain(first, max_clusters)?;
        let run_max = (RUN_MAX / self.cluster_bytes) as u32;
        let mut out = Vec::new();
        for (c, count) in runs(&chain, run_max) {
            let len = u64::from(count) * self.cluster_bytes;
            let run = self
                .src
                .read_exact_at(self.cluster_offset(c), len as usize)
                .ok_or_else(|| format!("cluster {c} can't be read"))?;
            out.extend_from_slice(&run);
        }
        Ok(out)
    }

    /// The root directory's bytes: a chain on FAT32, else at a fixed place.
    fn root_bytes(&self) -> Result<Vec<u8>, String> {
        if self.kind == Kind::Fat32 {
            // One cluster more than the limit fills, so that `read_dir` sees
            // a directory just past it and says so.
            let max = (DIR_ENTRIES_MAX as u64 * 32).div_ceil(self.cluster_bytes) + 1;
            return self.read_chain(self.root_cluster, max);
        }
        let (offset, len) = self.root;
        self.src
            .read_exact_at(offset, len as usize)
            .ok_or_else(|| "the root directory can't be read".into())
    }
}

/// CHAIN as runs of adjacent clusters (the first, how many), each at most
/// MAX long.
fn runs(chain: &[u32], max: u32) -> Vec<(u32, u32)> {
    // autorewritten
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for &c in chain {
        match runs.last_mut() {
            Some((first, count)) if *count < max && first.checked_add(*count) == Some(c) => {
                *count += 1;
            }
            _ => runs.push((c, 1)),
        }
    }
    runs
}

// --- Directories and files ---------------------------------------------------

/// The most entries one directory may have here: reading one with more is
/// an error.
pub const DIR_ENTRIES_MAX: usize = 16384;

/// A file or directory in a directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Its long name, or its short one (`NAME.EXT`, lower-cased as the
    /// entry's case flags say).
    pub name: String,
    pub dir: bool,
    /// Its first cluster (0 for an empty file).
    pub cluster: u32,
    /// Its size in bytes (0 for a directory).
    pub size: u32,
}

/// A piece of a long name, from a directory entry of its own: its number
/// (from 1, with 0x40 added on the name's last), 13 UTF-16 units of the name,
/// and the checksum of the short name it goes with.
type Piece = (u8, [u16; 13], u8);

impl Volume<'_> {
    /// The entries of directory DIR (the root when None), without `.`,
    /// `..`, deleted entries and the volume label.  Err when DIR isn't a
    /// directory, or is one at cluster 0 or 1 (damaged), or its chain is
    /// broken.
    pub fn read_dir(&self, dir: Option<&Entry>) -> Result<Vec<Entry>, String> {
        // autorewritten
        let raw = match dir {
            None => self.root_bytes()?,
            Some(dir) => self.dir_bytes(dir)?,
        };
        let mut entries = Vec::new();
        // The pieces of a long name come right before the entry they name.
        let mut pieces: Vec<Piece> = Vec::new();
        // A first byte of 0 ends the directory; 0xe5 marks a deleted entry.
        for e in raw.chunks_exact(32).take_while(|e| e[0] != 0) {
            let is_deleted = e[0] == 0xe5;
            if !is_deleted && e[11] & 0x3f == 0x0f {
                pieces.push(long_name_piece(e));
                continue;
            }
            let is_label = e[11] & 0x08 != 0;
            let is_dots = matches!(&e[..11], b".          " | b"..         ");
            if !(is_deleted || is_label || is_dots) {
                entries.push(self.entry(e, &pieces));
            }
            // Any other entry, skipped or not, ends the pieces before it.
            pieces.clear();
        }
        if entries.len() > DIR_ENTRIES_MAX {
            return Err(format!(
                "a directory has more than {DIR_ENTRIES_MAX} entries"
            ));
        }
        Ok(entries)
    }

    /// The entries of DIR, not the root, as they are on the disk.
    fn dir_bytes(&self, dir: &Entry) -> Result<Vec<u8>, String> {
        // autorewritten
        let (name, cluster) = (&dir.name, dir.cluster);
        if !dir.dir {
            return Err(format!("{name} isn't a directory"));
        }
        // Only `..` of a directory in the root says cluster 0, and
        // `read_dir` skips `..`: any other directory there is damaged,
        // not the root again (ext-audit 012).
        if cluster < 2 {
            return Err(format!(
                "{name}: a directory at cluster {cluster}, which no directory has"
            ));
        }
        // One cluster more than the limit fills, so that `read_dir` sees a
        // directory just past it and says so.
        let max = (DIR_ENTRIES_MAX as u64 * 32).div_ceil(self.cluster_bytes) + 1;
        self.read_chain(cluster, max)
    }

    /// The file or directory that the 32 bytes E describe, PIECES before it.
    fn entry(&self, e: &[u8], pieces: &[Piece]) -> Entry {
        // autorewritten
        let short = &e[..11];
        let dir = e[11] & 0x10 != 0;
        // Only on FAT32 are bytes 20 and 21 the cluster's high half.
        let high = if self.kind == Kind::Fat32 {
            le16(e, 20)
        } else {
            0
        };
        Entry {
            name: long_name(pieces, short).unwrap_or_else(|| short_name(short, e[12])),
            dir,
            cluster: (u32::from(high) << 16) | u32::from(le16(e, 26)),
            size: if dir { 0 } else { le32(e, 28) },
        }
    }

    /// The entry at PATH (`backotter/machines`, slash-separated, from the
    /// root), its names compared without regard to ASCII case.  None when
    /// there is none, and for the root, which has no entry.
    pub fn find(&self, path: &str) -> Result<Option<Entry>, String> {
        // autorewritten
        let mut at: Option<Entry> = None;
        for part in path.split('/').filter(|p| !p.is_empty()) {
            if at.as_ref().is_some_and(|e| !e.dir) {
                return Ok(None);
            }
            at = self
                .read_dir(at.as_ref())?
                .into_iter()
                .find(|e| e.name.eq_ignore_ascii_case(part));
            if at.is_none() {
                return Ok(None);
            }
        }
        Ok(at)
    }

    /// The bytes of file E, which must be no bigger than MAX: a bigger one
    /// is an error, read no further.
    pub fn read_file(&self, e: &Entry, max: u64) -> Result<Vec<u8>, String> {
        // autorewritten
        let name = &e.name;
        if e.dir {
            return Err(format!("{name} is a directory"));
        }
        let size = u64::from(e.size);
        if size > max {
            return Err(format!("{name} is {size} bytes, more than {max}"));
        }
        if size == 0 {
            return Ok(Vec::new());
        }
        let mut bytes = self.read_chain(e.cluster, size.div_ceil(self.cluster_bytes))?;
        let held = bytes.len();
        if (held as u64) < size {
            return Err(format!(
                "{name} is {size} bytes, and its clusters hold {held}"
            ));
        }
        bytes.truncate(size as usize);
        Ok(bytes)
    }
}

/// The piece of a long name that the 32 bytes E hold.
fn long_name_piece(e: &[u8]) -> Piece {
    let units = [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30].map(|at| le16(e, at));
    (e[0], units, e[13])
}

/// The long name the pieces before SHORT spell, when they are whole: in
/// order from the last, numbered down to 1, each with SHORT's checksum.
fn long_name(pieces: &[Piece], short: &[u8]) -> Option<String> {
    // autorewritten
    let (last, _, _) = pieces.first()?;
    if last & 0x40 == 0 {
        return None;
    }
    let checksum = short
        .iter()
        .fold(0u8, |sum, &c| sum.rotate_right(1).wrapping_add(c));
    let in_order = || pieces.iter().rev();
    // Counted from 1, so the last piece's number is how many there are.
    let whole = in_order()
        .zip(1..)
        .all(|(&(number, _, sum), n)| usize::from(number & 0x1f) == n && sum == checksum);
    if !whole {
        return None;
    }
    // A name that doesn't fill its last piece ends with a 0.
    let units: Vec<u16> = in_order()
        .flat_map(|&(_, units, _)| units)
        .take_while(|&unit| unit != 0)
        .collect();
    String::from_utf16(&units)
        .ok()
        .filter(|name| !name.is_empty())
}

/// An 8.3 entry's name, `NAME.EXT`; byte 12's flags lower-case the base
/// (0x08) or the extension (0x10), as Windows writes `system.txt`.
fn short_name(s: &[u8], flags: u8) -> String {
    // autorewritten
    let text = |bytes: &[u8], lower: bool| {
        // 0x05 stands for 0xe5, which would mark the entry deleted.
        let text: String = bytes
            .iter()
            .map(|&b| char::from(if b == 0x05 { 0xe5 } else { b }))
            .collect();
        let text = text.trim_end_matches(' ');
        if lower {
            text.to_ascii_lowercase()
        } else {
            text.to_string()
        }
    };
    let base = text(&s[..8], flags & 0x08 != 0);
    let extension = text(&s[8..11], flags & 0x10 != 0);
    if extension.is_empty() {
        base
    } else {
        format!("{base}.{extension}")
    }
}

// --- Images for tests --------------------------------------------------------

/// FAT images for tests: FAT16 laid out as `mkfs.fat -F 16` does
/// (512-byte sectors, 4 sectors a cluster, 512 root entries), FAT12 and
/// FAT32 by `fat`'s geometry, with directories and files under long names
/// as mtools' `mcopy` writes them.  Not cfg(test): the integration tests
/// (tests/json_cli.rs) make sticks too.
#[doc(hidden)]
pub mod testimg {
    use super::Kind;

    /// A file or directory to put in an image.
    pub enum Node {
        File(String, Vec<u8>),
        Dir(String, Vec<Self>),
    }

    pub fn file(name: &str, data: impl AsRef<[u8]>) -> Node {
        Node::File(name.to_string(), data.as_ref().to_vec())
    }

    pub fn dir(name: &str, nodes: Vec<Node>) -> Node {
        Node::Dir(name.to_string(), nodes)
    }

    /// A volume's layout, in 512-byte sectors: two FATs of FATSZ sectors
    /// each after RESERVED, then (FAT12/16) `ROOT_ENTRIES` root entries, then
    /// clusters of SPC sectors; FIRST the first cluster stored (2, or past
    /// 65535 to try FAT32's high cluster bits).
    #[derive(Clone, Copy)]
    pub struct Geometry {
        pub kind: Kind,
        pub total: u32,
        pub spc: usize,
        pub reserved: usize,
        pub fatsz: usize,
        pub root_entries: usize,
        pub first: u32,
    }

    /// Offsets and sizes in bytes.
    impl Geometry {
        fn fat_offset(&self, copy: usize) -> usize {
            (self.reserved + copy * self.fatsz) * 512
        }

        fn root_offset(&self) -> usize {
            self.fat_offset(2)
        }

        fn root_bytes(&self) -> usize {
            self.root_entries * 32
        }

        fn cluster_offset(&self, c: u32) -> usize {
            self.root_offset() + self.root_bytes() + (c as usize - 2) * self.cluster_bytes()
        }

        fn cluster_bytes(&self) -> usize {
            self.spc * 512
        }
    }

    /// Directory records' attributes.
    const LABEL: u8 = 0x08;
    const LONG_NAME: u8 = 0x0f;
    const DIRECTORY: u8 = 0x10;
    const ARCHIVE: u8 = 0x20;

    /// The image: TOTAL sectors, the boot sector's SERIAL and LABEL, the
    /// root's NODES.
    pub fn fat16(total: u16, serial: u32, label: &str, nodes: &[Node]) -> Vec<u8> {
        // autoreviewed: original kept
        let g = Geometry {
            kind: Kind::Fat16,
            total: u32::from(total),
            spc: 4,
            reserved: 4,
            fatsz: 64,
            root_entries: 512,
            first: 2,
        };
        fat(g, serial, label, nodes)
    }

    /// An image of geometry G, its boot sector's SERIAL and LABEL, the
    /// root's NODES.
    pub fn fat(g: Geometry, serial: u32, label: &str, nodes: &[Node]) -> Vec<u8> {
        // autorewritten
        let mut b = Builder {
            img: boot(g, serial, label),
            g,
            next: g.first,
            short_names: 0,
        };
        // The entries of clusters 0 and 1, which don't exist: the media byte
        // (0xf8) with all higher bits set, and an end mark.
        b.set_fat(0, b.end_mark() - 7);
        b.set_fat(1, b.end_mark());

        let mut root = Vec::new();
        if !label.is_empty() {
            root.extend(b.record(label, LABEL, 0, 0));
        }
        for node in nodes {
            root.extend(b.node(node));
        }
        if g.kind == Kind::Fat32 {
            let cluster = b.store_dir(root);
            put(&mut b.img, 44, &cluster.to_le_bytes());
        } else {
            assert!(root.len() <= g.root_bytes());
            put(&mut b.img, g.root_offset(), &root);
        }
        b.img
    }

    /// Writes BYTES into BUF at offset AT.
    fn put(buf: &mut [u8], at: usize, bytes: &[u8]) {
        buf[at..at + bytes.len()].copy_from_slice(bytes);
    }

    /// NAME, a short name or a label, filled up with spaces.
    fn padded(name: &str) -> [u8; 11] {
        let mut field = [b' '; 11];
        put(&mut field, 0, name.as_bytes());
        field
    }

    /// The boot sector of such a volume, the rest zeros.
    fn boot(g: Geometry, serial: u32, label: &str) -> Vec<u8> {
        // autorewritten
        let mut img = vec![0u8; g.total as usize * 512];
        put(&mut img, 0, &[0xeb, 0x3c, 0x90]);
        put(&mut img, 3, b"mkfs.fat");
        put(&mut img, 11, &512u16.to_le_bytes());
        img[13] = g.spc as u8;
        put(&mut img, 14, &(g.reserved as u16).to_le_bytes());
        img[16] = 2; // FATs
        put(&mut img, 17, &(g.root_entries as u16).to_le_bytes());
        match u16::try_from(g.total) {
            Ok(total) if g.kind != Kind::Fat32 => put(&mut img, 19, &total.to_le_bytes()),
            _ => put(&mut img, 32, &g.total.to_le_bytes()),
        }
        img[21] = 0xf8; // the media byte: a hard disk
        // The extended boot record comes after FAT32's own fields.
        let record = if g.kind == Kind::Fat32 {
            put(&mut img, 36, &(g.fatsz as u32).to_le_bytes());
            64
        } else {
            put(&mut img, 22, &(g.fatsz as u16).to_le_bytes());
            36
        };
        let label = if label.is_empty() { "NO NAME" } else { label };
        let kind = match g.kind {
            Kind::Fat12 => b"FAT12   ",
            Kind::Fat16 => b"FAT16   ",
            Kind::Fat32 => b"FAT32   ",
        };
        img[record + 2] = 0x29;
        put(&mut img, record + 3, &serial.to_le_bytes());
        put(&mut img, record + 7, &padded(label));
        put(&mut img, record + 18, kind);
        put(&mut img, 510, &[0x55, 0xaa]);
        img
    }

    struct Builder {
        img: Vec<u8>,
        g: Geometry,
        /// The next cluster to store in.
        next: u32,
        /// How many short names were given out: each is the next number.
        short_names: u16,
    }

    impl Builder {
        /// The FAT entry of a chain's last cluster.
        fn end_mark(&self) -> u32 {
            match self.g.kind {
                Kind::Fat12 => 0xfff,
                Kind::Fat16 => 0xffff,
                Kind::Fat32 => 0x0fff_ffff,
            }
        }

        /// Makes cluster C's entry V in both FATs.
        fn set_fat(&mut self, c: u32, v: u32) {
            // autorewritten
            let i = c as usize;
            let low = v as u16;
            for copy in 0..2 {
                let fat = self.g.fat_offset(copy);
                match self.g.kind {
                    Kind::Fat12 => {
                        // Two entries share three bytes: keep the other's
                        // half of the middle one.
                        let at = fat + i + i / 2;
                        let old = crate::bytes::le16(&self.img, at);
                        let new = if i % 2 == 0 {
                            (old & 0xf000) | (low & 0x0fff)
                        } else {
                            (old & 0x000f) | (low << 4)
                        };
                        put(&mut self.img, at, &new.to_le_bytes());
                    }
                    Kind::Fat16 => put(&mut self.img, fat + 2 * i, &low.to_le_bytes()),
                    Kind::Fat32 => put(&mut self.img, fat + 4 * i, &v.to_le_bytes()),
                }
            }
        }

        /// DATA in a new chain of clusters: its first (0 when empty).
        fn store(&mut self, data: &[u8]) -> u32 {
            // autorewritten
            if data.is_empty() {
                return 0;
            }
            let first = self.next;
            for piece in data.chunks(self.g.cluster_bytes()) {
                let c = self.next;
                put(&mut self.img, self.g.cluster_offset(c), piece);
                self.set_fat(c, c + 1);
                self.next += 1;
            }
            self.set_fat(self.next - 1, self.end_mark());
            first
        }

        /// A directory's RECORDS in a new chain, zeros after them to fill its
        /// last cluster (at least one cluster): its first.
        fn store_dir(&mut self, mut records: Vec<u8>) -> u32 {
            let len = records.len().max(1);
            records.resize(len.next_multiple_of(self.g.cluster_bytes()), 0);
            self.store(&records)
        }

        /// The directory records for NODE, long-name pieces first.
        fn node(&mut self, node: &Node) -> Vec<u8> {
            // autorewritten
            let (name, attr, cluster, size) = match node {
                Node::File(name, data) => (name, ARCHIVE, self.store(data), data.len() as u32),
                Node::Dir(name, nodes) => {
                    let mut records = Vec::new();
                    records.extend(self.record(".", DIRECTORY, 0, 0));
                    records.extend(self.record("..", DIRECTORY, 0, 0));
                    for node in nodes {
                        records.extend(self.node(node));
                    }
                    (name, DIRECTORY, self.store_dir(records), 0)
                }
            };
            self.short_names += 1;
            let short = format!("BKO{:05}", self.short_names);

            let mut records = long_name(name, &short);
            records.extend(self.record(&short, attr, cluster, size));
            records
        }

        /// The directory record with the short name or label SHORT.
        fn record(&self, short: &str, attr: u8, cluster: u32, size: u32) -> [u8; 32] {
            // autorewritten
            let mut record = [0u8; 32];
            put(&mut record, 0, &padded(short));
            record[11] = attr;
            if self.g.kind == Kind::Fat32 {
                put(&mut record, 20, &((cluster >> 16) as u16).to_le_bytes());
            }
            put(&mut record, 26, &(cluster as u16).to_le_bytes());
            put(&mut record, 28, &size.to_le_bytes());
            record
        }
    }

    /// The directory records that give SHORT the long name NAME: 13 UTF-16
    /// units in each, the name's last piece first.
    fn long_name(name: &str, short: &str) -> Vec<u8> {
        // autorewritten
        let short_sum = padded(short)
            .iter()
            .fold(0u8, |sum, &c| sum.rotate_right(1).wrapping_add(c));
        let mut units: Vec<u16> = name.encode_utf16().collect();
        // A last piece that isn't full: a 0, then 0xffff.
        if units.len() % 13 != 0 {
            units.push(0);
            units.resize(units.len().next_multiple_of(13), 0xffff);
        }
        let mut records = Vec::new();
        for (i, piece) in units.chunks(13).enumerate().rev() {
            let mut record = [0u8; 32];
            record[0] = i as u8 + 1;
            if records.is_empty() {
                record[0] |= 0x40; // the name's last piece
            }
            record[11] = LONG_NAME;
            record[13] = short_sum;
            let offsets = [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30];
            for (at, unit) in offsets.into_iter().zip(piece) {
                put(&mut record, at, &unit.to_le_bytes());
            }
            records.extend(record);
        }
        records
    }
}

// --- Tests -------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::testimg::{self, Geometry, dir, fat16, file};
    use super::*;
    use crate::bytes::MemSource;
    use std::cell::RefCell;

    const SERIAL: u32 = 0x3f2a_9c71;
    const MACHINE: &str = "0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90";
    const SYSTEM_JSON: &str = "backotter/machines/0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90/system.json";

    /// `fat16`'s layout: where its FATs and its root directory are.
    const FATS: [usize; 2] = [4 * 512, (4 + 64) * 512];
    const ROOT: usize = (4 + 2 * 64) * 512;

    /// What `system.json` holds: several clusters of any size used here.
    fn big() -> Vec<u8> {
        (0..10_000u32).map(|i| (i % 251) as u8).collect()
    }

    /// A stick's files, and N more in the root.
    fn tree(n: usize) -> Vec<testimg::Node> {
        // autorewritten
        let machine = vec![file("system.json", big()), file("system.json.sha256", b"x")];
        let mut nodes = vec![
            dir(
                "backotter",
                vec![
                    file("stick.json", b"{}"),
                    dir("machines", vec![dir(MACHINE, machine)]),
                ],
            ),
            file("README.txt", b"hello"),
        ];
        nodes.extend((0..n).map(|k| file(&format!("file number {k:02}.txt"), format!("{k}"))));
        nodes
    }

    /// A FAT16 stick.
    fn img() -> Vec<u8> {
        fat16(32768, SERIAL, "BACKOTTER", &tree(0))
    }

    fn put(img: &mut [u8], at: usize, bytes: &[u8]) {
        img[at..at + bytes.len()].copy_from_slice(bytes);
    }

    /// The entry at PATH, which must be there.
    #[track_caller]
    fn find(v: &Volume<'_>, path: &str) -> Entry {
        match v.find(path) {
            Ok(Some(entry)) => entry,
            other => panic!("{:?}: {path}: {other:?}", v.kind),
        }
    }

    /// The names in directory DIR (the root when None).
    #[track_caller]
    fn names(v: &Volume<'_>, dir: Option<&Entry>) -> Vec<String> {
        match v.read_dir(dir) {
            Ok(entries) => entries.into_iter().map(|e| e.name).collect(),
            Err(e) => panic!("{:?}: {dir:?}: {e}", v.kind),
        }
    }

    /// RESULT, of the case WHAT, must be an error with WORDS in it.
    #[track_caller]
    fn assert_fails<T>(what: &str, result: Result<T, String>, words: &str) {
        match result {
            Ok(_) => panic!("{what}: no error, not {words:?}"),
            Err(e) => assert!(e.contains(words), "{what}: {e:?}, not {words:?}"),
        }
    }

    /// A disk of SIZE bytes, IMG and then zeros, that notes each read and
    /// can't read byte BAD.
    struct Disk {
        img: MemSource,
        size: u64,
        bad: Option<u64>,
        /// Each read's offset and length.
        reads: RefCell<Vec<(u64, usize)>>,
    }

    impl Disk {
        fn new(img: Vec<u8>) -> Self {
            Self {
                size: img.len() as u64,
                img: MemSource(img),
                bad: None,
                reads: RefCell::default(),
            }
        }
    }

    impl ByteSource for Disk {
        fn size(&self) -> u64 {
            self.size
        }
        fn read_at(&self, offset: u64, len: usize) -> Vec<u8> {
            self.reads.borrow_mut().push((offset, len));
            let end = offset + len as u64;
            if end > self.size || self.bad.is_some_and(|bad| (offset..end).contains(&bad)) {
                return Vec::new();
            }
            let mut bytes = self.img.read_at(offset, len);
            bytes.resize(len, 0);
            bytes
        }
    }

    // Whole volumes of each kind.

    /// V must hold `tree(N)`, with the serial and label it was made with.
    #[track_caller]
    fn assert_holds_tree(v: &Volume<'_>, n: usize) {
        // autorewritten
        let kind = v.kind;
        assert_eq!(v.serial_text().as_deref(), Some("3F2A-9C71"), "{kind:?}");
        assert_eq!(v.boot_label.as_deref(), Some("BACKOTTER"), "{kind:?}");
        assert_eq!(v.dir_label().as_deref(), Some("BACKOTTER"), "{kind:?}");

        let root = names(v, None);
        assert_eq!(root.len(), 2 + n, "{kind:?}: {root:?}");
        assert_eq!(root[..2], ["backotter", "README.txt"], "{kind:?}");
        let machines = find(v, "BACKOTTER/Machines");
        assert!(machines.dir, "{kind:?}: {machines:?}");
        assert_eq!(names(v, Some(&machines)), [MACHINE], "{kind:?}");

        let system = find(v, SYSTEM_JSON);
        assert_eq!((system.dir, system.size), (false, 10_000), "{kind:?}");
        // Read at just the limit; refused over it.
        let bytes = v.read_file(&system, 10_000).unwrap();
        assert!(bytes == big(), "{kind:?}: system.json's bytes differ");
        assert_fails("over the limit", v.read_file(&system, 9_999), "than 9999");

        let readme = v.read_file(&find(v, "/README.txt/"), 100);
        assert_eq!(readme.as_deref(), Ok(&b"hello"[..]), "{kind:?}");
        for k in 0..n {
            let path = format!("FILE NUMBER {k:02}.TXT");
            let bytes = v.read_file(&find(v, &path), 10).unwrap();
            assert_eq!(bytes, k.to_string().as_bytes(), "{kind:?}: {path}");
        }
        // The root has no entry, and a file nothing under it.
        for path in ["", "/", "nothing", "backotter/nothing", "README.txt/x"] {
            assert_eq!(v.find(path), Ok(None), "{kind:?}: {path:?}");
        }
    }

    #[test]
    fn fat16_volumes() {
        // autorewritten
        let mut img = img();
        let src = MemSource(img.clone());
        let v = Volume::open(&src).unwrap();
        assert_eq!(v.kind, Kind::Fat16);
        assert_holds_tree(&v, 0);

        // Bytes 20 and 21 of a short entry are FAT32's high half of the
        // cluster: here, whatever they are, the same is read.
        let root = &mut img[ROOT..][..512 * 32];
        for record in root.chunks_exact_mut(32).filter(|r| r[11] != 0x0f) {
            put(record, 20, &[0xff, 0xff]);
        }
        let src = MemSource(img);
        assert_holds_tree(&Volume::open(&src).unwrap(), 0);
    }

    #[test]
    fn fat12_volumes() {
        // autorewritten
        // 1011 clusters of 2 KiB: FAT12, whose 12-bit entries share bytes;
        // the 10 000-byte file's chain crosses odd and even entries.
        let g = Geometry {
            kind: Kind::Fat12,
            total: 4096,
            spc: 4,
            reserved: 4,
            fatsz: 8,
            root_entries: 512,
            first: 2,
        };
        let src = MemSource(testimg::fat(g, SERIAL, "BACKOTTER", &tree(3)));
        let v = Volume::open(&src).unwrap();
        assert_eq!(v.kind, Kind::Fat12);
        assert_holds_tree(&v, 3);
    }

    #[test]
    fn fat32_volumes_with_a_root_chain_and_high_clusters() {
        // autorewritten
        // 512-byte clusters from just below 65536, so chains cross into the
        // clusters whose number needs the entry's high 16 bits; a root of
        // 40 files is a chain of several clusters.
        let first = 0x1_0000 - 8;
        let clusters = first as usize + 200;
        let fatsz = ((clusters + 2) * 4).div_ceil(512);
        let g = Geometry {
            kind: Kind::Fat32,
            total: (32 + 2 * fatsz + clusters) as u32,
            spc: 1,
            reserved: 32,
            fatsz,
            root_entries: 0,
            first,
        };
        let mut img = testimg::fat(g, SERIAL, "BACKOTTER", &tree(40));
        let src = MemSource(img.clone());
        let v = Volume::open(&src).unwrap();
        assert_eq!(v.kind, Kind::Fat32);
        assert_holds_tree(&v, 40);

        // The image is what it's meant to be.
        assert!(v.root_cluster > 0xffff, "{}", v.root_cluster);
        let readme = find(&v, "README.txt").cluster;
        assert!(readme > 0xffff, "{readme}");
        let system = find(&v, SYSTEM_JSON).cluster;
        assert!(
            system < 0x1_0000 && system + 20 > 0x1_0000,
            "system.json's chain crosses 65536: {system}"
        );

        // The top four bits of a FAT entry, and of the root's cluster in the
        // boot sector, are reserved: whatever they are, the same is read.
        for entry in img[32 * 512..][..fatsz * 512].chunks_exact_mut(4) {
            entry[3] |= 0xf0;
        }
        img[47] |= 0xf0;
        let src = MemSource(img);
        assert_holds_tree(&Volume::open(&src).unwrap(), 40);
    }

    // The boot sector.

    #[test]
    fn boot_sectors_that_are_not_fat() {
        // autorewritten
        // Bytes written over a good boot sector, from an offset on.
        let cases: [(&str, usize, &[u8], &str); 15] = [
            ("no jump", 0, &[0], "no FAT boot sector"),
            ("no 0x55", 510, &[0], "no FAT boot sector"),
            ("no 0xaa", 511, &[0], "no FAT boot sector"),
            ("256-byte sectors", 11, &[0, 1], "geometry"),
            ("8192-byte sectors", 11, &[0, 32], "geometry"),
            ("0 sectors a cluster", 13, &[0], "geometry"),
            ("3 sectors a cluster", 13, &[3], "geometry"),
            ("no reserved sectors", 14, &[0, 0], "geometry"),
            ("no FATs", 16, &[0], "geometry"),
            ("5 FATs", 16, &[5], "geometry"),
            ("no size", 19, &[0, 0], "no size"),
            ("no FAT size, 16-bit or 32-bit", 22, &[0; 18], "no FAT size"),
            ("FATs of 65535 sectors", 22, &[0xff, 0xff], "bigger than"),
            ("only metadata", 19, &[4 + 128 + 32, 0], "no data clusters"),
            ("a FAT of one sector", 22, &[1, 0], "FAT is too small"),
        ];
        let good = img();
        for (what, at, bytes, words) in cases {
            let mut img = good.clone();
            put(&mut img, at, bytes);
            assert_fails(what, Volume::open(&MemSource(img)), words);
        }
        // Cut short: the boot sector says more than the partition has.
        for (len, words) in [
            (511, "first sector can't be read"),
            (1 << 20, "partition has 1048576"),
            (good.len() - 1, "partition has 16777215"),
        ] {
            let cut = MemSource(good[..len].to_vec());
            assert_fails(&format!("{len} bytes"), Volume::open(&cut), words);
        }
        let zeros = MemSource(vec![0; 4096]);
        assert_fails("zeros", Volume::open(&zeros), "no FAT boot sector");
    }

    #[test]
    fn the_cluster_count_tells_fat12_from_fat16() {
        // autorewritten
        for (clusters, kind) in [(4084, Kind::Fat12), (4085, Kind::Fat16)] {
            let g = Geometry {
                kind,
                total: 1 + 2 * 16 + 1 + clusters,
                spc: 1,
                reserved: 1,
                fatsz: 16,
                root_entries: 16,
                first: 2,
            };
            let src = MemSource(testimg::fat(g, 1, "", &[file("a", b"b")]));
            let v = Volume::open(&src).unwrap();
            assert_eq!((v.clusters, v.kind), (clusters, kind));
            assert_eq!(names(&v, None), ["a"], "{kind:?}");
        }
    }

    #[test]
    fn a_fat_needs_an_entry_for_every_cluster() {
        // autorewritten
        // The most clusters a FAT of so many sectors has entries for.
        for (kind, fatsz, most) in [
            (Kind::Fat12, 1, 339),
            (Kind::Fat16, 16, 4094),
            (Kind::Fat32, 1, 126),
        ] {
            let image = |clusters| {
                let g = Geometry {
                    kind,
                    total: 1 + 2 * fatsz + clusters,
                    spc: 1,
                    reserved: 1,
                    fatsz: fatsz as usize,
                    root_entries: 0,
                    first: 2,
                };
                MemSource(testimg::fat(g, 1, "", &[]))
            };
            let src = image(most);
            let v = Volume::open(&src).unwrap();
            assert_eq!((v.kind, v.clusters), (kind, most));
            let what = format!("{kind:?}, {} clusters", most + 1);
            assert_fails(&what, Volume::open(&image(most + 1)), "FAT is too small");
        }
    }

    #[test]
    fn boot_ids_need_the_records_signature() {
        // autorewritten
        let ids = (Some(SERIAL), Some("BACKOTTER".to_string()));
        let fat16 = img()[..512].to_vec();
        // FAT32's record is 28 bytes further on, and its 16-bit FAT size 0.
        let mut fat32 = fat16.clone();
        fat32.copy_within(36..62, 64);
        put(&mut fat32, 22, &[0, 0]);
        assert_eq!((fat32[66], le32(&fat32, 67)), (0x29, SERIAL));

        for (what, mut boot, signature) in [("FAT16", fat16, 38), ("FAT32", fat32, 66)] {
            assert_eq!(boot_ids(&boot), ids, "{what}");
            boot[signature] = 0;
            assert_eq!(boot_ids(&boot), (None, None), "{what}, no signature");
        }
        assert_eq!(boot_ids(&[]), (None, None), "no bytes");
    }

    #[test]
    fn serials_as_blkid_shows_them() {
        let mut img = fat16(32768, 0x000a_00b1, "", &[]);
        let src = MemSource(img.clone());
        let v = Volume::open(&src).unwrap();
        assert_eq!(v.serial_text().as_deref(), Some("000A-00B1"));
        img[38] = 0;
        let src = MemSource(img);
        let v = Volume::open(&src).unwrap();
        assert_eq!((v.serial, v.serial_text()), (None, None), "no signature");
    }

    // Clusters.

    #[test]
    fn adjacent_clusters_make_runs() {
        assert_eq!(runs(&[5, 6, 7, 9, 10, 3], 8), [(5, 3), (9, 2), (3, 1)]);
        assert_eq!(runs(&[2, 3, 4, 5, 6], 2), [(2, 2), (4, 2), (6, 1)]);
        assert_eq!(runs(&[7], 1), [(7, 1)]);
        assert_eq!(runs(&[], 4), []);
    }

    #[test]
    fn adjacent_clusters_are_read_at_once() {
        // autorewritten
        // The longest read is 1 MiB.
        let long = vec![7; (5 << 19) - 1];
        for (what, data, want) in [
            ("5 clusters", big(), vec![5 * 2048]),
            ("2.5 MiB", long, vec![1 << 20, 1 << 20, 1 << 19]),
        ] {
            let disk = Disk::new(fat16(32768, 1, "", &[file("data", &data)]));
            let v = Volume::open(&disk).unwrap();
            assert_eq!(v.cluster_bytes, 2048);
            let entry = find(&v, "data");
            // The FAT is read once, with the first chain.
            assert_eq!(v.read_file(&entry, 1 << 30).unwrap().len(), data.len());
            disk.reads.borrow_mut().clear();
            let bytes = v.read_file(&entry, 1 << 30).unwrap();
            assert!(bytes == data, "{what}: the bytes differ");
            let mut offset = v.cluster_offset(entry.cluster);
            let mut reads = Vec::new();
            for len in want {
                reads.push((offset, len));
                offset += len as u64;
            }
            assert_eq!(*disk.reads.borrow(), reads, "{what}");
        }
    }

    #[test]
    fn chains_that_loop_or_leave_the_volume_are_errors() {
        // autorewritten
        let good = img();
        let src = MemSource(good.clone());
        let v = Volume::open(&src).unwrap();
        // Each has one cluster.  README.txt is made to say it's bigger: more
        // clusters than one, and more than the volume has.
        let machines = find(&v, "backotter/machines");
        let readme = |size| Entry {
            size,
            ..find(&v, "README.txt")
        };
        for entry in [machines, readme(100_000), readme(u32::MAX)] {
            // What the cluster's FAT entry is made.
            for (what, link, words) in [
                ("itself", entry.cluster, "loops"),
                ("free", 0, "is free"),
                ("cluster 1", 1, "is free"),
                ("just past the end", v.clusters + 2, "past the volume's end"),
                ("reserved", 0xfff0, "past the volume's end"),
                ("bad", 0xfff7, "bad or past"),
            ] {
                let mut img = good.clone();
                for fat in FATS {
                    let at = fat + 2 * entry.cluster as usize;
                    put(&mut img, at, &link.to_le_bytes()[..2]);
                }
                let src = MemSource(img);
                let v = Volume::open(&src).unwrap();
                let result = if entry.dir {
                    v.read_dir(Some(&entry)).map(drop)
                } else {
                    v.read_file(&entry, u64::MAX).map(drop)
                };
                let what = format!("{}, {} bytes: {what}", entry.name, entry.size);
                assert_fails(&what, result, words);
            }
        }
    }

    #[test]
    fn entries_that_do_not_fit_their_chain_are_errors() {
        // autorewritten
        let src = MemSource(img());
        let v = Volume::open(&src).unwrap();
        let readme = find(&v, "README.txt");
        let bigger = Entry {
            size: 5000,
            ..readme.clone()
        };
        assert_fails(
            "bigger",
            v.read_file(&bigger, 1 << 20),
            "clusters hold 2048",
        );
        let smaller = Entry {
            size: 4 * 2048,
            ..find(&v, SYSTEM_JSON)
        };
        let words = "longer than its file";
        assert_fails("smaller", v.read_file(&smaller, 1 << 20), words);

        for cluster in [0, 1, v.clusters + 2, 60_000, u32::MAX] {
            let what = format!("cluster {cluster}");
            let entry = Entry {
                cluster,
                ..readme.clone()
            };
            let words = format!("starts at cluster {cluster}, which the volume hasn't");
            assert_fails(&what, v.read_file(&entry, 1 << 20), &words);
            // Nothing is read for an empty file.
            let empty = Entry { size: 0, ..entry };
            assert_eq!(v.read_file(&empty, 0), Ok(vec![]), "{what}");
        }

        // The volume's last cluster: it has it, but it's free.
        let last = Entry {
            cluster: v.clusters + 1,
            ..readme.clone()
        };
        assert_fails("the last cluster", v.read_file(&last, 100), "is free");

        // The least value that ends a chain.
        let mut img = img();
        for fat in FATS {
            let at = fat + 2 * readme.cluster as usize;
            put(&mut img, at, &0xfff8u16.to_le_bytes());
        }
        let src = MemSource(img);
        let v = Volume::open(&src).unwrap();
        let bytes = v.read_file(&readme, 100);
        assert_eq!(bytes.as_deref(), Ok(&b"hello"[..]), "0xfff8");
    }

    #[test]
    fn a_disk_that_cannot_be_read_is_an_error() {
        // autorewritten
        let mut disk = Disk::new(img());
        let v = Volume::open(&disk).unwrap();
        let readme = find(&v, "README.txt");
        let at = v.cluster_offset(readme.cluster);
        let words = format!("cluster {} can't be read", readme.cluster);
        drop(v);

        disk.bad = Some(ROOT as u64);
        let v = Volume::open(&disk).unwrap();
        assert_fails("root", v.read_dir(None), "root directory can't be read");
        assert_fails("root", v.find("README.txt"), "root directory can't be read");
        assert_eq!(v.dir_label(), None);
        drop(v);

        disk.bad = Some(at);
        let v = Volume::open(&disk).unwrap();
        assert_fails("README.txt", v.read_file(&readme, 100), &words);
        drop(v);

        // The FAT isn't tried again.
        disk.bad = Some(FATS[0] as u64);
        let v = Volume::open(&disk).unwrap();
        disk.reads.borrow_mut().clear();
        for time in ["first", "second"] {
            assert_fails(time, v.read_file(&readme, 100), "its FAT can't be read");
        }
        assert_eq!(disk.reads.borrow().len(), 1, "reads of the FAT");
    }

    #[test]
    fn a_fat_over_16_mib_is_not_read() {
        // autorewritten
        // A FAT32 boot sector alone, on a disk as big as it says: the most
        // clusters whose entries fit in 16 MiB, and one more.
        let fatsz = 32 * 1024 + 1;
        let fits = (16 << 20) / 4 - 2;
        for (clusters, words) in [
            (fits, "cluster 2's FAT entry (0x0)"),
            (fits + 1, "FAT is 16777220 bytes, more than"),
        ] {
            let total: u32 = 32 + 2 * fatsz + clusters;
            let mut boot = vec![0; 512];
            put(&mut boot, 0, &[0xeb]);
            put(&mut boot, 11, &[0, 2, 1, 32, 0, 2]);
            put(&mut boot, 32, &total.to_le_bytes());
            put(&mut boot, 36, &fatsz.to_le_bytes());
            put(&mut boot, 44, &[2]);
            put(&mut boot, 510, &[0x55, 0xaa]);
            let disk = Disk {
                size: u64::from(total) * 512,
                ..Disk::new(boot)
            };
            let v = Volume::open(&disk).unwrap();
            assert_eq!((v.kind, v.clusters), (Kind::Fat32, clusters));
            assert_fails(&format!("{clusters} clusters"), v.read_dir(None), words);
        }
    }

    // Directories and names.

    /// A directory record with the short name SHORT and attributes ATTR.
    fn record(short: &[u8; 11], attr: u8) -> [u8; 32] {
        let mut record = [0; 32];
        put(&mut record, 0, short);
        record[11] = attr;
        record
    }

    /// The checksum a long name's pieces have of SHORT.
    fn checksum(short: &[u8]) -> u8 {
        short
            .iter()
            .fold(0u8, |sum, &c| sum.rotate_right(1).wrapping_add(c))
    }

    #[test]
    fn which_records_are_entries_and_which_the_label() {
        // autorewritten
        let short = record(b"README  TXT", 0x20);
        let mut long = record(b"\x41a\0\0\0\0\0\0\0\0\0", 0x0f);
        long[13] = checksum(b"README  TXT");
        let label = record(b"STICK      ", 0x08);
        let deleted = |mut record: [u8; 32]| {
            record[0] = 0xe5;
            record
        };
        let dot = record(b".          ", 0x10);
        let dots = record(b"..         ", 0x10);
        let odd = record(b"LABEL DIR  ", 0x18);
        let end = [0; 32];

        type Case<'a> = (&'a str, &'a [[u8; 32]], &'a [&'a str], Option<&'a str>);
        let cases: [Case<'_>; 10] = [
            ("none", &[], &[], None),
            ("a short name", &[short], &["README.TXT"], None),
            ("a long name", &[long, short], &["a"], None),
            ("a label", &[label, short], &["README.TXT"], Some("STICK")),
            (
                "a label after a long name's piece",
                &[long, label, short],
                &["README.TXT"],
                Some("STICK"),
            ),
            (
                "deleted ones",
                &[deleted(label), long, deleted(short), short],
                &["README.TXT"],
                None,
            ),
            (
                "a deleted piece",
                &[deleted(long), long, short],
                &["a"],
                None,
            ),
            ("dots", &[dot, dots, short], &["README.TXT"], None),
            (
                "a label that is a directory",
                &[odd, label],
                &[],
                Some("STICK"),
            ),
            (
                "after the end",
                &[short, end, short, label],
                &["README.TXT"],
                None,
            ),
        ];
        for (what, records, want, want_label) in cases {
            let mut img = fat16(32768, 1, "", &[]);
            put(&mut img, ROOT, &records.concat());
            let src = MemSource(img);
            let v = Volume::open(&src).unwrap();
            assert_eq!(names(&v, None), want, "{what}");
            assert_eq!(v.dir_label().as_deref(), want_label, "{what}");
        }
    }

    #[test]
    fn a_directory_has_at_most_16384_entries() {
        // autorewritten
        let g = Geometry {
            kind: Kind::Fat16,
            total: 32768,
            spc: 4,
            reserved: 4,
            fatsz: 64,
            root_entries: 16400,
            first: 2,
        };
        let mut img = testimg::fat(g, 1, "", &[]);
        put(&mut img, ROOT, &record(b"A          ", 0x20).repeat(16384));
        let src = MemSource(img.clone());
        let v = Volume::open(&src).unwrap();
        assert_eq!(names(&v, None).len(), 16384);

        put(&mut img, ROOT + 16384 * 32, &record(b"A          ", 0x20));
        let src = MemSource(img);
        let v = Volume::open(&src).unwrap();
        assert_fails("16385", v.read_dir(None), "more than 16384 entries");
    }

    #[test]
    fn files_are_not_directories() {
        let src = MemSource(img());
        let v = Volume::open(&src).unwrap();
        let readme = find(&v, "README.txt");
        let words = "README.txt isn't a directory";
        assert_fails("a file", v.read_dir(Some(&readme)), words);
        let backotter = find(&v, "backotter");
        let words = "backotter is a directory";
        assert_fails("a directory", v.read_file(&backotter, 100), words);
    }

    /// ext-audit 012: a directory entry damaged to say cluster 0 (or 1)
    /// is an error, not the root's entries again; its siblings still list
    /// and read.
    #[test]
    fn a_directory_at_cluster_0_is_damaged() {
        // autorewritten
        let machines = vec![
            dir("bad machine", vec![file("system.json", b"bad")]),
            dir("good machine", vec![file("system.json", b"good")]),
        ];
        let good = fat16(32768, 1, "BACKOTTER", &[dir("machines", machines)]);
        let src = MemSource(good.clone());
        let v = Volume::open(&src).unwrap();
        let bad = find(&v, "machines/bad machine").cluster;
        // The short entry of "bad machine" in machines' cluster.
        let start = v.cluster_offset(find(&v, "machines").cluster);
        let start = usize::try_from(start).unwrap();
        let at = (start..start + 512)
            .step_by(32)
            .find(|&at| good[at + 11] == 0x10 && u32::from(le16(&good, at + 26)) == bad)
            .expect("the entry of \"bad machine\"");

        for cluster in [0u16, 1] {
            let mut img = good.clone();
            put(&mut img, at + 26, &cluster.to_le_bytes());
            let src = MemSource(img);
            let v = Volume::open(&src).unwrap();
            let what = format!("cluster {cluster}");
            let listed = names(&v, Some(&find(&v, "machines")));
            assert_eq!(listed, ["bad machine", "good machine"], "{what}");

            let entry = find(&v, "machines/bad machine");
            assert_eq!((entry.dir, entry.cluster), (true, cluster.into()));
            let words = "which no directory has";
            assert_fails(&what, v.read_dir(Some(&entry)), words);
            assert_fails(&what, v.find("machines/bad machine/system.json"), words);

            let system = find(&v, "machines/good machine/system.json");
            let bytes = v.read_file(&system, 100);
            assert_eq!(bytes.as_deref(), Ok(&b"good"[..]), "{what}");
        }
    }

    #[test]
    fn short_names_and_their_case_flags() {
        // autorewritten
        for (short, flags, want) in [
            (b"README  TXT", 0, "README.TXT"),
            (b"README  TXT", 0x08, "readme.TXT"),
            (b"README  TXT", 0x10, "README.txt"),
            (b"README  TXT", 0x18, "readme.txt"),
            (b"BIN        ", 0x08, "bin"),
            (b"A B     C  ", 0, "A B.C"),
            // 0x05 stands for 0xe5; a byte is the character of its number.
            (b"\x05T\xc9     TXT", 0x08, "\u{e5}t\u{c9}.TXT"),
        ] {
            assert_eq!(short_name(short, flags), want, "{want}, flags {flags:#x}");
        }
    }

    #[test]
    fn long_names_only_when_whole() {
        // autorewritten
        let short = b"BKO00001   ";
        let sum = checksum(short);
        let units = |text: &str| {
            let mut units = [0xffff; 13];
            let text = text.encode_utf16().chain([0]);
            units.iter_mut().zip(text).for_each(|(unit, c)| *unit = c);
            units
        };
        let a = units("a");
        let full = units("thirteen unit");
        let half_pair = [0xd83d, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];

        type Case<'a> = (&'a str, &'a [(u8, [u16; 13], u8)], Option<&'a str>);
        let cases: [Case<'_>; 13] = [
            ("one piece", &[(0x41, a, sum)], Some("a")),
            ("a full piece", &[(0x41, full, sum)], Some("thirteen unit")),
            (
                "two pieces",
                &[(0x42, a, sum), (0x01, full, sum)],
                Some("thirteen unita"),
            ),
            ("no pieces", &[], None),
            ("another short name's", &[(0x41, a, 0)], None),
            (
                "one of them another's",
                &[(0x42, a, sum), (0x01, full, 0)],
                None,
            ),
            ("the last one's flag missing", &[(0x01, a, sum)], None),
            ("a number twice", &[(0x42, a, sum), (0x02, a, sum)], None),
            ("out of order", &[(0x41, a, sum), (0x02, a, sum)], None),
            ("the first missing", &[(0x42, a, sum)], None),
            ("number 0", &[(0x40, a, sum)], None),
            ("empty", &[(0x41, units(""), sum)], None),
            ("not UTF-16", &[(0x41, half_pair, sum)], None),
        ];
        assert_ne!(sum, 0);
        for (what, pieces, want) in cases {
            assert_eq!(long_name(pieces, short).as_deref(), want, "{what}");
        }
    }
}
