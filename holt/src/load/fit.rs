//! `--fit-largest PCT` and `--fit SRC=PCT|fill`: the dump rewritten for a
//! target disk smaller or bigger than the source's (layload.md, "Fitting a
//! disk of another size").  Per disk, one partition, the largest, loses or
//! gains the difference; every other partition keeps its size, and every
//! identifier stays the source's.  `--fit-largest` takes one PCT for every
//! mapped disk, 1 to 50; `--fit` one disk's own, 1 to 99, or `fill`, which
//! has no percentage at all: the data decides how far a shrink goes (J16).
//!
//! Nothing here shrinks a live filesystem: `load` remakes every filesystem
//! with mkfs and the archiver refills it, so the fit only chooses other
//! numbers before anything is erased.  It's one pure function of the dump,
//! the targets' sizes and PCT, applied once in `target::prepare`, so
//! partition, assemble, format, mount, boot, close and status all work from
//! the same table.

use super::codes::{Note, NoteCode, Notes, Problem, ProblemCode, Problems};
use super::commands::{F2FS_MOST, ext_cluster_ratio, resize_for};
use crate::json::Value;
use crate::report::human;

/// Why the fit refused a disk: `fit_refused` with one of `codes::FIT_REASONS`,
/// or another code (`fit_over_pct`, `data_wont_fit`, `data_unknown`) with the
/// figures it knows (holt-json.md, "Codes").  Its text is the message the
/// plan prints, as before.
#[derive(Debug, Clone, PartialEq)]
pub struct Why {
    pub code: ProblemCode,
    pub reason: &'static str,
    pub text: String,
    pub fields: Vec<(String, Value)>,
}

/// A `fit_refused` for REASON.
fn why(reason: &'static str, text: String) -> Why {
    Why {
        code: ProblemCode::FitRefused,
        reason,
        text,
        fields: vec![],
    }
}

impl Why {
    fn coded(code: ProblemCode, text: String) -> Self {
        Self {
            code,
            reason: "",
            text,
            fields: vec![],
        }
    }

    fn with(mut self, k: &str, v: impl Into<Value>) -> Self {
        self.fields.push((k.to_string(), v.into()));
        self
    }

    /// The problem it makes for the pair T: WHO's prefix on its text, the
    /// source disk and the target, and its reason or figures.
    fn problem(self, who: &str, t: &Target) -> Problem {
        let mut p = Problem::new(self.code, format!("{who}: {}", self.text))
            .with("disk", &t.disk)
            .with("target", t.path.trim_start_matches("/dev/"));
        if self.code == ProblemCode::FitRefused {
            p = p.with("reason", self.reason);
        }
        if self.fields.iter().any(|(k, _)| k == "fstype") {
            // Load's own words for it, which name the disk themselves.
            p.text = self.text;
        }
        for (k, v) in self.fields {
            p = p.with(&k, v);
        }
        p
    }
}

/// A message with no reason of its own: `fit_refused`'s `other`.
impl From<String> for Why {
    fn from(text: String) -> Self {
        why("other", text)
    }
}

/// An ext filesystem as resize2fs leaves it on a new number of blocks.
#[derive(Debug, Clone, PartialEq)]
struct ExtResized {
    blocks: u64,
    groups: u64,
    ipg: u64,
    inodes: u64,
    reserved_gdt_blocks: Option<u64>,
    reserved_blocks: Option<u64>,
    /// The feature that stops it short of the size asked for (`ext_most`).
    stopped: Option<&'static str>,
}

/// Whether ext block group G holds a superblock backup (`ext2fs_bg_has_super)`:
/// every group without `sparse_super`, else 0, 1 and the powers of 3, 5 and 7.
/// With `sparse_super2`, mke2fs's two backups go in group 1 and the last.
fn ext_has_super(g: u64, feats: &[&str]) -> bool {
    if feats.contains(&"sparse_super2") {
        return true;
    }
    if g <= 1 || !feats.contains(&"sparse_super") {
        return true;
    }
    [3u64, 5, 7].iter().any(|&b| {
        let mut x = b;
        while x < g {
            x *= b;
        }
        x == g
    })
}

/// The inode table blocks a group of the ext filesystem C has in GROUPS
/// groups, its inodes kept: as many inodes a group as mke2fs -N gives it
/// (enough for them all, whole blocks of them, a multiple of 8, and 2^32 - 1
/// in all at most).  0 where the dump doesn't give what it takes.
fn ext_inode_blocks(c: &Value, groups: u64) -> u64 {
    let n = |k: &str| u(c, k).filter(|&x| x > 0);
    let (Some(bs), Some(isz), Some(inodes)) = (n("block_size"), n("inode_size"), n("inodes"))
    else {
        return 0;
    };
    let groups = groups.max(1);
    let per = (bs / isz).max(1);
    let ipg = inodes.div_ceil(groups).div_ceil(per).saturating_mul(per);
    let ipg = ipg.max(8).min(u64::from(u32::MAX) / groups);
    (ipg / per.max(8) * per.max(8)).div_ceil(per)
}

/// Whether the ext filesystem C has the feature F.
fn ext_has(c: &Value, f: &str) -> bool {
    c.get("features")
        .and_then(Value::as_array)
        .is_some_and(|a| a.iter().any(|x| x.as_str() == Some(f)))
}

/// How many of TO blocks mke2fs makes of the ext filesystem C with the
/// features it has, and the feature that stops it there, "" where it makes
/// them all (e2fsprogs misc/mke2fs.c and lib/ext2fs/initialize.c); RSV, the
/// reserved GDT blocks load asks for, and ITB, the inode table's blocks a
/// group, by the number of groups.
/// Past 2^32 - 1 blocks it refuses one without `64bit`, and leaves
/// `resize_inode` out where none are asked for.  Without `meta_bg` a group
/// holds all the group descriptors and the reserved GDT blocks (mke2fs's own
/// number of them, where none are asked for): past 3/4 of it mke2fs turns
/// `meta_bg` on, and past what the inode table and 3 blocks leave it refuses.
fn ext_most(c: &Value, to: u64, rsv: u64, itb: impl Fn(u64) -> u64) -> (u64, &'static str) {
    let has = |f: &str| ext_has(c, f);
    let max = u64::from(u32::MAX);
    let mut most = if to > max && !has("64bit") {
        (max, "no 64bit")
    } else if to > max && has("resize_inode") && rsv == 0 {
        (max, "resize_inode")
    } else {
        (to, "")
    };
    // bigalloc: whole clusters.
    let ratio = ext_cluster_ratio(c);
    most.0 = most.0 / ratio * ratio;
    let bs = u(c, "block_size").unwrap_or(0);
    let bpg = u(c, "blocks_per_group").unwrap_or(0);
    if bs == 0 || bpg == 0 || has("meta_bg") {
        return most;
    }
    let first = u(c, "first_data_block").unwrap_or(u64::from(bs == 1024));
    let desc = u(c, "descriptor_size").filter(|&d| d >= 32).unwrap_or(64);
    let gdpb = (bs / if has("64bit") { desc } else { 32 }).max(1);
    let groups = |n: u64| n.saturating_sub(first).div_ceil(bpg);
    // More groups have more descriptors, but smaller inode tables where the
    // inodes stay: from the size asked for down, the first that fits.
    loop {
        let n = groups(most.0);
        let db = n.div_ceil(gdpb);
        // Its own number is what 1024 times the size would need, 2^32 - 1
        // blocks at most, and a block's worth of pointers at most.
        let own = groups(most.0.saturating_mul(1024).min(max)).div_ceil(gdpb);
        let rsv = if has("resize_inode") && rsv == 0 {
            own.saturating_sub(db).min(bs / 4)
        } else {
            rsv
        };
        let room = (bpg - bpg.div_ceil(4)).min(bpg.saturating_sub(itb(n).saturating_add(3)));
        if n == 0 || db.saturating_add(rsv) <= room {
            return most;
        }
        let blocks = room.saturating_sub(rsv) * gdpb * bpg;
        most = (blocks + first, "no meta_bg");
    }
}

/// `ext_most` of the ext filesystem C as load makes it, its inodes and its
/// reserved GDT blocks as they are.
pub(super) fn ext_made(c: &Value, to: u64) -> (u64, &'static str) {
    let rsv = resize_for(c).and_then(|_| u(c, "reserved_gdt_blocks"));
    ext_most(c, to, rsv.unwrap_or(0), |groups| {
        ext_inode_blocks(c, groups)
    })
}

/// The most of BLOCKS blocks that mke2fs makes of the ext filesystem C once
/// resize2fs has made it that small: its inodes a group stay, and it has
/// reserved GDT blocks again, at most as many as a block has pointers.
pub(super) fn ext_shrunk(c: &Value, blocks: u64) -> u64 {
    let n = |k: &str| u(c, k).unwrap_or(0);
    let bs = n("block_size").max(1);
    let itb = n("inodes_per_group").saturating_mul(n("inode_size"));
    let rsv = if ext_has(c, "resize_inode") {
        bs / 4
    } else {
        0
    };
    ext_most(c, blocks, rsv, |_| itb.div_ceil(bs)).0
}

/// The fewest blocks on which mke2fs makes the bigalloc ext filesystem C with
/// the inodes it has; 0 for any other, whose inodes go with its groups
/// (`ext_resized`).  A group holds as many as a bitmap block has bits, at
/// most, and their table beside its own blocks (`ext_most`); a last group is
/// dropped unless it has 50 blocks more than its own.
pub(super) fn ext_least(c: &Value) -> u64 {
    let feats: Vec<&str> = c
        .get("features")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let n = |k: &str| u(c, k).unwrap_or(0);
    let (bs, bpg, inodes) = (n("block_size"), n("blocks_per_group"), n("inodes"));
    let fits = |groups: u64| {
        inodes.div_ceil(groups) <= bs.saturating_mul(8)
            // With meta_bg, a group's own blocks are 4 at most.
            && ext_inode_blocks(c, groups).saturating_add(4) <= bpg
            && ext_made(c, groups.saturating_mul(bpg)).1 != "no meta_bg"
    };
    // They fit the groups the source has: from there down to the fewest.
    let mut groups = inodes.checked_div(n("inodes_per_group")).unwrap_or(0);
    if !feats.contains(&"bigalloc") || groups == 0 || !fits(groups) {
        return 0;
    }
    let mut few = 0;
    while groups - few > 1 {
        let half = few + (groups - few) / 2;
        if fits(half) {
            groups = half;
        } else {
            few = half;
        }
    }
    let mut own = 2 + ext_inode_blocks(c, groups);
    if ext_has_super(groups - 1, &feats) {
        let desc = u(c, "descriptor_size").filter(|&d| d >= 32).unwrap_or(64);
        let gdpb = bs / if feats.contains(&"64bit") { desc } else { 32 };
        own += 1 + groups.div_ceil(gdpb.max(1));
        if feats.contains(&"resize_inode") {
            own = own.saturating_add(n("reserved_gdt_blocks"));
        }
    }
    let ratio = ext_cluster_ratio(c);
    let last = own.saturating_add(50).div_ceil(ratio).saturating_mul(ratio);
    (groups - 1)
        .saturating_mul(bpg)
        .saturating_add(last.min(bpg))
}

/// `ext_most`'s feature as the note says it.
fn ext_stop(feature: &str) -> String {
    format!("mke2fs makes with the source's features ({feature})")
}

/// The ext filesystem C on BLOCKS blocks, as resize2fs leaves it
/// (e2fsprogs resize/resize2fs.c `adjust_fs_info)`: the same blocks and inodes
/// a group, as many groups as the blocks need, a last group too small for
/// its own overhead and 50 blocks dropped (mke2fs drops it too), the inodes
/// those groups have, the reserved GDT blocks taking up or giving back what
/// the descriptors do, the reserved blocks keeping their share.  mke2fs -N
/// (groups x inodes a group) -g makes exactly that.  Growing, it stops at
/// what mke2fs makes with the features C has (`ext_most`).  None where the dump
/// doesn't give what it takes (or for bigalloc, whose groups count
/// clusters); Err where no group would be left.
fn ext_resized(c: &Value, blocks: u64) -> Result<Option<ExtResized>, String> {
    let feats: Vec<&str> = c
        .get("features")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let (Some(bs), Some(bpg), Some(ipg), Some(isz), Some(old)) = (
        u(c, "block_size"),
        u(c, "blocks_per_group"),
        u(c, "inodes_per_group"),
        u(c, "inode_size"),
        u(c, "blocks"),
    ) else {
        return Ok(None);
    };
    if bs == 0 || bpg == 0 || ipg == 0 || feats.contains(&"bigalloc") {
        return Ok(None);
    }
    let first = u(c, "first_data_block").unwrap_or(u64::from(bs == 1024));
    let desc = if feats.contains(&"64bit") {
        u(c, "descriptor_size").filter(|&d| d >= 32).unwrap_or(64)
    } else {
        32
    };
    let gdpb = (bs / desc).max(1);
    let rsv = if feats.contains(&"resize_inode") {
        u(c, "reserved_gdt_blocks").unwrap_or(0)
    } else {
        0
    };
    let old_db = old.saturating_sub(first).div_ceil(bpg).div_ceil(gdpb);
    let itb = (ipg * isz).div_ceil(bs);
    let reserved = |db: u64| (rsv + old_db).saturating_sub(db).min(bs / 4);
    // One mke2fs doesn't make as it is has no most to stop at: the plan
    // refuses it (`ext_size_problem`).
    let made = ext_made(c, old).1.is_empty();
    let mut stopped = None;
    let mut n = blocks;
    let (groups, db) = loop {
        if n <= first {
            return Err("would have no block group left".into());
        }
        let groups = (n - first).div_ceil(bpg);
        let db = groups.div_ceil(gdpb);
        let mut over = 2 + itb;
        if ext_has_super(groups - 1, &feats) {
            over += 1 + db + rsv;
        }
        let rem = (n - first) % bpg;
        if groups == 1 && rem != 0 && rem < over {
            return Err(format!(
                "would be one block group of {rem} blocks, too few for its own {over}"
            ));
        }
        if groups > 1 && rem != 0 && rem < over + 50 {
            n -= rem;
            continue;
        }
        // At most 2^32 - 1 inodes: resize2fs leaves the last group out.
        if groups * ipg > u64::from(u32::MAX) {
            if groups == 1 {
                return Err("would have more inodes than ext's 2^32 - 1".into());
            }
            n = first + (groups - 1) * bpg;
            continue;
        }
        if made && n > old {
            let (mut most, why) = ext_most(c, n, reserved(db), |_| itb);
            if reserved(db) == 0 && why != "no 64bit" {
                // At least as far as one reserved block of the source's is
                // left to ask for.
                most = most.max(first + (rsv + old_db).saturating_sub(1) * gdpb * bpg);
            }
            if n > most {
                n = most.max(old);
                stopped = Some(why);
                continue;
            }
        }
        break (groups, db);
    };
    let reserved_gdt_blocks = feats.contains(&"resize_inode").then(|| reserved(db));
    // resize2fs's own arithmetic, in doubles (which can lose one: not from a
    // filesystem that keeps its size).
    let reserved_blocks = u(c, "reserved_blocks").filter(|_| old > 0).map(|r| {
        if stopped.is_some() && n == old {
            return r;
        }
        ((r as f64 * 100.0) / old as f64 * n as f64 / 100.0) as u64
    });
    Ok(Some(ExtResized {
        blocks: n,
        groups,
        ipg,
        inodes: groups * ipg,
        reserved_gdt_blocks,
        reserved_blocks,
        stopped,
    }))
}

/// Every start and size the fit chooses is a whole one of these.
const MIB: u64 = 1 << 20;
/// What a shrinking filesystem must have free beyond the shrink itself.
const SPARE_BYTES: u64 = 1 << 30;
const SPARE_PCT: u64 = 5;
/// xfsprogs' `XFS_AG_MIN_BYTES`: mkfs.xfs leaves out a last allocation group
/// smaller than this, with its blocks (commands.rs `xfs_made`), so the fit
/// leaves that stub out itself.
pub(crate) const XFS_AG_MIN_BYTES: u64 = 16 << 20;
/// The last sector an MBR partition entry can reach: both its start and its
/// sector count are 32-bit.
const MBR_LAST: u64 = (1 << 32) - 1;

/// Filesystems whose mkfs is given the size the dump records.
const FS_SIZED: [&str; 4] = ["ext2", "ext3", "ext4", "xfs"];
/// Filesystems whose mkfs fills whatever device it's given.
const FS_FILLS: [&str; 4] = ["btrfs", "f2fs", "jfs", "nilfs2"];

/// A mapped target disk: the source disk's name in the dump, the target's
/// path (for the messages) and the target's size.
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    pub disk: String,
    pub path: String,
    pub size_bytes: u64,
}

/// How a disk is fitted: the flag that asked for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum By {
    /// `--fit-largest PCT`: every mapped disk, by at most PCT percent.
    Largest(u64),
    /// `--fit SRC=PCT`: this disk alone, by at most PCT percent.
    Pct(u64),
    /// `--fit SRC=fill`: this disk alone, its largest partition taking the
    /// whole target, a shrink as far as the data lets it.
    Fill,
    /// `--fit SRC=fill-lv`: fill's partition geometry on a bigger disk, the
    /// physical volume's new extents all going to one logical volume (the
    /// root's, else the largest), whose filesystem grows with it
    /// (holt-json.md, "Fill that grows one LV too").  It only grows.
    FillLv,
}

impl By {
    /// The percentage that caps the change; none for fill.
    pub fn pct(self) -> Option<u64> {
        match self {
            By::Largest(p) | By::Pct(p) => Some(p),
            By::Fill | By::FillLv => None,
        }
    }

    /// Whether it grows a logical volume too (`fill-lv`).
    pub fn grows_lv(self) -> bool {
        self == By::FillLv
    }

    /// The flag as given for source disk DISK: `--fit-largest 10`,
    /// `--fit vda=60`, `--fit vda=fill`.
    pub fn flag(self, disk: &str) -> String {
        match self {
            By::Largest(p) => format!("--fit-largest {p}"),
            By::Pct(p) => format!("--fit {disk}={p}"),
            By::Fill => format!("--fit {disk}=fill"),
            By::FillLv => format!("--fit {disk}=fill-lv"),
        }
    }

    /// The flag as the plan's report and fit's messages name it: as
    /// `flag`, but `--fit-largest 10%`, as they always have.
    fn shown(self, disk: &str) -> String {
        match self {
            By::Largest(p) => format!("--fit-largest {p}%"),
            b => b.flag(disk),
        }
    }

    /// `pct` in the plan document's `fit[]`: a number, "fill" or
    /// "fill-lv".
    pub fn to_json(self) -> Value {
        match (self, self.pct()) {
            (By::FillLv, _) => Value::from("fill-lv"),
            (_, Some(p)) => Value::from(p),
            (_, None) => Value::from("fill"),
        }
    }

    /// A text of fit's, written for `--fit-largest PCT`, as it reads for this
    /// flag on DISK: its "--fit-largest PCT%" and bare "--fit-largest"
    /// become `--fit DISK=PCT` (or `=fill`) and `--fit`.
    fn relabel(self, text: &str, disk: &str) -> String {
        match self {
            By::Largest(_) => text.to_string(),
            b => {
                let pct = b.pct().map(|p| format!("--fit-largest {p}%"));
                let t = pct.map_or_else(|| text.to_string(), |p| text.replace(&p, &b.flag(disk)));
                t.replace("--fit-largest", "--fit")
            }
        }
    }
}

/// What `--fit-largest` or `--fit` makes of a dump and its targets.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Fit {
    /// The dump the stages work from, where the fit changed anything.
    pub v: Option<Value>,
    pub problems: Problems,
    pub notes: Notes,
    /// Source disks whose table now ends where the target does, so the GPT
    /// backup header and last usable LBA go there (commands' `same_size`).
    /// One whose fit is refused on a bigger target too: nothing is written
    /// there, but what else the plan says of its table is of one that ends
    /// where that target does.
    pub new_end: Vec<String>,
    pub disks: Vec<DiskFit>,
}

/// One disk's fit.
#[derive(Debug, Clone, PartialEq)]
pub struct DiskFit {
    pub disk: String,
    pub target: String,
    /// The flag it was fitted by.
    pub by: By,
    pub sector: u64,
    pub old_size: u64,
    pub new_size: u64,
    /// The last sector a partition may end on, there and here.
    pub old_last: u64,
    pub new_last: u64,
    /// The partition that changes size, where one does.
    pub part: Option<PartFit>,
    /// The partitions that move, with the sectors each moves (down: below 0).
    pub moved: Vec<(u32, i64)>,
    /// Every filesystem that shrinks, with the figures the fit checked.
    pub fits: Vec<DataFit>,
    pub notes: Vec<String>,
    /// What the fit changes in the dump: a path and its new value.
    pub edits: Vec<(Vec<String>, Value)>,
    /// On a bigger target, the room past the last partition (whole MiB)
    /// the fit leaves unused: 0 when the largest takes it all.
    pub unused_bytes: u64,
    /// On a bigger target, fit's words where what sits on the largest
    /// partition keeps its size and the room goes elsewhere: free extents
    /// in the volume group, a thin pool, or the partition past a
    /// filesystem that didn't fill it, or is as big as its mkfs makes it.
    /// None where the filesystem grows.
    pub stays: Option<String>,
    /// `--fit SRC=fill-lv`: the logical volume that took the physical
    /// volume's new extents, and its filesystem with it.  None for any
    /// other flag.
    pub lv: Option<LvFit>,
}

/// The logical volume `--fit SRC=fill-lv` grew (the plan's `fit[].lv`).
#[derive(Debug, Clone, PartialEq)]
pub struct LvFit {
    /// `vg/root`.
    pub name: String,
    /// Where its filesystem was mounted (`/`, or `/home` for the largest).
    pub mount: Option<String>,
    /// What it holds, as the report names it ("ext4", "xfs on LUKS").
    pub what: String,
    pub old_bytes: u64,
    pub new_bytes: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PartFit {
    pub number: u32,
    pub name: String,
    /// What it holds, as the report names it ("ext4", "LVM on LUKS").
    pub what: String,
    pub old_sectors: u64,
    pub new_sectors: u64,
}

/// A shrinking filesystem's room: what the dump says it holds, and what the
/// shrink needs.
#[derive(Debug, Clone, PartialEq)]
pub struct DataFit {
    /// The device as the source named it (vda3, dm-1).
    pub dev: String,
    pub kind: String,
    /// The filesystem's size, before the shrink.
    pub size: u64,
    pub shrink: u64,
    pub used: u64,
    pub free: u64,
    pub need: u64,
}

impl Fit {
    pub fn changed(&self) -> bool {
        self.v.is_some()
    }

    /// plan's report: what each disk's geometry was and is, what shrank or
    /// grew, what moved, and the data-fit figures.
    pub fn report(&self) -> Vec<String> {
        let mut out = Vec::new();
        for d in &self.disks {
            out.push(format!(
                "{} -> {}: fitted with {}: {} -> {}, last usable sector {} -> {}",
                d.disk,
                d.target,
                d.by.shown(&d.disk),
                human(d.old_size),
                human(d.new_size),
                d.old_last,
                d.new_last
            ));
            if let Some(p) = &d.part {
                let (word, by) = if p.new_sectors < p.old_sectors {
                    ("shrinks", (p.old_sectors - p.new_sectors) * d.sector)
                } else {
                    ("grows", (p.new_sectors - p.old_sectors) * d.sector)
                };
                out.push(format!(
                    "  {} ({}) {word} by {}: {} -> {} sectors",
                    p.name,
                    p.what,
                    human(by),
                    p.old_sectors,
                    p.new_sectors
                ));
            }
            if let Some(l) = &d.lv {
                out.push(format!(
                    "  {} ({}) grows by {}: {} -> {}",
                    l.name,
                    l.what,
                    human(l.new_bytes.saturating_sub(l.old_bytes)),
                    human(l.old_bytes),
                    human(l.new_bytes)
                ));
            }
            for (n, by) in &d.moved {
                out.push(format!(
                    "  partition {n} moves {} by {}",
                    if *by < 0 { "down" } else { "up" },
                    human(by.unsigned_abs() * d.sector)
                ));
            }
            for f in &d.fits {
                out.push(format!(
                    "  {} ({}): {} used, {} free; the shrink of {} needs {} free",
                    f.dev,
                    f.kind,
                    human(f.used),
                    human(f.free),
                    human(f.shrink),
                    human(f.need)
                ));
            }
            for n in &d.notes {
                out.push(format!("  {n}"));
            }
        }
        out
    }
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

/// A dump's number in any spelling dump writes (a number, decimal text,
/// 0x-hex text): `Value::get_u64_lenient`, load's one rule.
fn u(v: &Value, k: &str) -> Option<u64> {
    v.get_u64_lenient(k)
}

fn path(keys: &[&str]) -> Vec<String> {
    keys.iter().map(ToString::to_string).collect()
}

fn under(p: &[String], keys: &[&str]) -> Vec<String> {
    let mut out = p.to_vec();
    out.extend(keys.iter().map(ToString::to_string));
    out
}

/// Puts X at PATH in V (object keys and array indexes, as `Value::at` reads
/// them).  A path the dump hasn't got is an error: the fit only ever writes
/// keys it has read.
fn set_path(v: &mut Value, p: &[String], x: Value) -> Result<(), String> {
    let Some((key, rest)) = p.split_first() else {
        *v = x;
        return Ok(());
    };
    match v {
        Value::Arr(a) => {
            let i: usize = key
                .parse()
                .map_err(|_| format!("{key} isn't an array index"))?;
            let e = a.get_mut(i).ok_or_else(|| format!("no element {key}"))?;
            set_path(e, rest, x)
        }
        Value::Obj(kv) => {
            let i = kv
                .iter()
                .position(|(k, _)| k == key)
                .ok_or_else(|| format!("no key {key}"))?;
            set_path(&mut kv[i].1, rest, x)
        }
        _ => Err(format!("{key}: not an object or an array")),
    }
}

/// The dump rewritten for TARGETS, each partition's largest contracted or
/// expanded by at most PCT percent (`--fit-largest PCT`).
pub fn fit(v: &Value, targets: &[Target], pct: u64) -> Fit {
    let each: Vec<(Target, By)> = targets
        .iter()
        .map(|t| (t.clone(), By::Largest(pct)))
        .collect();
    fit_each(v, &each)
}

impl Fit {
    /// The names, in dump V, of the volume groups an edit of this fit
    /// changes: a PV's size or extent count, an LV's segments (fill-lv), a
    /// thin pool's.
    pub fn vgs(&self, v: &Value) -> Vec<String> {
        let groups = v
            .at(&["storage", "lvm", "volume_groups"])
            .and_then(Value::as_array);
        let mut out: Vec<String> = Vec::new();
        for (p, _) in self.disks.iter().flat_map(|d| d.edits.iter()) {
            let [a, b, c, i, ..] = p.as_slice() else {
                continue;
            };
            if (a.as_str(), b.as_str(), c.as_str()) != ("storage", "lvm", "volume_groups") {
                continue;
            }
            let name = i
                .parse::<usize>()
                .ok()
                .and_then(|i| groups?.get(i))
                .and_then(|g| g.get("name"))
                .and_then(Value::as_str);
            if let Some(n) = name.filter(|n| !out.iter().any(|o| o == n)) {
                out.push(n.to_string());
            }
        }
        out
    }
}

/// The dump rewritten for TARGETS, each disk's largest partition fitted as
/// its own flag asks.
pub fn fit_each(v: &Value, targets: &[(Target, By)]) -> Fit {
    let mut f = Fit::default();
    let mut out = v.clone();
    for (t, by) in targets {
        match one_with(v, t, *by, Strict::Unmeasured) {
            Err(problems) => {
                f.problems.extend(problems);
                if t.size_bytes > source_size(v, &t.disk) {
                    f.new_end.push(t.disk.clone());
                }
            }
            Ok(Outcome::Same) => {}
            Ok(Outcome::Unused(note)) => {
                f.new_end.push(t.disk.clone());
                f.notes.push(
                    Note::new(NoteCode::TargetBigger, note)
                        .with("disk", &t.disk)
                        .with("target", t.path.trim_start_matches("/dev/"))
                        .with(
                            "bytes",
                            t.size_bytes.saturating_sub(source_size(v, &t.disk)),
                        ),
                );
            }
            Ok(Outcome::Fitted(d)) => {
                for (p, x) in &d.edits {
                    if let Err(e) = set_path(&mut out, p, x.clone()) {
                        f.problems.push(
                            Problem::new(
                                ProblemCode::FitRefused,
                                format!(
                                    "{} -> {}: {} can't rewrite {}: {e}",
                                    d.disk,
                                    d.target,
                                    d.by.shown(&d.disk),
                                    p.join(".")
                                ),
                            )
                            .with("disk", &d.disk)
                            .with("target", d.target.trim_start_matches("/dev/"))
                            .with("reason", "other"),
                        );
                    }
                }
                f.new_end.push(t.disk.clone());
                f.disks.push(d);
            }
        }
    }
    if !f.disks.is_empty() && f.problems.is_empty() {
        f.v = Some(out);
    }
    f
}

/// The size the dump gives source disk DISK (0 when it doesn't).
fn source_size(v: &Value, disk: &str) -> u64 {
    v.at(&["storage", "disks"])
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|x| s(x, "name").as_deref() == Some(disk))
        .and_then(|x| u(x, "size_bytes"))
        .unwrap_or(0)
}

/// Whether the table HAVE, found on a target of T's size, is one a fit of
/// this dump wrote: the geometry `fit` comes to for some PCT, 1 to
/// `FIT_PCT_MAX` (`--fit-largest`'s and `--fit`'s), or for fill, and no
/// other.  A disk someone resized by hand, or an older restore of the same
/// machine, is nothing of ours, so it's left to the usual checks.  Gives the
/// partition that changed size, the sectors it changed by, and the least
/// flag that writes it (`By::Pct`: on one disk `--fit-largest` writes the
/// same; `By::Fill` only where no percentage does).
pub fn wrote(v: &Value, t: &Target, have: &[(u32, u64, u64)]) -> Option<(u32, i64, By)> {
    let tries = (1..=super::FIT_PCT_MAX).map(By::Pct).chain([By::Fill]);
    // Percentages that come to the same partition size come to the same
    // table: each is rewritten and compared once.
    let mut seen: Vec<u64> = Vec::new();
    for by in tries {
        let Ok(Outcome::Fitted(d)) = one_with(v, t, by, Strict::Unmeasured) else {
            continue;
        };
        let Some(p) = &d.part else { continue };
        if seen.contains(&p.new_sectors) {
            continue;
        }
        seen.push(p.new_sectors);
        let f = fit_each(v, &[(t.clone(), by)]);
        let Some(g) = f.v.as_ref().and_then(|out| geometry(out, &t.disk)) else {
            continue;
        };
        if g.len() == have.len() && g.iter().all(|x| have.contains(x)) {
            return Some((p.number, p.new_sectors as i64 - p.old_sectors as i64, by));
        }
    }
    None
}

/// A source device's entry in V by its kernel name: a disk, a partition,
/// a device-mapper device or an md array.
fn device<'a>(v: &'a Value, name: &str) -> Option<&'a Value> {
    for sect in ["disks", "dm_devices", "md_arrays"] {
        for d in v
            .at(&["storage", sect])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if s(d, "name").as_deref() == Some(name) {
                return Some(d);
            }
            if let Some(p) = d
                .get("partitions")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .find(|p| s(p, "name").as_deref() == Some(name))
            {
                return Some(p);
            }
        }
    }
    None
}

/// The devices that sit on any of DEVS: device-mapper devices by their
/// slaves, md arrays by their members.
fn above(v: &Value, devs: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for d in v
        .at(&["storage", "dm_devices"])
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if d.get("slaves").and_then(Value::as_array).is_some_and(|sl| {
            sl.iter()
                .any(|x| x.as_str().is_some_and(|x| devs.iter().any(|d| d == x)))
        }) {
            out.extend(s(d, "name"));
        }
    }
    for d in v
        .at(&["storage", "md_arrays"])
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if d.at(&["md", "members"])
            .and_then(Value::as_array)
            .is_some_and(|m| {
                m.iter().any(|x| {
                    x.get("device")
                        .and_then(Value::as_str)
                        .is_some_and(|x| devs.iter().any(|d| d == x))
                })
            })
        {
            out.extend(s(d, "name"));
        }
    }
    out
}

/// The dump's mounts, and whether another hid each: then its size and the space
/// in use there are those of what was seen in its place.
fn mounts(v: &Value) -> impl Iterator<Item = (&Value, bool)> {
    let hidden = super::elsewhere::taken_for_hidden(v);
    v.at(&["storage", "mounts"])
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
        .map(move |(i, m)| (m, hidden.contains(&i)))
}

/// The dump's mount of what's on source device DEV (vda3), or else of what
/// sits on it (a LUKS mapping, an LV, an array), nearest first and the
/// shortest mount point of those, one that was hidden last, and whether it was:
/// None where nothing on it was mounted.  A second view of a directory
/// (`alias_of`: `SteamOS`'s /nix is one of /home) comes after the mounts
/// themselves, as its name says little of what is there.
fn mount_entry<'a>(v: &'a Value, dev: &str) -> Option<(&'a Value, bool)> {
    let mounts: Vec<(&Value, bool)> = mounts(v).collect();
    let mut level = vec![dev.to_string()];
    for _ in 0..5 {
        let here = mounts
            .iter()
            .filter(|(m, _)| s(m, "device").is_some_and(|d| level.contains(&d)))
            .min_by_key(|(m, hidden)| {
                let len = s(m, "target").map_or(usize::MAX, |t| t.len());
                (*hidden, m.get("alias_of").is_some(), len)
            });
        if let Some(m) = here {
            return Some(*m);
        }
        level = above(v, &level);
        if level.is_empty() {
            break;
        }
    }
    None
}

/// Where what's on source device DEV was mounted (`mount_entry`).
pub fn mount_of(v: &Value, dev: &str) -> Option<String> {
    mount_entry(v, dev).and_then(|(m, _)| s(m, "target"))
}

/// The space in use there; None too where every mount of it was hidden.
pub fn used_at_mount(v: &Value, dev: &str) -> Option<u64> {
    let (m, hidden) = mount_entry(v, dev)?;
    u(m, "used_bytes").filter(|_| !hidden)
}

/// The one pool of POOLS (`pools_from_labels` or `imported_pools`) that
/// zfs_member CONTENT belongs to: by the pool's GUID (GUID of each) where
/// the content has one, as a stale exported pool may share the name; else
/// by name, and None when two pools have it.
fn one_pool<'a>(
    pools: Option<&'a Value>,
    content: &Value,
    guid: impl Fn(&Value) -> Option<u64>,
) -> Option<&'a Value> {
    let pools = pools.and_then(Value::as_array)?;
    let mut found = match u(content, "pool_guid").or_else(|| u(content, "uuid")) {
        Some(g) => pools.iter().filter(|x| guid(x) == Some(g)).collect::<Vec<_>>(),
        None => {
            let name = s(content, "pool_name").or_else(|| s(content, "label"))?;
            pools
                .iter()
                .filter(|x| s(x, "name").as_deref() == Some(name.as_str()))
                .collect()
        }
    };
    (found.len() == 1).then(|| found.remove(0))
}

/// The space in use at the backup on source partition PART where no mount
/// of it or of what sits on it says (`mount_entry`), from the figures the
/// other systems' dumps carry since RT10m: the one device of a ZFS pool
/// gives the pool's `allocated` (a pool of more devices: None, as their
/// share isn't known); one holding a BSD disklabel gives its label
/// partitions' mounts added up (those inside it by start sector, or named
/// after it, as `DragonFly`'s vbd0s1a is of vbd0s1).  For the screens'
/// figures only (the verdict's and the plan's `used_bytes`): fit itself
/// still refuses to shrink either (`member`, `other_family`).
pub fn used_beyond_mounts(v: &Value, part: &str) -> Option<u64> {
    let disks = v.at(&["storage", "disks"]).and_then(Value::as_array)?;
    let (disk, p) = disks.iter().find_map(|d| {
        d.get("partitions")
            .and_then(Value::as_array)?
            .iter()
            .find(|p| s(p, "name").as_deref() == Some(part))
            .map(|p| (d, p))
    })?;
    if let Some(c) = p
        .get("content")
        .filter(|c| s(c, "type").as_deref() == Some("zfs_member"))
    {
        let zfs = v.at(&["storage", "zfs"])?;
        let members = one_pool(zfs.get("pools_from_labels"), c, |x| u(x, "pool_guid"))?
            .get("member_devices")
            .and_then(Value::as_array)?;
        if members.len() != 1 || members[0].as_str() != Some(part) {
            return None;
        }
        return one_pool(zfs.at(&["tools", "imported_pools"]), c, |x| {
            x.get("properties").and_then(|p| u(p, "guid"))
        })
        .and_then(|x| u(x, "allocated"));
    }
    let (start, sectors) = (u(p, "start_lba"), u(p, "sectors"));
    let inside: Vec<String> = disk
        .get("label_partitions")
        .and_then(Value::as_array)?
        .iter()
        .filter(|l| {
            // The slice's name and one letter (vbd0s1a of vbd0s1, not
            // vbd0s10a).
            let named = s(l, "name").is_some_and(|n| {
                n.strip_prefix(part)
                    .is_some_and(|r| r.len() == 1 && r.bytes().all(|b| b.is_ascii_lowercase()))
            });
            let within = match (u(l, "start_lba"), start, sectors) {
                (Some(ls), Some(ps), Some(pn)) => {
                    ls >= ps && ps.checked_add(pn).is_some_and(|end| ls < end)
                }
                _ => false,
            };
            named || within
        })
        .filter_map(|l| s(l, "name"))
        .collect();
    // Each mounted label partition once (a mount without figures: None,
    // not a part of the sum).
    let mut seen: Vec<String> = Vec::new();
    let mut total = None;
    for m in v
        .at(&["storage", "mounts"])
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(d) = s(m, "device").filter(|d| inside.contains(d) && !seen.contains(d)) else {
            continue;
        };
        total = Some(total.unwrap_or(0u64).saturating_add(u(m, "used_bytes")?));
        seen.push(d);
    }
    total
}

/// What source device DEV holds, as the plan document says it: its
/// content and what's inside it ("LUKS2, ext4", "LVM", "btrfs").
pub fn holds(v: &Value, dev: &str) -> Option<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = dev.to_string();
    for _ in 0..5 {
        let Some(c) = device(v, &cur)
            .and_then(|d| d.get("content"))
            .filter(|c| !c.is_null())
        else {
            break;
        };
        let kind = s(c, "type").unwrap_or_default();
        match kind.as_str() {
            "crypto_LUKS" => {
                out.push(format!("LUKS{}", s(c, "version").unwrap_or_default()));
                match above(v, std::slice::from_ref(&cur)).into_iter().next() {
                    Some(n) => cur = n,
                    None => break,
                }
            }
            "LVM2_member" => {
                out.push("LVM".into());
                break;
            }
            "" => break,
            k => {
                out.push(k.to_string());
                break;
            }
        }
    }
    (!out.is_empty()).then(|| out.join(", "))
}

/// The partition fit would change on source disk DISK: the largest that
/// isn't an MBR extended container (`one()` chooses it so), its number and
/// size in bytes; None where there's no one largest (no table, no
/// partition, a tie).
pub fn largest(v: &Value, disk: &str) -> Option<(String, u32, u64)> {
    let d = v
        .at(&["storage", "disks"])
        .and_then(Value::as_array)?
        .iter()
        .find(|x| s(x, "name").as_deref() == Some(disk))?;
    d.get("partition_table").filter(|t| !t.is_null())?;
    let sector = u(d, "logical_sector_size").unwrap_or(512).max(512);
    let mut parts: Vec<(String, u32, u64)> = Vec::new();
    for p in d
        .get("partitions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if p.get("extended").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let sectors = u(p, "sectors").or_else(|| u(p, "size_bytes").map(|b| b / sector))?;
        parts.push((
            s(p, "name").unwrap_or_default(),
            u(p, "number")? as u32,
            sectors * sector,
        ));
    }
    // ZimaOS (load/zimaos.rs, decision 4): casaos-data (p8) is the one fit
    // changes, whatever the raw slots' sizes.
    if let Some(n) = super::zimaos::fit_partition(v, disk) {
        return parts.into_iter().find(|p| p.0 == n);
    }
    let most = parts.iter().map(|p| p.2).max()?;
    let mut big = parts.into_iter().filter(|p| p.2 == most);
    let first = big.next()?;
    big.next().is_none().then_some(first)
}

/// The size verdicts search to this percentage, the most `--fit SRC=PCT`
/// takes; a shrink of more than that is `--fit SRC=fill`'s (`fill`).
pub const VERDICT_PCT_MAX: u64 = super::FIT_PCT_MAX;

/// What `--fit SRC=fill` would make of a bigger disk (`sizes[].grow`): the
/// largest partition's new size, or why it can't grow.
#[derive(Debug, Clone, PartialEq)]
pub struct Grow {
    pub possible: bool,
    pub to_bytes: Option<u64>,
    pub why: Option<String>,
    /// Fit's words where what is mounted on the largest keeps its size
    /// and only the partition grows (`DiskFit`'s `stays`): an LVM
    /// physical volume, a thin pool, a filesystem that didn't fill its
    /// partition.  None where it grows with the partition.
    pub mount_stays: Option<String>,
    /// The room past the last partition fill still leaves unused (an MBR
    /// entry's reach): 0 where the largest takes the whole disk.
    pub unused_bytes: u64,
    /// What `--fit SRC=fill-lv` would make of it, where the largest holds
    /// LVM and fill leaves what's mounted its size (`mount_stays`); None
    /// otherwise, and where fill can't grow at all.
    pub lv: Option<GrowLv>,
}

/// `sizes[].grow.lv`: the logical volume fill-lv grows and its new size,
/// or why it can't.
#[derive(Debug, Clone, PartialEq)]
pub struct GrowLv {
    pub possible: bool,
    /// `vg/root`, and its filesystem's mount (`/`, or `/home` for the
    /// largest), where known.
    pub name: Option<String>,
    pub mount: Option<String>,
    pub old_bytes: Option<u64>,
    pub to_bytes: Option<u64>,
    pub why: Option<String>,
    /// The PV is inside LUKS on the partition (the screen says "inside
    /// LUKS on sda3").
    pub luks: bool,
}

impl GrowLv {
    fn to_json(&self) -> Value {
        crate::json::Obj::new()
            .set("possible", self.possible)
            .set("name", self.name.clone())
            .set("mount", self.mount.clone())
            .set("old_bytes", self.old_bytes)
            .set("to_bytes", self.to_bytes)
            .set("why", self.why.clone())
            .set("luks", self.luks)
            .build()
    }
}

/// What a source disk would make of a disk of another size (holt-json.md,
/// "Disks of another size"): fit's own outcome for the pair, at the least
/// percentage that works, with fit's own figures.
#[derive(Debug, Clone, PartialEq)]
pub struct Verdict {
    pub source: String,
    /// same, `smaller_slack`, smaller, bigger, `data_wont_fit`, `cant_resize`;
    /// `beyond_limit` is no longer given (a shrink past 99 % is `smaller`
    /// with `fill`), though a client still reads it from an older bko-holt.
    pub verdict: &'static str,
    pub fit_pct: Option<u64>,
    /// A smaller disk that only `--fit SRC=fill` takes: the shrink is past
    /// 99 %, what a percentage reaches, and the data fits (`fit_pct` null).
    pub fill: bool,
    pub change_pct: Option<f64>,
    pub partition: Option<String>,
    pub mount: Option<String>,
    pub old_bytes: Option<u64>,
    pub new_bytes: Option<u64>,
    pub used_bytes: Option<u64>,
    pub margin_bytes: Option<u64>,
    pub needed_bytes: Option<u64>,
    pub most_bytes: Option<u64>,
    pub data_fits: Option<bool>,
    pub reason: Option<String>,
    /// A bigger disk's grow to fill; None for any other.
    pub grow: Option<Grow>,
    pub why: Option<String>,
}

impl Verdict {
    pub fn to_json(&self) -> Value {
        crate::json::Obj::new()
            .set("source", self.source.as_str())
            .set("verdict", self.verdict)
            .set("fit_pct", self.fit_pct)
            .set("fill", self.fill)
            .set("change_pct", self.change_pct)
            .set("partition", self.partition.clone())
            .set("mount", self.mount.clone())
            .set("old_bytes", self.old_bytes)
            .set("new_bytes", self.new_bytes)
            .set("used_bytes", self.used_bytes)
            .set("margin_bytes", self.margin_bytes)
            .set("needed_bytes", self.needed_bytes)
            .set("most_bytes", self.most_bytes)
            .set("data_fits", self.data_fits)
            .set("reason", self.reason.clone())
            .set(
                "grow",
                self.grow.as_ref().map(|g| {
                    crate::json::Obj::new()
                        .set("possible", g.possible)
                        .set("to_bytes", g.to_bytes)
                        .set("why", g.why.clone())
                        .set("mount_stays", g.mount_stays.clone())
                        .set("unused_bytes", g.unused_bytes)
                        .set("lv", g.lv.as_ref().map(GrowLv::to_json))
                        .build()
                }),
            )
            .set("why", self.why.clone())
            .build()
    }
}

/// How much a partition of OLD bytes changes to be NEW: a percentage of
/// OLD, to one decimal.
fn change_pct(old: u64, new: u64) -> Option<f64> {
    (old > 0).then(|| ((old.abs_diff(new) as f64) * 1000.0 / old as f64).round() / 10.0)
}

/// The largest partition doesn't grow, and WHY.
fn no_growth(why: String) -> Grow {
    Grow {
        possible: false,
        to_bytes: None,
        why: Some(why),
        mount_stays: None,
        unused_bytes: 0,
        lv: None,
    }
}

/// What `--fit SRC=fill` makes of the pair T, a bigger disk: the largest
/// partition's new size, or why it doesn't grow (fit's own words: another
/// system's layout, no table, a stack fit refuses, an MBR entry's reach).
fn grow(v: &Value, t: &Target) -> Grow {
    let no = no_growth;
    match one_by(v, t, By::Fill) {
        Ok(Outcome::Fitted(d)) => match &d.part {
            Some(p) => Grow {
                possible: true,
                to_bytes: Some(p.new_sectors * d.sector),
                why: None,
                mount_stays: d.stays.clone(),
                unused_bytes: d.unused_bytes,
                lv: d.stays.as_ref().and_then(|_| grow_lv(v, t, &p.name)),
            },
            None => no(d.notes.join("; ")),
        },
        Ok(Outcome::Unused(n)) => no(n),
        Ok(Outcome::Same) => no("the target is the same size".into()),
        Err(e) => no(e
            .first()
            .map_or_else(|| "fit refuses it".to_string(), |p| p.text.clone())),
    }
}

/// `grow.lv` for the pair T, whose largest partition PART fill grows
/// leaving what's mounted its size: fit's own outcome of `--fit
/// SRC=fill-lv`.  None where PART holds no LVM (on it, or inside LUKS on it).
fn grow_lv(v: &Value, t: &Target, part: &str) -> Option<GrowLv> {
    if !holds(v, part).is_some_and(|h| h.ends_with("LVM")) {
        return None;
    }
    let at = fill_lv_at(v, &t.disk);
    let luks = at.as_ref().is_some_and(|l| l.luks);
    let named = |l: &LvAt| {
        let mount = lv_dm_name(v, &l.vg, &l.lv).and_then(|d| mount_of(v, &d));
        (Some(l.full()), mount, Some(l.bytes))
    };
    Some(match one_by(v, t, By::FillLv) {
        Ok(Outcome::Fitted(DiskFit { lv: Some(l), .. })) => GrowLv {
            possible: true,
            name: Some(l.name),
            mount: l.mount,
            old_bytes: Some(l.old_bytes),
            to_bytes: Some(l.new_bytes),
            why: None,
            luks,
        },
        r => {
            let why = match r {
                Err(e) => e.first().map(|p| p.text.clone()),
                Ok(_) => None,
            };
            let (name, mount, old_bytes) = at.as_ref().map_or((None, None, None), named);
            GrowLv {
                possible: false,
                name,
                mount,
                old_bytes,
                to_bytes: None,
                why: Some(why.unwrap_or_else(|| "fill-lv grows no logical volume here".into())),
                luks,
            }
        }
    })
}

/// Why no `--fit` is taken for V's system, whatever the disk: load refuses the
/// flag for these two (load/steamos.rs, kdelinux.rs), so the size verdicts
/// must not offer it.
fn never_fits(v: &Value) -> Option<String> {
    if super::steamos::of(v).is_some() {
        Some(super::steamos::not_with("--fit"))
    } else {
        super::kdelinux::of(v).map(|_| super::kdelinux::not_fitted("--fit"))
    }
}

/// The verdict for source disk DISK of V onto a disk NODE of `SIZE_BYTES`
/// bytes: `one()` for the single pair at increasing percentages (fit's own
/// rule, so the plan that follows agrees), the figures fit computes.  A system
/// that load fits to no disk (`never_fits`) keeps its sizes.
pub fn verdict(v: &Value, disk: &str, node: &str, size_bytes: u64) -> Verdict {
    let t = Target {
        disk: disk.to_string(),
        path: format!("/dev/{node}"),
        size_bytes,
    };
    let d = v
        .at(&["storage", "disks"])
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|x| s(x, "name").as_deref() == Some(disk));
    let sector = d
        .and_then(|d| u(d, "logical_sector_size"))
        .unwrap_or(512)
        .max(512);
    let (src, new) = (source_size(v, disk), size_bytes - size_bytes % sector);
    let big = largest(v, disk);
    let mut out = Verdict {
        source: disk.to_string(),
        verdict: "same",
        fit_pct: None,
        fill: false,
        change_pct: None,
        partition: big.as_ref().map(|b| b.0.clone()),
        mount: big.as_ref().and_then(|b| mount_of(v, &b.0)),
        old_bytes: big.as_ref().map(|b| b.2),
        new_bytes: None,
        used_bytes: big
            .as_ref()
            .and_then(|b| used_at_mount(v, &b.0).or_else(|| used_beyond_mounts(v, &b.0))),
        margin_bytes: None,
        needed_bytes: None,
        most_bytes: None,
        data_fits: None,
        reason: None,
        grow: None,
        why: None,
    };
    if new == src {
        return out;
    }
    if let Some(why) = never_fits(v) {
        if new > src {
            out.verdict = "bigger";
            out.data_fits = Some(true);
            out.grow = Some(no_growth(why));
        } else {
            out.verdict = "cant_resize";
            out.reason = Some("other".into());
            out.why = Some(why);
        }
        return out;
    }
    // A shrinking filesystem's figures, fit's: the room it wants beside the
    // data, the least it may shrink to, and the most it gets here.
    let figures = |out: &mut Verdict, f: &DataFit| {
        let margin = f.need - f.shrink;
        out.used_bytes = Some(f.used);
        out.margin_bytes = Some(margin);
        out.needed_bytes = Some(f.size.saturating_sub(f.free) + margin);
        out.most_bytes = Some(f.size - f.shrink);
    };
    let part_figures = |out: &mut Verdict, d: &DiskFit| {
        if let Some(p) = &d.part {
            out.new_bytes = Some(p.new_sectors * d.sector);
            out.change_pct = change_pct(p.old_sectors * d.sector, p.new_sectors * d.sector);
        }
    };
    if new > src {
        out.verdict = "bigger";
        out.data_fits = Some(true);
        out.grow = Some(grow(v, &t));
        // The least percentage that has the largest take the whole extra.
        for pct in 1..=super::FIT_PCT_MAX {
            match one_by(v, &t, By::Pct(pct)) {
                Ok(Outcome::Fitted(d)) if d.part.is_none() => break,
                Ok(Outcome::Fitted(d)) if d.unused_bytes == 0 => {
                    out.fit_pct = Some(pct);
                    part_figures(&mut out, &d);
                    break;
                }
                Ok(Outcome::Fitted(_)) => {}
                _ => break,
            }
        }
        return out;
    }
    // Smaller: the least percentage fit takes.  Only a percentage too
    // small (fit_over_pct) depends on it; any other refusal is the pair's.
    let mut last = Vec::new();
    for pct in 1..=VERDICT_PCT_MAX {
        match one_by(v, &t, By::Pct(pct)) {
            Ok(Outcome::Fitted(d)) => {
                out.fit_pct = Some(pct);
                out.data_fits = Some(true);
                match &d.part {
                    None => {
                        out.verdict = "smaller_slack";
                        out.new_bytes = out.old_bytes;
                        out.change_pct = out.old_bytes.map(|_| 0.0);
                    }
                    Some(_) => {
                        out.verdict = "smaller";
                        part_figures(&mut out, &d);
                        if let Some(f) = d.fits.first() {
                            figures(&mut out, f);
                        }
                    }
                }
                return out;
            }
            Ok(_) => return out,
            Err(e) => {
                let over = e.iter().all(|p| p.code == ProblemCode::FitOverPct);
                last = e;
                if !over {
                    break;
                }
            }
        }
    }
    // No percentage reaches it: fill, which no percentage caps, takes the
    // shrink where the data fits (the user's rule: the data decides).
    if !last.is_empty() && last.iter().all(|p| p.code == ProblemCode::FitOverPct) {
        match one_by(v, &t, By::Fill) {
            Ok(Outcome::Fitted(d)) if d.part.is_some() => {
                out.verdict = "smaller";
                out.fill = true;
                out.data_fits = Some(true);
                part_figures(&mut out, &d);
                if let Some(f) = d.fits.first() {
                    figures(&mut out, f);
                }
                return out;
            }
            Ok(_) => return out,
            Err(e) => last = e,
        }
    }
    // No flag fits.  The figures as fit would have them with the data
    // test only recorded (one_lax), at the most there is (fill's: no
    // percentage caps it).
    let lax = one_lax(v, &t, By::Fill);
    if let Ok(Outcome::Fitted(d)) = &lax {
        part_figures(&mut out, d);
        if let Some(f) = d.fits.first() {
            figures(&mut out, f);
        }
    }
    let Some(p) = last.first() else { return out };
    out.why = Some(p.text.clone());
    match p.code {
        ProblemCode::DataWontFit => {
            out.verdict = "data_wont_fit";
            out.data_fits = Some(false);
            out.reason = Some("data".into());
            let n = |k: &str| p.field(k).and_then(Value::as_u64);
            out.used_bytes = n("used_bytes").or(out.used_bytes);
            out.margin_bytes = n("margin_bytes").or(out.margin_bytes);
            out.needed_bytes = n("needed_bytes").or(out.needed_bytes);
            out.most_bytes = n("most_bytes").or(out.most_bytes);
        }
        ProblemCode::FitOverPct => {
            // Fill has no percentage, so it never says this; kept for a
            // refusal that does: whether the data would fit even so.
            let fits =
                matches!(&lax, Ok(Outcome::Fitted(d)) if d.fits.iter().all(|f| f.free >= f.need));
            out.verdict = if fits {
                "beyond_limit"
            } else {
                "data_wont_fit"
            };
            out.data_fits = Some(fits);
            out.reason = (!fits).then(|| "data".to_string());
        }
        ProblemCode::DataUnknown => {
            out.verdict = "cant_resize";
            out.reason = Some("no_usage".into());
        }
        _ => {
            out.verdict = "cant_resize";
            out.reason = Some(p.str_field("reason").unwrap_or("other").to_string());
        }
    }
    out
}

/// Every partition of DISK in V, as (number, start, sectors).
fn geometry(v: &Value, disk: &str) -> Option<Vec<(u32, u64, u64)>> {
    let d = v
        .at(&["storage", "disks"])
        .and_then(Value::as_array)?
        .iter()
        .find(|x| s(x, "name").as_deref() == Some(disk))?;
    let ss = u(d, "logical_sector_size").unwrap_or(512).max(512);
    let mut out = Vec::new();
    for p in d.get("partitions").and_then(Value::as_array)? {
        out.push((
            u(p, "number")? as u32,
            u(p, "start_lba").or_else(|| u(p, "start_bytes").map(|b| b / ss))?,
            u(p, "sectors").or_else(|| u(p, "size_bytes").map(|b| b / ss))?,
        ));
    }
    Some(out)
}

#[allow(clippy::large_enum_variant)]
pub(crate) enum Outcome {
    /// The target is the same size: nothing to do, and nothing to say.
    Same,
    /// Nothing changes but where the table ends.
    Unused(String),
    Fitted(DiskFit),
}

/// A partition of the source disk, as the fit needs it.
struct P {
    i: usize,
    number: u32,
    name: String,
    start: u64,
    sectors: u64,
    extended: bool,
    logical: bool,
}

impl P {
    fn end(&self) -> u64 {
        self.start + self.sectors - 1
    }
}

/// Whether a filesystem whose data wouldn't fit refuses the fit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Strict {
    /// It does (the size verdicts).
    Yes,
    /// But for a btrfs that the dump measured and mkfs.btrfs can make so small:
    /// load/space.rs has the last word (a plan).
    Unmeasured,
    /// Its figures are only recorded (`one_lax`: the size verdicts' figures
    /// for a disk the data doesn't fit).
    No,
}

/// One disk's fit, worked out on the dump as it is.
struct One<'a> {
    v: &'a Value,
    t: &'a Target,
    disk: &'a Value,
    /// The path of the disk in the dump.
    at: Vec<String>,
    sector: u64,
    /// The disk's size, and the last sector a partition may end on, as the
    /// source had them and as the target has them.
    old_size: u64,
    new_size: u64,
    old_last: u64,
    new_last: u64,
    edits: Vec<(Vec<String>, Value)>,
    notes: Vec<String>,
    fits: Vec<DataFit>,
    strict: Strict,
    /// Bigger: the room left unused (`DiskFit`'s `unused_bytes`).
    unused: u64,
    /// Bigger: why what's on the largest keeps its size (`DiskFit`'s
    /// `stays`).
    stays: Option<String>,
    /// `fill-lv`: the logical volume that grew (`DiskFit`'s `lv`).
    lv: Option<LvFit>,
    by: By,
}

/// One disk's fit (fit's own, per pair) as BY asks: its outcome, or the
/// problems that refuse it.
pub(crate) fn one_by(v: &Value, t: &Target, by: By) -> Result<Outcome, Vec<Problem>> {
    one_with(v, t, by, Strict::Yes)
}

/// `one_by()`, where data that wouldn't fit refuses nothing: its `DataFit`
/// says so.  For the size verdicts' figures only; never a plan's.
fn one_lax(v: &Value, t: &Target, by: By) -> Result<Outcome, Vec<Problem>> {
    one_with(v, t, by, Strict::No)
}

/// `one_raw`, its texts naming the flag BY is (`By::relabel`).
fn one_with(v: &Value, t: &Target, by: By, strict: Strict) -> Result<Outcome, Vec<Problem>> {
    let name = |x: &str| by.relabel(x, &t.disk);
    // fill-lv always grows one LV, or is refused: never the partition
    // alone, so the flag never means two things.
    let no_lv = |n: String| {
        Err(vec![why(
            "other",
            format!(
                "{}: no logical volume grows: {}; {} grows the partition alone",
                by.flag(&t.disk),
                name(&n),
                By::Fill.flag(&t.disk)
            ),
        )
        .problem(&format!("{} -> {}", t.disk, t.path), t)])
    };
    match one_raw(v, t, by, strict) {
        Ok(Outcome::Unused(n)) if by.grows_lv() => no_lv(n),
        Ok(Outcome::Fitted(d)) if by.grows_lv() && d.lv.is_none() => no_lv(d.notes.join("; ")),
        Err(ps) => Err(ps
            .into_iter()
            .map(|mut p| {
                p.text = name(&p.text);
                p
            })
            .collect()),
        Ok(Outcome::Unused(n)) => Ok(Outcome::Unused(name(&n))),
        Ok(Outcome::Fitted(mut d)) => {
            for n in &mut d.notes {
                *n = name(n);
            }
            Ok(Outcome::Fitted(d))
        }
        Ok(Outcome::Same) => Ok(Outcome::Same),
    }
}

fn one_raw(v: &Value, t: &Target, by: By, strict: Strict) -> Result<Outcome, Vec<Problem>> {
    // None: fill, which no percentage caps.
    let pct = by.pct();
    let who = format!("{} -> {}", t.disk, t.path);
    let no = |w: Why| -> Result<Outcome, Vec<Problem>> { Err(vec![w.problem(&who, t)]) };
    let disks = v.at(&["storage", "disks"]).and_then(Value::as_array);
    let Some((di, disk)) = disks.and_then(|a| {
        a.iter()
            .position(|x| s(x, "name").as_deref() == Some(t.disk.as_str()))
            .map(|i| (i, &a[i]))
    }) else {
        return no(why(
            "other",
            format!("--fit-largest: the dump has no disk {}", t.disk),
        ));
    };
    let sector = u(disk, "logical_sector_size").unwrap_or(512).max(512);
    let old_size = u(disk, "size_bytes").unwrap_or(0);
    let new_size = t.size_bytes - t.size_bytes % sector;
    if old_size == 0 {
        return no(why(
            "other",
            "--fit-largest: the dump doesn't give the source disk's size".into(),
        ));
    }
    if new_size == old_size {
        return Ok(Outcome::Same);
    }
    let bigger = new_size > old_size;
    let extra = || human(new_size.saturating_sub(old_size));
    if by.grows_lv() && !bigger {
        return no(why(
            "other",
            format!(
                "{} only grows, and the target is {} smaller; {} shrinks the largest partition",
                by.flag(&t.disk),
                human(old_size - new_size),
                By::Fill.flag(&t.disk)
            ),
        ));
    }
    // Another system's layout: its table goes on with write-table, not with
    // the sfdisk script the fit rewrites.
    if let Some(fam) = crate::other::Family::of_layout(v) {
        if !bigger {
            return no(why(
                "other_family",
                format!(
                    "--fit-largest changes the partition tables sfdisk writes; this dump is {}'s, whose table load writes itself, so a smaller target is still refused",
                    fam.name()
                ),
            ));
        }
        return Ok(Outcome::Unused(format!(
            "{who}: the target is bigger; --fit-largest doesn't grow a {} layout, so the extra {} stays unused",
            fam.name(),
            extra()
        )));
    }
    let Some(table) = disk.get("partition_table").filter(|x| !x.is_null()) else {
        if !bigger {
            return no(why("no_table", "the source disk has no partition table, so --fit-largest has no partition to fit; version 1 needs the same size or bigger".into()));
        }
        return Ok(Outcome::Unused(format!(
            "{who}: the target is bigger; {} holds no partition table, so the extra {} stays unused",
            t.disk,
            extra()
        )));
    };
    let gpt = s(table, "type").as_deref() == Some("gpt");
    let total = new_size / sector;
    // Where the last partition may end: a GPT keeps the source's table
    // length, so its backup header and entries take the same room at the
    // new end; an MBR's last sector is the disk's.
    let entry_sectors = u(table, "entry_count")
        .unwrap_or(128)
        .saturating_mul(u(table, "entry_size").unwrap_or(128))
        .div_ceil(sector);
    let tail = if gpt { 2 + entry_sectors } else { 1 };
    if total <= tail {
        return no(why(
            "table_too_small",
            format!(
                "--fit-largest: a target of {} is too small for a partition table",
                human(new_size)
            ),
        ));
    }
    // The report's figure only.  A disk too small for its own table has
    // none, unless the table says it.
    let Some(old_last) = u(table, "last_usable_lba")
        .filter(|_| gpt)
        .or_else(|| (old_size / sector).checked_sub(tail))
    else {
        return no(why(
            "other",
            format!(
                "--fit-largest: the dump gives {} a size_bytes of {old_size}, too small for its own partition table",
                t.disk
            ),
        ));
    };
    // A bigger GPT target keeps the source's tail past its last usable LBA
    // (write-table's and the sfdisk script's rule, writetable::gpt_last_kept):
    // FreeBSD's 4 KiB-aligned end, illumos' 16 KiB entry reserve.  A smaller
    // one ends where its backup entries start, as before: a source whose
    // table ends short of its own end says nothing about the target.
    let new_last = if gpt && bigger {
        super::writetable::gpt_last_kept(
            old_size / sector,
            u(table, "last_usable_lba"),
            u(table, "backup_lba"),
            total,
            entry_sectors,
        )
    } else {
        total - tail
    };
    let mut parts = Vec::new();
    for (i, p) in disk
        .get("partitions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
    {
        let (Some(number), Some(start), Some(sectors)) = (
            u(p, "number"),
            u(p, "start_lba").or_else(|| u(p, "start_bytes").map(|b| b / sector)),
            u(p, "sectors").or_else(|| u(p, "size_bytes").map(|b| b / sector)),
        ) else {
            return no(why(
                "other",
                "--fit-largest: a partition without a number, a start or a size".into(),
            ));
        };
        // No dump has one; `P::end` and the largest's shares count on it.
        if sectors == 0 {
            return no(why(
                "other",
                format!("--fit-largest: the layout gives partition {number} a size of 0"),
            ));
        }
        parts.push(P {
            i,
            number: number as u32,
            name: s(p, "name").unwrap_or_default(),
            start,
            sectors,
            extended: p.get("extended").and_then(Value::as_bool) == Some(true),
            logical: p.get("logical").and_then(Value::as_bool) == Some(true),
        });
    }
    parts.sort_by_key(|p| p.start);
    if parts.is_empty() {
        if !bigger {
            return no(why("no_partition", "the source disk's table holds no partition, so --fit-largest has none to fit; version 1 needs the same size or bigger".into()));
        }
        return Ok(Outcome::Unused(format!(
            "{who}: the target is bigger; {} has no partition to grow, so the extra {} stays unused",
            t.disk,
            extra()
        )));
    }
    let mut o = One {
        v,
        t,
        disk,
        at: path(&["storage", "disks", &di.to_string()]),
        sector,
        old_size,
        new_size,
        old_last,
        new_last,
        edits: vec![],
        notes: vec![],
        fits: vec![],
        strict,
        unused: 0,
        stays: None,
        lv: None,
        by,
    };
    let mib = (MIB / sector).max(1);
    let last_end = parts.iter().map(P::end).max().unwrap_or(0);

    // A smaller target that still holds every partition: only the source's
    // own slack was lost, so no partition changes.  What's gone is the
    // difference between the disks: a source whose table ends short of its
    // own end (a disk grown without moving the table) has a last usable
    // sector that says nothing about it.
    if !bigger && last_end <= new_last {
        o.disk_edits(table, gpt, total);
        o.notes.push(format!(
            "no partition changes: the last one ends at sector {last_end}, and the target holds partitions through sector {new_last}; only {} of the source's unused space is gone",
            human(old_size - new_size)
        ));
        return Ok(o.done(None, vec![]));
    }

    // The largest partition, which an MBR's extended container isn't.
    let mut cands: Vec<&P> = parts.iter().filter(|p| !p.extended).collect();
    cands.sort_by(|a, b| b.sectors.cmp(&a.sectors).then(a.number.cmp(&b.number)));
    // ZimaOS (load/zimaos.rs, decision 4): casaos-data (p8) only, never a
    // raw slot, whatever the sizes.
    let zima = super::zimaos::fit_partition(v, &t.disk);
    let chosen = match &zima {
        Some(n) => parts.iter().find(|p| p.name == *n),
        None => cands.first().copied(),
    };
    let Some(big) = chosen else {
        return no(why(
            "no_partition",
            "--fit-largest: the disk holds nothing but an extended partition".into(),
        ));
    };
    let tied: Vec<String> = cands
        .iter()
        .filter(|p| p.sectors == big.sectors)
        .map(|p| format!("{} ({})", p.name, human(p.sectors * sector)))
        .collect();
    if tied.len() > 1 && zima.is_none() {
        return no(why(
            "tied",
            format!(
                "--fit-largest: {} are the same size, so there's no one largest partition",
                tied.join(" and ")
            ),
        ));
    }
    // A raw partition (crate::rawpart) comes back byte for byte: its size
    // is exact, so the fit never chooses it.
    if disk
        .at(&["partitions", &big.i.to_string(), "raw_partition"])
        .is_some_and(|r| !r.is_null())
    {
        return no(why(
            "raw_partition",
            format!(
                "--fit-largest: the largest partition {} is a raw partition, which comes back byte for byte, so its size is exact",
                big.name
            ),
        ));
    }
    if big.logical {
        return no(why(
            "logical",
            format!(
                "--fit-largest: the largest partition {} is an MBR logical partition, whose start the extended partition's chain records",
                big.name
            ),
        ));
    }
    // Only what starts after the largest moves, so the first partition
    // never does: the gap after the MBR, where GRUB's core image sits, is
    // where it was, and so is anything else before the largest.
    let moved: Vec<&P> = parts.iter().filter(|p| p.start > big.start).collect();
    for m in &moved {
        if m.logical || m.extended {
            return no(why(
                "logical",
                format!(
                    "--fit-largest: {} would have to move, and it's an MBR {} partition, whose start the extended partition's chain records",
                    m.name,
                    if m.logical { "logical" } else { "extended" }
                ),
            ));
        }
        let pv = &disk
            .at(&["partitions", &m.i.to_string()])
            .cloned()
            .unwrap_or(Value::Null);
        if pv.get("esp_image").is_some()
            || pv
                .at(&["boot_code", "image_b64"])
                .is_some_and(|b| !b.is_null())
        {
            return no(why(
                "moves_bytes",
                format!(
                    "--fit-largest: {} would have to move, and the dump holds its bytes to put back where they were",
                    m.name
                ),
            ));
        }
        // A FAT's BPB records the sector its partition starts at, which
        // mkfs.fat is given as -h: a moved one is told the new start below,
        // and one recording anything else isn't a start the fit can mend.
        let mc = pv.get("content").cloned().unwrap_or(Value::Null);
        if let Some(h) = u(&mc, "hidden_sectors").filter(|&h| h != 0 && h != m.start) {
            return no(why(
                "fat_start",
                format!(
                    "--fit-largest: {} would have to move, and the filesystem on it records sector {h} as its first, not its own start {}",
                    m.name, m.start
                ),
            ));
        }
    }

    // How much the largest gives up or takes on, in whole MiB.
    let room = new_last.saturating_sub(last_end) / mib * mib;
    let cap = pct.map_or(u64::MAX, |p| big.sectors * p / 100 / mib * mib);
    // An MBR entry holds a 32-bit start and a 32-bit sector count, so
    // nothing may grow or move past the last sector one can reach; sfdisk
    // refuses such a table outright.  A GPT's are 64-bit.
    let entry_room = if gpt {
        u64::MAX
    } else {
        let furthest = moved
            .iter()
            .map(|m| m.end())
            .max()
            .unwrap_or(0)
            .max(big.end());
        MBR_LAST.saturating_sub(furthest) / mib * mib
    };
    let (shrink, grow) = if bigger {
        (0, room.min(cap).min(entry_room))
    } else {
        ((last_end - new_last).div_ceil(mib) * mib, 0)
    };
    // Growing, whatever is left past the last partition stays unused, as it
    // does without the flag (check_target's own note).  Under a MiB there
    // was never anything the fit could have done with it.
    let unused = match (
        bigger,
        new_last.saturating_sub(last_end + grow) / mib * mib * sector,
    ) {
        (true, n) if n > 0 => {
            o.unused = n;
            Some(format!(
                "the target is bigger; the extra {} stays unused",
                human(n)
            ))
        }
        _ => None,
    };
    if bigger && grow == 0 {
        o.disk_edits(table, gpt, total);
        let why = if entry_room < mib {
            format!("an MBR partition entry reaches no further than sector {MBR_LAST}")
        } else if cap < mib {
            format!("{}% of {} is less than 1 MiB", pct.unwrap_or(0), big.name)
        } else {
            "there's less than 1 MiB to grow into".to_string()
        };
        o.notes.push(format!("{} doesn't grow: {why}", big.name));
        o.notes.extend(unused);
        return Ok(o.done(None, vec![]));
    }
    o.notes.extend(unused);
    // A largest of no sectors has no percentage to give: refused below.
    if let Some(pct) = pct.filter(|&p| shrink > 0 && big.sectors > 0 && shrink * 100 > p * big.sectors) {
        let text = format!(
            "--fit-largest {pct}%: {} would have to shrink by {} of its {}, more than {pct}%",
            big.name,
            human(shrink * sector),
            human(big.sectors * sector)
        );
        return no(Why::coded(ProblemCode::FitOverPct, text)
            .with("needed_pct", (shrink * 100).div_ceil(big.sectors))
            .with("given_pct", pct));
    }
    if shrink >= big.sectors {
        return no(why(
            "other",
            format!(
                "--fit-largest: {} is only {}, and the target is {} too small",
                big.name,
                human(big.sectors * sector),
                human(shrink * sector)
            ),
        ));
    }
    let delta = shrink as i64 - grow as i64;
    let new_sectors = (big.sectors as i64 - delta) as u64;
    // One that would move to before the disk's start starts inside the
    // largest: no table has that.
    if let Some(m) = moved.iter().find(|m| m.start.checked_add_signed(-delta).is_none()) {
        return no(why(
            "other",
            format!(
                "--fit-largest: {} starts at sector {}, inside {} (sectors {} to {}): the dump's partitions overlap",
                m.name,
                m.start,
                big.name,
                big.start,
                big.end()
            ),
        ));
    }

    // A hybrid MBR's entries (beside a GPT's 0xEE one) follow the partition
    // each names: the largest's its new length, a moved one's its new
    // start.  One over bytes the fit moves or cuts that names no partition
    // exactly can't follow, and an MBR entry's 32 bits may not reach: the
    // fit is refused rather than the entry pointed at other data (audit
    // fit-1).  Bytes before the largest's new or old end, whichever comes
    // first, stay where they were, and so do the entries over them.  The
    // 0xEE entry (gdisk puts it in the biggest gap the others leave): one
    // from there on to the disk's end is stretched to the new end
    // (`disk_edits`); otherwise each of its ends moves as the bytes there.
    // FOLLOW: (entry, its new start, its new length).
    let mut follow: Vec<(usize, u64, u64)> = Vec::new();
    let stays_below = big.start + big.sectors.min(new_sectors);
    let big_end = big.start + big.sectors;
    let old_total = old_size / sector;
    let entries = table
        .at(&["protective_mbr", "entries"])
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for (ei, e) in entries.iter().enumerate().filter(|_| gpt) {
        let ty = s(e, "type").unwrap_or_default();
        let (Some(es), Some(en)) = (u(e, "start_lba"), u(e, "sectors")) else {
            continue;
        };
        let cant = |what: String| {
            no(why(
                "other",
                format!(
                    "--fit-largest: the hybrid MBR beside {}'s GPT lists sectors {es}+{en} (type {ty}){what}",
                    t.disk
                ),
            ))
        };
        let past32 = |start: u64, n: u64| start.saturating_add(n) > u64::from(u32::MAX) + 1;
        if ty == "0xee" {
            let reached = es.saturating_add(en) >= old_total.min(1 << 32);
            if es < big_end && es <= stays_below && (reached || entries.len() == 1) {
                continue;
            }
            // Each of its ends: before the largest's end it stays; from
            // the largest's old end on it moves with what follows (an end
            // at the largest's end follows the largest's new end).  One
            // inside the bytes the fit cuts has nowhere to go.
            let map = |x: u64| {
                if x >= big_end {
                    Some((x as i64 - delta) as u64)
                } else if x <= stays_below {
                    Some(x)
                } else {
                    None
                }
            };
            let to = map(es);
            let n = match to {
                Some(to) if reached => Some(total.saturating_sub(to).min(u64::from(u32::MAX))),
                Some(to) => map(es.saturating_add(en)).and_then(|end| end.checked_sub(to)),
                None => None,
            };
            match (to, n) {
                (Some(to), Some(n)) if (to, n) == (es, en) => {}
                // One to the end is capped as sfdisk caps it; any other
                // must end where an MBR entry reaches.
                (Some(to), Some(n))
                    if n > 0
                        && to <= u64::from(u32::MAX)
                        && to.saturating_add(n) <= total
                        && (reached || !past32(to, n)) =>
                {
                    follow.push((ei, to, n));
                }
                _ => {
                    return cant(
                        ": the fit would cut into what it covers, or move it past what an MBR entry reaches, so the entry can't follow".into(),
                    );
                }
            }
            continue;
        }
        // The largest's own entry first: growing, it ends at STAYS_BELOW.
        if es == big.start && en == big.sectors {
            if new_sectors > u64::from(u32::MAX) {
                return cant(format!(
                    ", {}, which would grow past the 2^32 sectors an MBR entry holds",
                    big.name
                ));
            }
            follow.push((ei, es, new_sectors));
        } else if es.saturating_add(en) <= stays_below {
            continue;
        } else if let Some(m) = moved.iter().find(|m| m.start == es && m.sectors == en) {
            let to = (m.start as i64 - delta) as u64;
            if past32(to, en) {
                return cant(format!(
                    ", {}, which would move past the 2^32 sectors an MBR entry reaches",
                    m.name
                ));
            }
            follow.push((ei, to, en));
        } else {
            return cant(
                ": the fit would move or cut what they hold, and they aren't one partition's, so the entry can't follow".into(),
            );
        }
    }

    // fill-lv: LVM on the largest, or inside LUKS on it, or nothing.
    if by.grows_lv() {
        let h = holds(v, &big.name).unwrap_or_else(|| "nothing the dump knows".into());
        if !h.ends_with("LVM") {
            return no(why(
                "other",
                format!(
                    "{}: {} holds {h}, not LVM: {} grows it",
                    by.flag(&t.disk),
                    big.name,
                    By::Fill.flag(&t.disk)
                ),
            ));
        }
    }
    // What the largest holds, and the filesystems that go with its size.
    let what = o
        .resize_inside(big, big.sectors * sector, new_sectors * sector, pct)
        .map_err(|e| vec![e.problem(&who, t)])?;

    o.disk_edits(table, gpt, total);
    let bp = under(&o.at, &["partitions", &big.i.to_string()]);
    let bv = o.part_json(big);
    o.put(&bv, &bp, "sectors", new_sectors);
    o.put(&bv, &bp, "size_bytes", new_sectors * sector);
    o.put(&bv, &bp, "end_lba", big.start + new_sectors - 1);
    o.put(&bv, &bp, "size", human(new_sectors * sector));
    let mut shifted = Vec::new();
    for m in &moved {
        let start = (m.start as i64 - delta) as u64;
        let mp = under(&o.at, &["partitions", &m.i.to_string()]);
        let mv = o.part_json(m);
        o.put(&mv, &mp, "start_lba", start);
        o.put(&mv, &mp, "start_bytes", start * sector);
        o.put(&mv, &mp, "end_lba", start + m.sectors - 1);
        // A FAT that moves is told where its partition now starts (mkfs.fat
        // -h writes that into the BPB); one recording anything else was
        // refused above.
        let mc = mv.get("content").cloned().unwrap_or(Value::Null);
        if u(&mc, "hidden_sectors") == Some(m.start) {
            o.put(&mc, &under(&mp, &["content"]), "hidden_sectors", start);
        }
        shifted.push((m.number, -delta));
    }
    for (ei, to, n) in follow {
        let p = under(&o.at, &["partition_table", "protective_mbr", "entries", &ei.to_string()]);
        let e = &entries[ei];
        let (es, en) = (u(e, "start_lba").unwrap_or(0), u(e, "sectors").unwrap_or(0));
        o.put(e, &p, "start_lba", to);
        o.put(e, &p, "start_bytes", to * sector);
        o.put(e, &p, "sectors", n);
        o.put(e, &p, "size_bytes", n * sector);
        // Its CHS bytes are computed again, as fdisk would (load's
        // writetable::pmbr_area), but where the sector stays or both are
        // past CHS's reach.
        let last = |s: u64, n: u64| s.saturating_add(n.saturating_sub(1));
        if !super::writetable::chs_still(es, to) {
            o.put(e, &p, "chs_start", Value::Null);
        }
        if !super::writetable::chs_still(last(es, en), last(to, n)) {
            o.put(e, &p, "chs_end", Value::Null);
        }
    }
    let part = PartFit {
        number: big.number,
        name: big.name.clone(),
        what,
        old_sectors: big.sectors,
        new_sectors,
    };
    Ok(o.done(Some(part), shifted))
}

impl<'a> One<'a> {
    /// The disk's partition entry as the dump holds it.
    fn part_json(&self, p: &P) -> Value {
        self.disk
            .at(&["partitions", &p.i.to_string()])
            .cloned()
            .unwrap_or(Value::Null)
    }

    /// Sets KEY of the object AT (whose path in the dump is PATH), where the
    /// dump has that key.
    fn put(&mut self, at: &Value, p: &[String], key: &str, x: impl Into<Value>) {
        if at.get(key).is_some() {
            self.edits.push((under(p, &[key]), x.into()));
        }
    }

    /// The disk's own size, and where its table ends.
    fn disk_edits(&mut self, table: &Value, gpt: bool, total: u64) {
        let (at, d, new_size) = (self.at.clone(), self.disk.clone(), self.new_size);
        self.put(&d, &at, "size_bytes", new_size);
        self.put(&d, &at, "size", human(new_size));
        if !gpt {
            return;
        }
        let tp = under(&at, &["partition_table"]);
        let (tv, new_last) = (table.clone(), self.new_last);
        self.put(&tv, &tp, "last_usable_lba", new_last);
        self.put(&tv, &tp, "backup_lba", total - 1);
        // The protective MBR's own entry reaches the new end too, where it
        // reached the source's (a hybrid MBR's 0xEE entry may cover only
        // the sectors before its other entries).
        // A lone 0xEE entry (a plain protective MBR) is stretched whatever
        // it covered, as before the hybrid MBR was written back.
        let old_total = self.old_size / self.sector.max(1);
        let entries = table
            .at(&["protective_mbr", "entries"])
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let lone = entries.len() == 1;
        for (i, e) in entries.iter().enumerate() {
            let start = u(e, "start_lba").unwrap_or(1);
            let reached = u(e, "sectors")
                .is_none_or(|n| start.saturating_add(n) >= old_total.min(1 << 32));
            if s(e, "type").as_deref() != Some("0xee") || start >= total || !(reached || lone) {
                continue;
            }
            let ep = under(&tp, &["protective_mbr", "entries", &i.to_string()]);
            let len = (total - start).min(u64::from(u32::MAX));
            self.put(e, &ep, "sectors", len);
            self.put(e, &ep, "size_bytes", len * self.sector);
            // Its CHS end too, but where both ends are past CHS's reach:
            // the source's bytes for it.
            let last = |n: u64| start.saturating_add(n.saturating_sub(1));
            let old_end = last(u(e, "sectors").unwrap_or(old_total.saturating_sub(start)));
            if !super::writetable::chs_still(old_end, last(len)) {
                self.put(e, &ep, "chs_end", Value::Null);
            }
        }
    }

    fn done(self, part: Option<PartFit>, moved: Vec<(u32, i64)>) -> Outcome {
        Outcome::Fitted(DiskFit {
            disk: self.t.disk.clone(),
            target: self.t.path.clone(),
            by: self.by,
            sector: self.sector,
            old_size: self.old_size,
            new_size: self.new_size,
            old_last: self.old_last,
            new_last: self.new_last,
            part,
            moved,
            fits: self.fits,
            notes: self.notes,
            edits: self.edits,
            unused_bytes: self.unused,
            stays: self.stays,
            lv: self.lv,
        })
    }

    /// What the largest partition holds, resized with it: a filesystem, a
    /// LUKS container with one inside, or LVM (item 8 of the design).
    /// Gives what it holds, as the report names it.
    fn resize_inside(&mut self, p: &P, old: u64, new: u64, pct: Option<u64>) -> Result<String, Why> {
        let at = under(&self.at, &["partitions", &p.i.to_string(), "content"]);
        let c = self
            .part_json(p)
            .get("content")
            .cloned()
            .unwrap_or(Value::Null);
        // LUKS: the header stays where it is, so the payload keeps its
        // offset and the plaintext device gains or loses the difference.
        if s(&c, "type").as_deref() != Some("crypto_LUKS") {
            return self.resize_content(&p.name, &c, &at, old, new, pct);
        }
        self.resize_luks(&p.name, &c, old, new, pct)
    }

    /// LUKS on DEV (a partition, or an LV for fill-lv), content C, resized
    /// from OLD to NEW bytes: the header kept where it is, the opened device
    /// and what's in it gaining or losing the difference.
    fn resize_luks(&mut self, dev: &str, c: &Value, old: u64, new: u64, pct: Option<u64>) -> Result<String, Why> {
        // A kept LUKS2 header (`luksHeaderRestore`) preserves its recorded
        // segment geometry: only `dynamic` segments can resize, and then
        // only to a size larger than the header and keyslots area.
        if crate::luksheader::kept(self.v, dev).is_some() {
            if c.at(&["segments", "0"])
                .and_then(|x| s(x, "size"))
                .as_deref()
                != Some("dynamic")
            {
                return Err(why(
                    "kept_luks_header",
                    format!(
                        "--fit-largest: {} keeps its LUKS2 header with a fixed segment size, so it cannot be resized",
                        dev
                    ),
                ));
            }
            let hdr_end = u(c, "header_size")
                .and_then(|h| h.checked_mul(2))
                .and_then(|h| h.checked_add(u(c, "keyslots_size")?));
            if hdr_end.is_some_and(|e| new <= e) {
                return Err(why(
                    "kept_luks_header",
                    format!(
                        "--fit-largest: {} would be smaller than its kept LUKS2 header and keyslots area",
                        dev
                    ),
                ));
            }
        }
        let off = u(c, "data_offset_bytes")
            .or_else(|| c.at(&["segments", "0"]).and_then(|x| u(x, "offset")))
            .ok_or_else(|| {
                why(
                    "other",
                    format!(
                        "--fit-largest: the dump doesn't give the LUKS payload offset on {}",
                        dev
                    ),
                )
            })?;
        let (i, dm) = self.crypt_dm(dev).ok_or_else(|| {
            why(
                "other",
                format!(
                    "--fit-largest: {} holds LUKS, and the dump doesn't say what was opened on it",
                    dev
                ),
            )
        })?;
        if old <= off || new <= off {
            return Err(why(
                "other",
                format!(
                    "--fit-largest: the LUKS payload on {} starts at {}, past the new size",
                    dev,
                    human(off)
                ),
            ));
        }
        let dp = path(&["storage", "dm_devices", &i.to_string()]);
        self.put(&dm, &dp, "size_bytes", new - off);
        self.put(&dm, &dp, "size", human(new - off));
        let dev = s(&dm, "name").unwrap_or_default();
        let c = dm.get("content").cloned().unwrap_or(Value::Null);
        let what = self.resize_content(
            &dev,
            &c,
            &under(&dp, &["content"]),
            old - off,
            new - off,
            pct,
        )?;
        Ok(format!("{what} on LUKS"))
    }

    /// The dm device a LUKS container on DEV was opened as: its index in the
    /// dump's `dm_devices` and its entry.
    fn crypt_dm(&self, dev: &str) -> Option<(usize, Value)> {
        let all = self
            .v
            .at(&["storage", "dm_devices"])
            .and_then(Value::as_array)?;
        all.iter()
            .position(|d| {
                d.at(&["dm", "target"]).and_then(Value::as_str) == Some("crypt")
                    && d.get("slaves")
                        .and_then(Value::as_array)
                        .is_some_and(|sl| sl.iter().any(|x| x.as_str() == Some(dev)))
            })
            .map(|i| (i, all[i].clone()))
    }

    /// A filesystem or a volume group on DEV, resized from OLD to NEW bytes.
    fn resize_content(
        &mut self,
        dev: &str,
        c: &Value,
        at: &[String],
        old: u64,
        new: u64,
        pct: Option<u64>,
    ) -> Result<String, Why> {
        let kind = s(c, "type").unwrap_or_default();
        match kind.as_str() {
            "LVM2_member" => self.resize_vg(dev, old, new, pct),
            k if FS_SIZED.contains(&k) || FS_FILLS.contains(&k) => {
                if k == "btrfs" && self.btrfs_devices(c) > 1 {
                    return Err(why(
                        "multi_device",
                        format!(
                            "--fit-largest: {dev} is one of {} devices of a btrfs filesystem",
                            self.btrfs_devices(c)
                        ),
                    ));
                }
                self.resize_fs(dev, c, at, old, new)?;
                Ok(kind)
            }
            "" => Err(why(
                "other",
                format!("--fit-largest: the dump says nothing is on {dev}"),
            )),
            "swap" => Err(why(
                "swap",
                format!(
                    "--fit-largest: {dev} holds swap, whose size load takes from the partition; it's never the one to resize"
                ),
            )),
            "linux_raid_member" => Err(why(
                "member",
                format!(
                    "--fit-largest: {dev} is an md array's member, and version 1 doesn't resize an array"
                ),
            )),
            "zfs_member" => Err(why(
                "member",
                format!(
                    "--fit-largest: {dev} is a ZFS pool's member, and version 1 doesn't resize a pool"
                ),
            )),
            k => Err(why(
                "fs_unsupported",
                format!(
                    "--fit-largest: {dev} holds {k}, which isn't one it resizes (ext2/3/4, XFS, btrfs on one device, f2fs, JFS, NILFS2, LUKS with one of those, or LVM)"
                ),
            )),
        }
    }

    /// How many devices the btrfs filesystem on this content has.
    fn btrfs_devices(&self, c: &Value) -> usize {
        let uuid = s(c, "uuid").unwrap_or_default();
        self.v
            .at(&["storage", "btrfs"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|f| s(f, "uuid").as_deref() == Some(uuid.as_str()))
            .and_then(|f| f.get("devices").and_then(Value::as_array).map(Vec::len))
            .unwrap_or(1)
    }

    /// Whether the format stage gives mkfs.xfs a log device of its own for
    /// the XFS on this content (`-l logdev=`): its log is external, and
    /// `storage.xfs_external_logs` names the device holding it.  Else
    /// mkfs.xfs makes the log in the data device, in group agcount/2.
    fn xfs_log_device(&self, c: &Value) -> bool {
        if c.get("log_internal").and_then(Value::as_bool) != Some(false) {
            return false;
        }
        let uuid = s(c, "uuid").unwrap_or_default();
        self.v
            .at(&["storage", "xfs_external_logs"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|l| s(l, "filesystem_uuid").as_deref() == Some(uuid.as_str()))
            .and_then(|l| s(l, "log_device"))
            .is_some()
    }

    /// A filesystem resized with the device under it: the source's own slack
    /// is kept, and one that filled its device fills it again.
    fn resize_fs(
        &mut self,
        dev: &str,
        c: &Value,
        at: &[String],
        old: u64,
        new: u64,
    ) -> Result<(), Why> {
        let kind = s(c, "type").unwrap_or_default();
        let fills = FS_FILLS.contains(&kind.as_str());
        // A btrfs with fewer devices here than it counts (seeds.rs): its
        // total_bytes is all of theirs, its device's its own.
        let own = c.get("device").and_then(|d| u(d, "total_bytes"));
        let size = u(c, "size_bytes")
            .or_else(|| Some(u(c, "blocks")? * u(c, "block_size")?))
            .or_else(|| own.filter(|_| kind == "btrfs"))
            .or_else(|| u(c, "total_bytes"))
            .unwrap_or(0);
        if size == 0 {
            return Err(why(
                "other",
                format!("--fit-largest: the dump doesn't give the size of the {kind} on {dev}"),
            ));
        }
        // Whatever room the source left between the filesystem and the
        // device stays: the filesystem loses or gains what the device did.
        // Growing, one that didn't fill its device keeps its size, unless
        // its mkfs takes no size and fills whatever it's given.
        let mut want = if new < old || fills || size == old {
            size.saturating_sub(old.saturating_sub(new)) + new.saturating_sub(old)
        } else {
            let note = format!("{dev}: the {kind} was {} in a {} device, so it keeps that size and the spare room grows", human(size), human(old));
            self.stays = Some(note.clone());
            self.notes.push(note);
            size
        };
        if want == 0 || want > new {
            return Err(why(
                "other",
                format!(
                    "--fit-largest: the {kind} on {dev} doesn't fit a device of {}",
                    human(new)
                ),
            ));
        }
        // Counts of 32 bits at most in the superblock (from_json holds them
        // to 64 PiB only); what follows multiplies them.
        let narrow: &[&str] = match kind.as_str() {
            "ext2" | "ext3" | "ext4" => &["blocks_per_group", "inodes_per_group", "inode_size", "inodes", "free_inodes", "reserved_gdt_blocks", "first_data_block"],
            "xfs" => &["ag_blocks", "log_blocks"],
            _ => &[],
        };
        let wide = narrow
            .iter()
            .find_map(|k| Some((k, u(c, k).filter(|&n| n > u64::from(u32::MAX))?)));
        if let Some((k, n)) = wide {
            return Err(why("other", format!("--fit-largest: the {kind} on {dev} has {k} {n} in the dump, more than any {kind} has")));
        }
        match kind.as_str() {
            "ext2" | "ext3" | "ext4" | "f2fs" => {
                let bs = u(c, "block_size").filter(|&b| b > 0).ok_or_else(|| why("other", format!("--fit-largest: the dump doesn't give the block size of the {kind} on {dev}")))?;
                let mut blocks = want / bs;
                // What stops it short of the device, where something does.
                let mut most = None;
                if kind == "f2fs" && blocks > F2FS_MOST / bs {
                    blocks = F2FS_MOST / bs;
                    most = Some("mkfs.f2fs makes".to_string());
                }
                if kind != "f2fs" && u(c, "blocks") != Some(blocks) {
                    // As resize2fs would leave it: the same blocks and inodes
                    // a group, so the inodes go with the groups.  Kept, the
                    // source's inode count may not fit fewer groups, and
                    // mke2fs would cut blocks per group to make room.
                    if let Some(e) = ext_resized(c, blocks).map_err(|e| {
                        why("other", format!("--fit-largest: the {kind} on {dev} {e}"))
                    })? {
                        blocks = e.blocks;
                        most = e.stopped.map(ext_stop);
                        if let (Some(old), Some(free)) = (u(c, "inodes"), u(c, "free_inodes")) {
                            let used = old.saturating_sub(free);
                            if e.inodes != old && used.saturating_add(used.saturating_mul(SPARE_PCT) / 100) > e.inodes {
                                return Err(why(
                                    "inodes",
                                    format!(
                                        "--fit-largest: the {kind} on {dev} has {used} inodes in use, and in {} groups it would have {}, less than those and {SPARE_PCT}% to spare",
                                        e.groups, e.inodes
                                    ),
                                ));
                            }
                            if e.inodes != old {
                                self.notes.push(format!("{dev}: the {kind} keeps {} inodes a group: {} groups, {} inodes (was {old})", e.ipg, e.groups, e.inodes));
                            }
                        }
                        self.put(c, at, "inodes", e.inodes);
                        if let Some(r) = e.reserved_gdt_blocks {
                            self.put(c, at, "reserved_gdt_blocks", r);
                        }
                        if let Some(r) = e.reserved_blocks {
                            self.put(c, at, "reserved_blocks", r);
                        }
                    } else if new > old {
                        let (n, why) = ext_made(c, blocks);
                        if !why.is_empty() && n >= size / bs {
                            blocks = n;
                            most = Some(ext_stop(why));
                        }
                    }
                }
                want = blocks * bs;
                if let Some(most) = most {
                    let does = if want > size { "stops at" } else { "keeps its" };
                    let note = format!(
                        "{dev}: the {kind} {does} {}, the most {most}: {} of {dev} stays unused",
                        human(want),
                        human(new - want)
                    );
                    if want <= size {
                        self.stays = Some(note.clone());
                    }
                    self.notes.push(note);
                }
                self.put(c, at, "blocks", blocks);
            }
            "xfs" => {
                let bs = u(c, "block_size").filter(|&b| b > 0).ok_or_else(|| why("other", format!("--fit-largest: the dump doesn't give the block size of the XFS on {dev}")))?;
                let mut blocks = want / bs;
                if let Some(ag) = u(c, "ag_blocks").filter(|&a| a > 0) {
                    // mkfs.xfs refuses an allocation group size bigger than
                    // the whole data area, and leaves out a last group that
                    // would be a stub.
                    if ag > blocks {
                        return Err(why(
                            "xfs_ag",
                            format!(
                                "--fit-largest: the XFS on {dev} has allocation groups of {}, and {} is all that would be left for one",
                                human(ag * bs),
                                human(blocks * bs)
                            ),
                        ));
                    }
                    // The least a last group may be and still be made: the
                    // minimum, and the log too where that group is the one
                    // mkfs.xfs puts it in (group agcount/2, which is the
                    // last of two).
                    let least = (XFS_AG_MIN_BYTES / bs).max(1);
                    let least = if blocks.div_ceil(ag) == 2 {
                        least + u(c, "log_blocks").unwrap_or(0)
                    } else {
                        least
                    };
                    let rem = blocks % ag;
                    // One group: mkfs.xfs refuses it ("at least 2 superblocks")
                    // but under fstests' variables, under which `mkfs_xfs`
                    // runs it for any XFS of one group, a source's own.  One
                    // that --fit-largest leaves of several would lose the
                    // second superblock the source has, so it is made only
                    // where the variables are there for its size or its log
                    // alone (under 300 MiB, a log under 64 MiB, internal or
                    // not): whether they are, for an XFS of BLOCKS.
                    let bytes = |k: &str| u(c, k).map(|n| n * bs);
                    let env = |blocks: u64| {
                        blocks * bs < crate::load::commands::XFS_FS_MIN
                            || bytes("log_blocks")
                                .is_some_and(|l| l < crate::load::commands::XFS_LOG_MIN)
                    };
                    let source_groups = u(c, "ag_count")
                        .or_else(|| u(c, "blocks").map(|b| b.div_ceil(ag)))
                        .unwrap_or(0);
                    // The log is in the data device unless mkfs.xfs is given
                    // one of its own.
                    let log_in_data = !self.xfs_log_device(c);
                    let su = u(c, "stripe_unit").filter(|&s| s > 0).unwrap_or(1);
                    let min = (XFS_AG_MIN_BYTES / bs).max(1);
                    let mut ag = ag;
                    if (blocks > ag && rem != 0 && rem < least)
                        || (blocks == ag && source_groups > 1)
                    {
                        // That leaves one group (a stub left out, or the
                        // size one group exactly).  Where fstests'
                        // variables don't apply, the whole size is kept as
                        // two groups of about half each (a whole number of
                        // stripe units), the last still holding the log
                        // where it is in the data device; where they do,
                        // the one group is made as before.
                        let env = env(blocks - rem);
                        let half = blocks.div_ceil(2).div_ceil(su) * su;
                        // The last of two groups holds the log (group
                        // agcount/2) where it is in the data device.
                        let last = min + u(c, "log_blocks").filter(|_| log_in_data).unwrap_or(0);
                        if blocks - rem == ag
                            && !env
                            && half >= min
                            && half < blocks
                            && blocks - half >= last
                        {
                            self.notes.push(format!(
                                "{dev}: the XFS's allocation groups are made {} each (the source's are {}), so that its {} is two groups: one alone mkfs.xfs refuses",
                                human(half * bs),
                                human(ag * bs),
                                human(blocks * bs)
                            ));
                            ag = half;
                            self.put(c, at, "ag_blocks", ag);
                        } else {
                            blocks -= rem;
                        }
                    }
                    // Still one group where the source had more (two halves
                    // can't hold the log, or, with the log on a device of
                    // its own, can't be made in whole stripe units), and
                    // fstests' variables aren't there for its size or log:
                    // refused, not made with one superblock behind them.
                    if blocks.div_ceil(ag) == 1 && source_groups > 1 && !env(blocks) {
                        let log = bytes("log_blocks")
                            .filter(|_| log_in_data)
                            .map(|l| format!(" with an internal log of {}", human(l)))
                            .unwrap_or_default();
                        let halves = if log_in_data {
                            "as two groups the last couldn't hold the log".to_string()
                        } else {
                            format!(
                                "as two groups in whole stripe units of {} the last would be under {}",
                                human(su * bs),
                                human(min * bs)
                            )
                        };
                        return Err(why(
                            "xfs_ag",
                            format!(
                                "--fit-largest: the XFS on {dev} would be one allocation group of {}{log}, which mkfs.xfs refuses (\"at least 2 superblocks\"), and {halves}",
                                human(blocks * bs)
                            ),
                        ));
                    }
                    self.put(c, at, "ag_count", blocks.div_ceil(ag));
                }
                want = blocks * bs;
                self.put(c, at, "blocks", blocks);
            }
            _ => {}
        }
        self.put(c, at, "size_bytes", want);
        self.put(c, at, "total_bytes", want);
        if want < size {
            let shrink = size - want;
            self.data_fits(dev, &kind, c, size, shrink)?;
            if let (Some(bs), Some(free)) = (u(c, "block_size"), u(c, "free_blocks")) {
                if bs == 0 {
                    return Err(why(
                        "other",
                        format!("--fit-largest: the dump gives the {kind} on {dev} blocks of 0 bytes"),
                    ));
                }
                self.put(
                    c,
                    at,
                    "free_blocks",
                    free.saturating_sub(shrink.div_ceil(bs)),
                );
            }
        }
        Ok(())
    }

    /// Whether what the dump says is on a filesystem still fits once it has
    /// shrunk, with room to spare.
    fn data_fits(
        &mut self,
        dev: &str,
        kind: &str,
        c: &Value,
        size: u64,
        shrink: u64,
    ) -> Result<(), Why> {
        // DECISION(fit-spare-room): shrinking onto a smaller disk must leave 1 GiB or 5 % of the
        // used space free, the larger. Alternative: 10 % and 2 GiB, as rescue-screens.md proposes.
        // Default, not asked.
        let Some((used, free)) = self.usage(dev, c) else {
            let text = format!(
                "--fit-largest: {dev} ({kind}) would shrink by {}, and the dump doesn't say how much of it is used, so there's no telling the data would still fit",
                human(shrink)
            );
            return Err(Why::coded(ProblemCode::DataUnknown, text).with("dev", dev));
        };
        // (A mount's numbers aren't held to a device's: layout.rs.)
        let need = shrink.saturating_add(SPARE_BYTES.max(used.saturating_mul(SPARE_PCT) / 100));
        self.fits.push(DataFit {
            dev: dev.to_string(),
            kind: kind.to_string(),
            size,
            shrink,
            used,
            free,
            need,
        });
        if free < need && self.strict != Strict::No {
            let fs = self.btrfs_measured(c);
            let text = if let Some(fs) = fs {
                match self.btrfs_wont_fit(dev, c, fs, size - shrink, shrink) {
                    Some(text) => text,
                    None => return Ok(()),
                }
            } else {
                format!(
                    "--fit-largest: {dev} ({kind}) holds {} of {} and would shrink by {}; that leaves less than the {} free it needs (the shrink and {} to spare)",
                    human(used),
                    human(size),
                    human(shrink),
                    human(need),
                    human(need - shrink)
                )
            };
            // needed_bytes: the least the filesystem may shrink to, by
            // this same test (its size less what's free, and the margin);
            // most_bytes: what it would get on this disk, its size less
            // the shrink.  The test is needed_bytes <= most_bytes.
            let w = Why::coded(ProblemCode::DataWontFit, text)
                .with("dev", dev)
                .with("mount", mount_of(self.v, dev))
                .with("used_bytes", used)
                .with("margin_bytes", need - shrink)
                .with("needed_bytes", size.saturating_sub(free) + (need - shrink))
                .with("most_bytes", size - shrink);
            return Err(match fs {
                Some(fs) => w.with("fstype", "btrfs").with("id", s(fs, "uuid")),
                None => w,
            });
        }
        Ok(())
    }

    /// Why the btrfs FS of content C on DEV, which the dump measured, can't shrink by
    /// SHRINK to MOST bytes, in the space check's words (load/space.rs).  That check
    /// asks the backup too, and refuses or warns: refused here is only what
    /// mkfs.btrfs can't make so small, and, for the size verdicts, for which no
    /// backup is asked, a live system that can't fit by the dump.
    fn btrfs_wont_fit(
        &self,
        dev: &str,
        c: &Value,
        fs: &Value,
        most: u64,
        shrink: u64,
    ) -> Option<String> {
        use super::space;
        let least = super::seeds::LEAST;
        let (what, need, how) = if most < least {
            ("Any btrfs", least, "")
        } else {
            let sure = fs.at(&["space", "live_sure_bytes"]).and_then(Value::as_u64)?;
            if self.strict != Strict::Yes || sure <= most || space::may_compress(self.v, fs, c) {
                return None;
            }
            ("The live system", sure, "; no compression on the new disk")
        };
        let (needs, holds) = space::figures(need, most);
        Some(format!(
            "{what} needs at least {needs}, but this disk can hold only {holds}. {} Details: btrfs {}; --fit-largest makes {dev} smaller by {}{how}.",
            space::BIGGER_DISK,
            s(fs, "uuid").unwrap_or_default(),
            human(shrink)
        ))
    }

    /// The btrfs of content C, where the dump measured the live system.
    fn btrfs_measured(&self, c: &Value) -> Option<&'a Value> {
        let uuid = s(c, "uuid").filter(|_| s(c, "type").as_deref() == Some("btrfs"))?;
        let all = self.v.at(&["storage", "btrfs"])?.as_array()?;
        let fs = all.iter().find(|f| s(f, "uuid").as_deref() == Some(&uuid))?;
        fs.at(&["space", "live_bytes"])?.as_u64().map(|_| fs)
    }

    /// What a filesystem holds and what it has free: a mount the dump
    /// recorded, but for a hidden one, else the superblock's own free blocks.
    fn usage(&self, dev: &str, c: &Value) -> Option<(u64, u64)> {
        for (m, hidden) in mounts(self.v) {
            if !hidden && s(m, "device").as_deref() == Some(dev) {
                if let (Some(size), Some(used)) = (u(m, "size_bytes"), u(m, "used_bytes")) {
                    let restored = self.btrfs_restored(c).unwrap_or(used);
                    let used = used.min(restored);
                    return Some((used, size.saturating_sub(used)));
                }
            }
        }
        let (free, bs, blocks) = (u(c, "free_blocks")?, u(c, "block_size")?, u(c, "blocks")?);
        Some(((blocks.saturating_sub(free)) * bs, free * bs))
    }

    /// The most that the live system on the btrfs of content C takes, uncompressed,
    /// with both copies of the metadata, where the dump measured it.  The snapshots
    /// come after it, and are left out if there is no room.
    fn btrfs_restored(&self, c: &Value) -> Option<u64> {
        let space = self.btrfs_measured(c)?.get("space")?;
        u(space, "live_bytes")?.checked_add(u(space, "metadata_bytes")?.checked_mul(2)?)
    }
}

// ---- LVM ----------------------------------------------------------------

/// A run of physical extents.
type Run = (u64, u64);

/// The extents of RUNS that are below X.
fn below(runs: &[Run], x: u64) -> u64 {
    runs.iter().map(|&(s, n)| n.min(x.saturating_sub(s))).sum()
}

/// What's left of [0, COUNT) once the used runs are taken out.
fn free_runs(count: u64, used: &mut Vec<Run>) -> Result<Vec<Run>, Why> {
    used.sort();
    let mut out = Vec::new();
    let mut at = 0;
    for &(s, n) in used.iter() {
        if s < at {
            return Err(why(
                "other",
                "--fit-largest: the volume group's extents overlap in the dump".into(),
            ));
        }
        if s > at {
            out.push((at, s - at));
        }
        at = s + n;
    }
    if at > count {
        return Err(why(
            "other",
            "--fit-largest: the volume group uses more extents than its physical volume has".into(),
        ));
    }
    if at < count {
        out.push((at, count - at));
    }
    Ok(out)
}

/// N extents of FREE, taken from the highest ones down.
fn take_from_top(free: &[Run], n: u64) -> Vec<Run> {
    let mut left = n;
    let mut out = Vec::new();
    for &(s, len) in free.iter().rev() {
        if left == 0 {
            break;
        }
        let take = left.min(len);
        out.push((s + len - take, take));
        left -= take;
    }
    out.sort();
    out
}

/// A logical volume as the fit reads it.
struct Lv {
    i: usize,
    name: String,
    /// (segment index, start extent, extent count, first physical extent,
    /// stripe count)
    segs: Vec<(usize, u64, u64, u64, u64)>,
    extents: u64,
    linear: bool,
}

impl One<'_> {
    /// LVM on the largest partition, or inside its LUKS: the physical volume
    /// grows or shrinks with it, free extents go first, and the largest
    /// logical volume gives up the rest.
    fn resize_vg(&mut self, dev: &str, old: u64, new: u64, pct: Option<u64>) -> Result<String, Why> {
        let vgs = self
            .v
            .at(&["storage", "lvm", "volume_groups"])
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let Some(vi) = vgs.iter().position(|g| {
            g.get("physical_volumes")
                .and_then(Value::as_array)
                .is_some_and(|pvs| pvs.iter().any(|p| s(p, "device").as_deref() == Some(dev)))
        }) else {
            return Err(why(
                "other",
                format!(
                    "--fit-largest: {dev} is an LVM physical volume, and the dump has no volume group on it"
                ),
            ));
        };
        let vg = vgs[vi].clone();
        let name = s(&vg, "name").unwrap_or_default();
        // No sum or product of the group's extents below is past a u64 then.
        if let Some(w) = super::sizes::vg_impossible(&vg) {
            return Err(why(
                "other",
                format!("--fit-largest: the volume group {name}: {w}"),
            ));
        }
        let pvs = vg
            .get("physical_volumes")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if pvs.len() != 1 {
            return Err(why(
                "multi_device",
                format!(
                    "--fit-largest: the volume group {name} has {} physical volumes, and version 1 fits one on its own",
                    pvs.len()
                ),
            ));
        }
        let pv = pvs[0].clone();
        let pv_name = s(&pv, "name").unwrap_or_default();
        let extent = u(&vg, "extent_size_bytes")
            .filter(|&e| e > 0)
            .ok_or_else(|| {
                why(
                    "other",
                    format!("--fit-largest: the volume group {name} has no extent size"),
                )
            })?;
        let pe_start = u(&pv, "pe_start_bytes").ok_or_else(|| {
            why(
                "other",
                format!("--fit-largest: the physical volume {pv_name} has no pe_start"),
            )
        })?;
        let old_count = u(&pv, "pe_count").ok_or_else(|| {
            why(
                "other",
                format!("--fit-largest: the physical volume {pv_name} has no extent count"),
            )
        })?;
        if new <= pe_start {
            return Err(why(
                "other",
                format!(
                    "--fit-largest: the physical volume {pv_name} starts its extents at {}, past the new size",
                    human(pe_start)
                ),
            ));
        }
        let new_count = (new - pe_start) / extent;
        let vp = path(&["storage", "lvm", "volume_groups", &vi.to_string()]);
        let pp = under(&vp, &["physical_volumes", "0"]);
        self.put(&pv, &pp, "dev_size_bytes", new / 512 * 512);
        // A bigger physical volume holds more extents, which stay free in
        // the group.  A smaller one keeps the extents it has where the room
        // past its last one covers what the disk lost: the group goes on as
        // it is, since the fit never adds free extents to a shrinking disk.
        if new >= old {
            self.put(&pv, &pp, "pe_count", new_count);
            // fill-lv: one logical volume takes them all, its filesystem
            // with it; never the pool, never free extents.
            if self.by.grows_lv() {
                if new_count <= old_count {
                    return Err(why(
                        "other",
                        format!(
                            "{}: {pv_name} gains less than the {} an extent takes, so no logical volume can grow; {} grows the partition alone",
                            self.by.flag(&self.t.disk),
                            human(extent),
                            By::Fill.flag(&self.t.disk)
                        ),
                    ));
                }
                let note = self.grow_lv(vi, &vg, &vp, &pv_name, old_count, new_count - old_count, extent)?;
                self.notes.push(note);
                return Ok(format!("LVM ({name})"));
            }
            // A thin pool takes the new room (docs/design/qubes.md, Gate 2
            // point 4): lvcreate makes it anew, at the fitted size.
            if new_count > old_count {
                if let Some(note) = self.grow_pool(&vg, &vp, new_count - old_count, extent) {
                    self.stays = Some(note.clone());
                    self.notes.push(note);
                    return Ok(format!("LVM ({name})"));
                }
            }
            let note = if new_count > old_count {
                format!(
                    "the volume group {name} grows by {} ({} extents), which stay free in it: no logical volume changes",
                    human((new_count - old_count) * extent),
                    new_count - old_count
                )
            } else {
                format!("the volume group {name} doesn't change: {pv_name} gained less than the {} an extent takes", human(extent))
            };
            // No logical volume grows: what is mounted keeps its size.
            if new > old {
                self.stays = Some(note.clone());
            }
            self.notes.push(note);
            return Ok(format!("LVM ({name})"));
        }
        if new_count >= old_count {
            self.notes.push(format!(
                "the volume group {name} keeps its {old_count} extents: {pv_name} had room past them for the {} the disk lost",
                human(old - new)
            ));
            return Ok(format!("LVM ({name})"));
        }
        self.put(&pv, &pp, "pe_count", new_count);

        let lvs = self.read_lvs(&vg, &pv_name)?;
        let mut used: Vec<Run> = lvs
            .iter()
            .flat_map(|l| l.segs.iter().map(|&(_, _, n, pe, st)| (pe, n / st.max(1))))
            .collect();
        let free = free_runs(old_count, &mut used)?;
        let freed: u64 = free.iter().map(|&(_, n)| n).sum();
        let want = old_count - new_count;

        // Free extents first; the largest logical volume gives up the rest.
        let mut shrunk: Option<(usize, u64)> = None;
        if want > freed {
            let need = want - freed;
            let big = self.largest_lv(&lvs, &name)?;
            // --fit SRC=fill has no percentage: the data decides.
            if let Some(pct) = pct.filter(|&p| (need * extent) * 100 > p * (lvs[big].extents * extent)) {
                let text = format!(
                    "--fit-largest {pct}%: {name}/{} would have to shrink by {} of its {}, more than {pct}%",
                    lvs[big].name,
                    human(need * extent),
                    human(lvs[big].extents * extent)
                );
                return Err(Why::coded(ProblemCode::FitOverPct, text)
                    .with("needed_pct", (need * 100).div_ceil(lvs[big].extents))
                    .with("given_pct", pct));
            }
            if need >= lvs[big].extents {
                return Err(why(
                    "other",
                    format!(
                        "--fit-largest: {name}/{} is only {}, and {} has to go",
                        lvs[big].name,
                        human(lvs[big].extents * extent),
                        human(need * extent)
                    ),
                ));
            }
            self.pool_shrink_ok(&name, &lvs[big].name, lvs[big].extents, need, extent)?;
            shrunk = Some((big, need));
        }
        // The extents to drop: every free one, or the highest free ones.
        let mut gone: Vec<Run> = free;
        if let Some((big, need)) = shrunk {
            let mut left = need;
            let mut segs = lvs[big].segs.clone();
            segs.sort_by_key(|&(_, start, _, _, _)| std::cmp::Reverse(start));
            for &(_, _, n, pe, _) in &segs {
                let take = left.min(n);
                if take > 0 {
                    gone.push((pe + n - take, take));
                    left -= take;
                }
            }
            gone.sort();
        } else {
            gone = take_from_top(&gone, want);
        }

        self.rewrite_lvs(&vp, &vg, &lvs, &gone, shrunk, extent)?;
        let dropped: u64 = gone.iter().map(|&(_, n)| n).sum();
        self.notes.push(format!(
            "the volume group {name} loses {} ({dropped} extents), {}",
            human(dropped * extent),
            match shrunk {
                None => "all of them free".to_string(),
                Some((i, n)) => format!("{n} of them from the end of {name}/{}", lvs[i].name),
            }
        ));
        Ok(format!("LVM ({name})"))
    }

    /// The volume group's logical volumes, with the extents each holds on
    /// this physical volume.
    fn read_lvs(&self, vg: &Value, pv: &str) -> Result<Vec<Lv>, Why> {
        let mut out = Vec::new();
        for (i, lv) in vg
            .get("logical_volumes")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .iter()
            .enumerate()
        {
            let name = s(lv, "name").unwrap_or_default();
            let mut segs = Vec::new();
            let mut linear = true;
            for (j, seg) in lv
                .get("segments")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
                .iter()
                .enumerate()
            {
                let ty = s(seg, "type").unwrap_or_default();
                // A thin pool and its thin LVs hold no extents of their own
                // (the pool's data and metadata LVs do).
                if ty == "thin" || ty == "thin-pool" {
                    continue;
                }
                if ty != "striped" {
                    return Err(why(
                        "other",
                        format!(
                            "--fit-largest: the logical volume {name} has a {ty} segment, and version 1 fits linear ones"
                        ),
                    ));
                }
                let stripes = seg
                    .get("stripes")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let count = u(seg, "stripe_count").unwrap_or(1).max(1);
                if count != 1 {
                    linear = false;
                }
                let (Some(start), Some(n)) = (u(seg, "start_extent"), u(seg, "extent_count"))
                else {
                    return Err(why(
                        "other",
                        format!(
                            "--fit-largest: a segment of the logical volume {name} has no extents"
                        ),
                    ));
                };
                for k in 0..count as usize {
                    let on = stripes
                        .get(2 * k)
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let at = stripes.get(2 * k + 1).and_then(Value::as_u64);
                    let Some(at) = at else {
                        return Err(why(
                            "other",
                            format!(
                                "--fit-largest: a segment of the logical volume {name} doesn't say where it is"
                            ),
                        ));
                    };
                    if on != pv {
                        return Err(why(
                            "other",
                            format!(
                                "--fit-largest: the logical volume {name} is on {on}, not on {pv}"
                            ),
                        ));
                    }
                    segs.push((j, start, n, at, count));
                }
            }
            let extents = segs.iter().map(|&(_, _, n, _, st)| n / st.max(1)).sum();
            out.push(Lv {
                i,
                name,
                segs,
                extents,
                linear,
            });
        }
        Ok(out)
    }

    /// The one logical volume to shrink: the largest, linear, with a
    /// filesystem the fit can resize.
    fn largest_lv(&self, lvs: &[Lv], vg: &str) -> Result<usize, Why> {
        // A pool's metadata and spare never shrink; its data LV stands for
        // the pool (pool_shrink checks it against the data in use).
        let mut by_size: Vec<&Lv> = lvs
            .iter()
            .filter(|l| {
                l.extents > 0 && !l.name.ends_with("_tmeta") && !l.name.ends_with("_pmspare")
            })
            .collect();
        by_size.sort_by(|a, b| b.extents.cmp(&a.extents).then(a.name.cmp(&b.name)));
        let Some(big) = by_size.first() else {
            return Err(why(
                "no_partition",
                format!("--fit-largest: the volume group {vg} has no logical volume to shrink"),
            ));
        };
        if by_size.iter().filter(|l| l.extents == big.extents).count() > 1 {
            let tied: Vec<&str> = by_size
                .iter()
                .filter(|l| l.extents == big.extents)
                .map(|l| l.name.as_str())
                .collect();
            return Err(why(
                "tied",
                format!(
                    "--fit-largest: {} are the same size, so there's no one largest logical volume in {vg}",
                    tied.join(" and ")
                ),
            ));
        }
        if !big.linear {
            return Err(why(
                "other",
                format!(
                    "--fit-largest: {vg}/{} is striped, and version 1 shrinks a linear one",
                    big.name
                ),
            ));
        }
        if self.pool_of_data(vg, &big.name).is_some() {
            return Ok(big.i);
        }
        let Some((_, c)) = self.lv_device(vg, &big.name) else {
            return Err(why(
                "other",
                format!(
                    "--fit-largest: the dump doesn't say what's on {vg}/{}",
                    big.name
                ),
            ));
        };
        // Its image (load/rawvol.rs) is as big as the source's LV.
        if self.is_raw_lv(vg, &big.name) {
            return Err(why(
                "fs_unsupported",
                format!(
                    "--fit-largest: the largest logical volume {vg}/{} is a raw volume, which comes back byte for byte at its own size",
                    big.name
                ),
            ));
        }
        let kind = s(&c, "type").unwrap_or_default();
        if kind == "swap" {
            return Err(why(
                "swap",
                format!(
                    "--fit-largest: the largest logical volume {vg}/{} is swap, which the fit never shrinks",
                    big.name
                ),
            ));
        }
        if !FS_SIZED.contains(&kind.as_str()) && !FS_FILLS.contains(&kind.as_str()) {
            return Err(why(
                "fs_unsupported",
                format!(
                    "--fit-largest: {vg}/{} holds {}, which isn't one the fit resizes",
                    big.name,
                    if kind.is_empty() {
                        "nothing the dump knows"
                    } else {
                        &kind
                    }
                ),
            ));
        }
        if kind == "btrfs" && self.btrfs_devices(&c) > 1 {
            return Err(why(
                "multi_device",
                format!(
                    "--fit-largest: {vg}/{} holds one of {} devices of a btrfs filesystem",
                    big.name,
                    self.btrfs_devices(&c)
                ),
            ));
        }
        Ok(big.i)
    }

    /// A logical volume's device-mapper entry in the dump: its index and
    /// what's on it.
    fn lv_device(&self, vg: &str, lv: &str) -> Option<(usize, Value)> {
        let all = self
            .v
            .at(&["storage", "dm_devices"])
            .and_then(Value::as_array)?;
        let i = all.iter().position(|d| {
            d.at(&["dm", "vg"]).and_then(Value::as_str) == Some(vg)
                && d.at(&["dm", "lv"]).and_then(Value::as_str) == Some(lv)
        })?;
        Some((i, all[i].get("content").cloned().unwrap_or(Value::Null)))
    }

    /// Whether the dump took LV VG/LV as a raw volume.
    fn is_raw_lv(&self, vg: &str, lv: &str) -> bool {
        self.v
            .at(&["storage", "dm_devices"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .any(|d| {
                d.at(&["dm", "vg"]).and_then(Value::as_str) == Some(vg)
                    && d.at(&["dm", "lv"]).and_then(Value::as_str) == Some(lv)
                    && d.get("raw_volume").is_some_and(|r| !r.is_null())
            })
    }

    /// The index (in its group's `logical_volumes`) of the thin pool whose
    /// data LV is DATA, if it is one.
    fn pool_of_data(&self, vg: &str, data: &str) -> Option<usize> {
        let g = self
            .v
            .at(&["storage", "lvm", "volume_groups"])
            .and_then(Value::as_array)?
            .iter()
            .find(|g| s(g, "name").as_deref() == Some(vg))?;
        g.get("logical_volumes")
            .and_then(Value::as_array)?
            .iter()
            .position(|l| {
                l.at(&["segments", "0", "type"]).and_then(Value::as_str) == Some("thin-pool")
                    && l.at(&["segments", "0", "pool"]).and_then(Value::as_str) == Some(data)
            })
    }

    /// A thin pool may give up NEED of its data LV's EXTENTS only down to
    /// the data its source had in use (the dump's `data_used_bytes`), never
    /// below; a dump that doesn't say is refused.
    fn pool_shrink_ok(
        &self,
        vg: &str,
        data: &str,
        extents: u64,
        need: u64,
        extent: u64,
    ) -> Result<(), Why> {
        let Some(pi) = self.pool_of_data(vg, data) else {
            return Ok(());
        };
        let pool = self
            .v
            .at(&["storage", "lvm", "volume_groups"])
            .and_then(Value::as_array)
            .and_then(|a| a.iter().find(|g| s(g, "name").as_deref() == Some(vg)))
            .and_then(|g| g.at(&["logical_volumes", &pi.to_string()]))
            .cloned()
            .unwrap_or(Value::Null);
        let pn = s(&pool, "name").unwrap_or_default();
        let Some(used) = u(&pool, "data_used_bytes") else {
            let text = format!(
                "--fit-largest: thin pool {vg}/{pn} would have to shrink, and the dump doesn't say how much of its data was in use (no data_used_bytes), so it can't tell whether it fits"
            );
            return Err(
                Why::coded(ProblemCode::DataUnknown, text).with("dev", format!("{vg}/{pn}"))
            );
        };
        let left = (extents - need) * extent;
        if left < used {
            let text = format!(
                "--fit-largest: thin pool {vg}/{pn} would shrink to {}, below the {} of data its source had in use",
                human(left),
                human(used)
            );
            // The same figures as a filesystem's: a pool may shrink to the
            // data in use and no further, with no margin, so that is the
            // least it may shrink to; it has no mount.
            return Err(Why::coded(ProblemCode::DataWontFit, text)
                .with("dev", format!("{vg}/{pn}"))
                .with("mount", Value::Null)
                .with("used_bytes", used)
                .with("margin_bytes", 0u64)
                .with("needed_bytes", used)
                .with("most_bytes", left));
        }
        Ok(())
    }

    /// The VG grew by GAIN extents: its largest thin pool (by data) takes
    /// them, its data LV's last segment and the pool both GAIN longer.
    /// None when the group has no thin pool, or the dump doesn't give the
    /// extents it would grow (the room stays free in the group then).
    fn grow_pool(&mut self, vg: &Value, vp: &[String], gain: u64, extent: u64) -> Option<String> {
        let name = s(vg, "name").unwrap_or_default();
        let lvs = vg
            .get("logical_volumes")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let (pi, pool) = lvs
            .iter()
            .enumerate()
            .filter(|(_, l)| {
                l.at(&["segments", "0", "type"]).and_then(Value::as_str) == Some("thin-pool")
            })
            .max_by_key(|(_, l)| {
                (
                    u(l, "size_bytes").unwrap_or(0),
                    std::cmp::Reverse(s(l, "name").unwrap_or_default()),
                )
            })?;
        let data = pool
            .at(&["segments", "0", "pool"])
            .and_then(Value::as_str)?
            .to_string();
        let di = lvs
            .iter()
            .position(|l| s(l, "name").as_deref() == Some(data.as_str()))?;
        let dsegs = lvs[di]
            .get("segments")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let last = dsegs.len().checked_sub(1)?;
        let dp = under(vp, &["logical_volumes", &di.to_string()]);
        let pp = under(vp, &["logical_volumes", &pi.to_string()]);
        // Its size now, from its extents where the dump leaves it unknown
        // (probe/lvm.rs `vg_summary`'s null); neither known, it isn't grown.
        let had = u(&lvs[di], "size_bytes").or_else(|| {
            let of: Option<Vec<u64>> = dsegs.iter().map(|g| u(g, "extent_count")).collect();
            of?.iter().sum::<u64>().checked_mul(extent)
        })?;
        let n = u(&dsegs[last], "extent_count")?;
        let pseg = pool.at(&["segments", "0"]).cloned().unwrap_or(Value::Null);
        let pn = u(&pseg, "extent_count")?;
        let total = had.checked_add(gain.checked_mul(extent)?)?;
        self.put(
            &dsegs[last],
            &under(&dp, &["segments", &last.to_string()]),
            "extent_count",
            n + gain,
        );
        self.put(&lvs[di], &dp, "size_bytes", total);
        self.put(
            &pseg,
            &under(&pp, &["segments", "0"]),
            "extent_count",
            pn + gain,
        );
        self.put(pool, &pp, "size_bytes", total);
        Some(format!(
            "the volume group {name} grows by {} ({gain} extents), all of it to thin pool {name}/{}, whose data is made {} (its metadata as on the source)",
            human(gain * extent),
            s(pool, "name").unwrap_or_default(),
            human(total)
        ))
    }

    /// Every logical volume's segments once GONE's extents are dropped and
    /// the ones above them renumbered down.
    fn rewrite_lvs(
        &mut self,
        vp: &[String],
        vg: &Value,
        lvs: &[Lv],
        gone: &[Run],
        shrunk: Option<(usize, u64)>,
        extent: u64,
    ) -> Result<(), Why> {
        let name = s(vg, "name").unwrap_or_default();
        let all = vg
            .get("logical_volumes")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for lv in lvs {
            let lp = under(vp, &["logical_volumes", &lv.i.to_string()]);
            let mut segs = all[lv.i]
                .get("segments")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            // This volume's own shrink comes off its last logical extents.
            let mut left = shrunk.filter(|&(i, _)| i == lv.i).map_or(0, |(_, n)| n);
            if left > 0 {
                let mut order: Vec<usize> = (0..segs.len()).collect();
                order.sort_by_key(|&j| std::cmp::Reverse(u(&segs[j], "start_extent").unwrap_or(0)));
                for j in order {
                    let n = u(&segs[j], "extent_count").unwrap_or(0);
                    let take = left.min(n);
                    left -= take;
                    if let Value::Obj(kv) = &mut segs[j] {
                        if let Some(slot) = kv.iter_mut().find(|(k, _)| k == "extent_count") {
                            slot.1 = Value::UInt(n - take);
                        }
                    }
                }
                segs.retain(|x| u(x, "extent_count").unwrap_or(0) > 0);
            }
            // Compaction: an extent moves down by what was dropped below it.
            for seg in &mut segs {
                let stripes = seg
                    .get("stripes")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let mut new = stripes.clone();
                for k in (1..stripes.len()).step_by(2) {
                    let at = stripes[k].as_u64().unwrap_or(0);
                    new[k] = Value::UInt(at - below(gone, at));
                }
                if let Value::Obj(kv) = seg {
                    if let Some(slot) = kv.iter_mut().find(|(k, _)| k == "stripes") {
                        slot.1 = Value::Arr(new);
                    }
                }
            }
            // A segment's extent_count is the volume's own extents, however
            // many stripes share them out, so it's the total read_lvs
            // arrived at: a volume nothing took from comes to the same
            // number again and is left alone.
            let extents: u64 = segs.iter().map(|x| u(x, "extent_count").unwrap_or(0)).sum();
            let was = all[lv.i]
                .get("segments")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            if segs != was {
                if !lv.linear {
                    return Err(why(
                        "other",
                        format!(
                            "--fit-largest: {name}/{} is striped, and it would have to move",
                            lv.name
                        ),
                    ));
                }
                self.edits
                    .push((under(&lp, &["segments"]), Value::Arr(segs)));
            }
            if extents == lv.extents {
                continue;
            }
            // The volume that shrank: its device and its filesystem too.
            self.put(&all[lv.i], &lp, "size_bytes", extents * extent);
            // A thin pool's data LV: the pool shrinks with it, and nothing
            // on it is a filesystem (load makes the pool anew).
            if let Some(pi) = self.pool_of_data(&name, &lv.name) {
                let pp = under(vp, &["logical_volumes", &pi.to_string()]);
                self.put(&all[pi], &pp, "size_bytes", extents * extent);
                let seg = all[pi]
                    .at(&["segments", "0"])
                    .cloned()
                    .unwrap_or(Value::Null);
                self.put(
                    &seg,
                    &under(&pp, &["segments", "0"]),
                    "extent_count",
                    extents,
                );
                continue;
            }
            self.resize_lv_dev(&name, &lv.name, lv.extents * extent, extents * extent)?;
        }
        Ok(())
    }

    /// The tail a resized logical volume VG/LV shares, shrunk or grown from
    /// OLD to NEW bytes: its dm device's size, then its filesystem
    /// (`resize_fs`); under fill-lv (`By::grows_lv`, which only grows) LUKS
    /// on it too, the header kept where it is.  What it holds, as the report
    /// names it; None where the dump has no device for it.  Any other fit
    /// never gets here with LUKS (the largest LV's content check refuses
    /// it: "isn't one the fit resizes"); the arm's gate keeps it so should
    /// a caller change, their plans and restore output as they were.
    fn resize_lv_dev(&mut self, vg: &str, lv: &str, old: u64, new: u64) -> Result<Option<String>, Why> {
        let Some((di, c)) = self.lv_device(vg, lv) else {
            return Ok(None);
        };
        let dp = path(&["storage", "dm_devices", &di.to_string()]);
        let d = self
            .v
            .at(&["storage", "dm_devices", &di.to_string()])
            .cloned()
            .unwrap_or(Value::Null);
        self.put(&d, &dp, "size_bytes", new);
        self.put(&d, &dp, "size", human(new));
        let dev = s(&d, "name").unwrap_or_default();
        if self.by.grows_lv() && s(&c, "type").as_deref() == Some("crypto_LUKS") {
            return self.resize_luks(&dev, &c, old, new, None).map(Some);
        }
        self.resize_fs(&dev, &c, &under(&dp, &["content"]), old, new)?;
        Ok(Some(s(&c, "type").unwrap_or_default()))
    }

    /// `--fit SRC=fill-lv`: the GAIN new extents of physical volume PV (its
    /// old ones 0 to `OLD_COUNT` - 1) all go to the one logical volume
    /// `pick_lv` chooses in group VI (VG, at VP in the dump), its last
    /// segment lengthened where it ends at the PV's old last extent, else a
    /// segment added; every other extent stays where it was (no
    /// compaction), and its filesystem grows with it.  The note.
    #[allow(clippy::too_many_arguments)]
    fn grow_lv(
        &mut self,
        vi: usize,
        vg: &Value,
        vp: &[String],
        pv: &str,
        old_count: u64,
        gain: u64,
        extent: u64,
    ) -> Result<String, Why> {
        let (flag, fill) = (self.by.flag(&self.t.disk), By::Fill.flag(&self.t.disk));
        let p = pick_lv(self.v, vi, &flag, &fill)?;
        let full = format!("{}/{}", p.vg, p.lv);
        let lvj = vg
            .at(&["logical_volumes", &p.li.to_string()])
            .cloned()
            .unwrap_or(Value::Null);
        let lp = under(vp, &["logical_volumes", &p.li.to_string()]);
        let mut segs = lvj
            .get("segments")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if segs.iter().any(|x| {
            x.get("stripes")
                .and_then(Value::as_array)
                .and_then(|a| a.first())
                .and_then(Value::as_str)
                != Some(pv)
        }) {
            return Err(why(
                "other",
                format!("{flag}: {full} isn't all on {pv}, the physical volume that grows"),
            ));
        }
        let old_ext: u64 = segs.iter().map(|x| u(x, "extent_count").unwrap_or(0)).sum();
        let (old_b, new_b) = (old_ext * extent, (old_ext + gain) * extent);
        let Some((_, c)) = self.lv_device(&p.vg, &p.lv) else {
            return Err(why(
                "other",
                format!("{flag}: the dump doesn't say what's on {full}"),
            ));
        };
        if self.is_raw_lv(&p.vg, &p.lv) {
            return Err(why(
                "fs_unsupported",
                format!(
                    "{flag}: {full} is a raw volume, which comes back byte for byte at its own size"
                ),
            ));
        }
        // What's in it: a filesystem, or one in LUKS on it (whose payload
        // starts past the header).
        let dm_name = self
            .v
            .at(&["storage", "dm_devices"])
            .and_then(Value::as_array)
            .and_then(|a| {
                a.iter().find(|d| {
                    d.at(&["dm", "vg"]).and_then(Value::as_str) == Some(p.vg.as_str())
                        && d.at(&["dm", "lv"]).and_then(Value::as_str) == Some(p.lv.as_str())
                })
            })
            .and_then(|d| s(d, "name"))
            .unwrap_or_default();
        let (fs, room) = if s(&c, "type").as_deref() == Some("crypto_LUKS") {
            let off = u(&c, "data_offset_bytes")
                .or_else(|| c.at(&["segments", "0"]).and_then(|x| u(x, "offset")))
                .unwrap_or(0);
            let inner = self
                .crypt_dm(&dm_name)
                .and_then(|(_, d)| d.get("content").cloned())
                .unwrap_or(Value::Null);
            (inner, old_b.saturating_sub(off))
        } else {
            (c.clone(), old_b)
        };
        let kind = s(&fs, "type").unwrap_or_default();
        if kind == "swap" {
            return Err(why(
                "swap",
                format!("{flag}: {full} holds swap, which fill-lv doesn't grow (and no other LV grows in its place)"),
            ));
        }
        if !FS_SIZED.contains(&kind.as_str()) && !FS_FILLS.contains(&kind.as_str()) {
            return Err(why(
                "fs_unsupported",
                format!(
                    "{flag}: {full} holds {}, which isn't one fill-lv grows (ext2/3/4, XFS, btrfs on one device, f2fs, JFS, NILFS2, or one of those in LUKS)",
                    if kind.is_empty() { "nothing the dump knows" } else { &kind }
                ),
            ));
        }
        if kind == "btrfs" && self.btrfs_devices(&fs) > 1 {
            return Err(why(
                "multi_device",
                format!("{flag}: {full} holds one of {} devices of a btrfs filesystem", self.btrfs_devices(&fs)),
            ));
        }
        // One that didn't fill its LV keeps its size (restore fidelity), so
        // growing the LV would only add room inside it.
        let size = u(&fs, "size_bytes")
            .or_else(|| Some(u(&fs, "blocks")? * u(&fs, "block_size")?))
            .or_else(|| u(fs.get("device").filter(|_| kind == "btrfs")?, "total_bytes"))
            .or_else(|| u(&fs, "total_bytes"))
            .unwrap_or(0);
        if !FS_FILLS.contains(&kind.as_str()) && size != room {
            return Err(why(
                "other",
                format!(
                    "{flag}: the {kind} on {full} was {} in a {} LV at the backup, so it keeps its size",
                    human(size),
                    human(old_b)
                ),
            ));
        }
        // The extents: its last segment lengthened where it ends at the
        // PV's old last extent, else one more segment there.
        let last = (0..segs.len())
            .max_by_key(|&j| u(&segs[j], "start_extent").unwrap_or(0))
            .ok_or_else(|| why("other", format!("{flag}: {full} has no segment")))?;
        let end = segs[last]
            .get("stripes")
            .and_then(Value::as_array)
            .and_then(|a| a.get(1))
            .and_then(Value::as_u64)
            .unwrap_or(0)
            + u(&segs[last], "extent_count").unwrap_or(0);
        let set = |x: &mut Value, k: &str, n: Value| {
            if let Value::Obj(kv) = x {
                if let Some(slot) = kv.iter_mut().find(|(key, _)| key == k) {
                    slot.1 = n;
                }
            }
        };
        if end == old_count {
            let n = u(&segs[last], "extent_count").unwrap_or(0);
            set(&mut segs[last], "extent_count", Value::UInt(n + gain));
        } else {
            let mut seg = segs[last].clone();
            set(&mut seg, "start_extent", Value::UInt(old_ext));
            set(&mut seg, "extent_count", Value::UInt(gain));
            set(&mut seg, "stripe_count", Value::UInt(1));
            set(
                &mut seg,
                "stripes",
                Value::Arr(vec![Value::Str(pv.to_string()), Value::UInt(old_count)]),
            );
            segs.push(seg);
            self.put(&lvj, &lp, "segment_count", segs.len() as u64);
        }
        self.edits.push((under(&lp, &["segments"]), Value::Arr(segs)));
        self.put(&lvj, &lp, "size_bytes", new_b);
        let what = self
            .resize_lv_dev(&p.vg, &p.lv, old_b, new_b)?
            .unwrap_or_else(|| kind.clone());
        if self.stays.is_some() {
            return Err(why(
                "other",
                format!(
                    "{flag}: the {kind} on {full} is as big as its mkfs makes it, so it keeps its size"
                ),
            ));
        }
        let note = format!(
            "{full} grows by {} (all {gain} new extents), and its {what} with it",
            human(gain * extent)
        );
        self.lv = Some(LvFit {
            name: full,
            mount: p.mount,
            what,
            old_bytes: old_b,
            new_bytes: new_b,
        });
        Ok(note)
    }
}

/// The logical volume `--fit SRC=fill-lv` grows (`pick_lv`).
struct Pick {
    vg: String,
    lv: String,
    /// Its index in the group's `logical_volumes`.
    li: usize,
    /// Where its filesystem was mounted (on the LV, or in LUKS on it).
    mount: Option<String>,
}

/// The dm device name of LV VG/LV in V.
fn lv_dm_name(v: &Value, vg: &str, lv: &str) -> Option<String> {
    v.at(&["storage", "dm_devices"])
        .and_then(Value::as_array)?
        .iter()
        .find(|d| {
            d.at(&["dm", "vg"]).and_then(Value::as_str) == Some(vg)
                && d.at(&["dm", "lv"]).and_then(Value::as_str) == Some(lv)
        })
        .and_then(|d| s(d, "name"))
}

/// Which logical volume of volume group VI (in V's `volume_groups`)
/// `--fit SRC=fill-lv` grows (holt-json.md, "Which LV"): the one whose
/// filesystem is mounted at `/` (on the LV, or on LUKS on it); where none
/// is, the largest by extents (`largest_lv`'s rule: a pool's `_tmeta` and
/// `_pmspare` left out, a tie refused).  A thin LV, a thin pool's data, a
/// snapshot or its origin, and anything but one linear stripe are refused,
/// never another LV in its place.  FLAG and FILL name the flags in the
/// texts.  What's in it is the caller's to check.
fn pick_lv(v: &Value, vi: usize, flag: &str, fill: &str) -> Result<Pick, Why> {
    let vg = v
        .at(&["storage", "lvm", "volume_groups", &vi.to_string()])
        .cloned()
        .unwrap_or(Value::Null);
    let name = s(&vg, "name").unwrap_or_default();
    let lvs = vg
        .get("logical_volumes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let segs = |l: &Value| -> Vec<Value> {
        l.get("segments")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
    };
    let ty = |x: &Value| s(x, "type").unwrap_or_default();
    let mount = |l: &Value| {
        lv_dm_name(v, &name, &s(l, "name").unwrap_or_default()).and_then(|d| mount_of(v, &d))
    };
    let pool_data = |data: &str| {
        lvs.iter().find(|l| {
            l.at(&["segments", "0", "type"]).and_then(Value::as_str) == Some("thin-pool")
                && l.at(&["segments", "0", "pool"]).and_then(Value::as_str) == Some(data)
        })
    };
    let root = lvs.iter().position(|l| mount(l).as_deref() == Some("/"));
    let li = match root {
        Some(i) => i,
        None => {
            // Hidden LVs (a RAID's images, a cache's parts) aren't
            // candidates; a pool's data LV stands for its pool.
            let visible = |l: &Value| {
                l.get("status")
                    .and_then(Value::as_array)
                    .is_none_or(|st| st.iter().any(|x| x.as_str() == Some("VISIBLE")))
            };
            let extents = |l: &Value| -> u64 {
                segs(l)
                    .iter()
                    .filter(|x| !matches!(ty(x).as_str(), "thin" | "thin-pool"))
                    .map(|x| u(x, "extent_count").unwrap_or(0))
                    .sum()
            };
            let mut by: Vec<(u64, String, usize)> = lvs
                .iter()
                .enumerate()
                .filter_map(|(i, l)| {
                    let n = s(l, "name").unwrap_or_default();
                    let keep = extents(l) > 0
                        && !n.ends_with("_tmeta")
                        && !n.ends_with("_pmspare")
                        && (visible(l) || pool_data(&n).is_some());
                    keep.then(|| (extents(l), n, i))
                })
                .collect();
            by.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
            let Some(big) = by.first().cloned() else {
                return Err(why(
                    "no_partition",
                    format!("{flag}: the volume group {name} has no logical volume to grow"),
                ));
            };
            let tied: Vec<String> = by
                .iter()
                .filter(|x| x.0 == big.0)
                .map(|x| format!("{name}/{}", x.1))
                .collect();
            if tied.len() > 1 {
                return Err(why(
                    "tied",
                    format!(
                        "{flag}: {} are the same size, so there's no one largest logical volume in {name}, and none holds /",
                        tied.join(" and ")
                    ),
                ));
            }
            big.2
        }
    };
    let l = &lvs[li];
    let lv = s(l, "name").unwrap_or_default();
    let full = format!("{name}/{lv}");
    let ss = segs(l);
    if ss.iter().any(|x| ty(x) == "thin") {
        return Err(why(
            "other",
            format!("{flag}: / is on thin LV {full}; the new room goes to its pool with {fill}"),
        ));
    }
    if let Some(pool) = pool_data(&lv) {
        return Err(why(
            "other",
            format!(
                "{flag}: the largest logical volume in {name} is thin pool {name}/{}'s data; the new room goes to the pool with {fill}",
                s(pool, "name").unwrap_or_default()
            ),
        ));
    }
    let snap = lvs.iter().flat_map(&segs).find(|x| {
        ty(x) == "snapshot"
            && (s(x, "origin").as_deref() == Some(lv.as_str())
                || s(x, "cow_store").as_deref() == Some(lv.as_str()))
    });
    if let Some(x) = snap {
        let role = if s(&x, "origin").as_deref() == Some(lv.as_str()) {
            "the origin of a snapshot"
        } else {
            "a snapshot"
        };
        return Err(why(
            "other",
            format!("{flag}: {full} is {role}, and version 1 grows a linear LV; {fill} grows the partition alone"),
        ));
    }
    if let Some(x) = ss
        .iter()
        .find(|x| ty(x) != "striped" || u(x, "stripe_count").unwrap_or(1) != 1)
    {
        let how = if ty(x) == "striped" {
            format!("striped over {} stripes", u(x, "stripe_count").unwrap_or(1))
        } else {
            format!("a {} LV", ty(x))
        };
        return Err(why(
            "other",
            format!("{flag}: {full} is {how}, and version 1 grows a linear LV; {fill} grows the partition alone"),
        ));
    }
    if ss.is_empty() {
        return Err(why("other", format!("{flag}: {full} has no segment")));
    }
    Ok(Pick {
        vg: name.clone(),
        mount: mount(l),
        lv,
        li,
    })
}

/// The logical volume `--fit SRC=fill-lv` grows on source disk DISK of V,
/// where it can (`pick_lv`'s choice and refusals; not what's in it): for
/// the resume guards, which compare its size on a target with a plan's
/// (target.rs, status.rs, the open stage's gate).
#[derive(Debug, Clone, PartialEq)]
pub struct LvAt {
    /// `vg`, `root`: `vg/root`.
    pub vg: String,
    pub lv: String,
    /// The largest partition, which holds the physical volume.
    pub part: String,
    /// The source device the physical volume is on: the partition, or the
    /// dm device of LUKS on it.
    pub pv_dev: String,
    /// Whether the physical volume is inside LUKS on the partition.
    pub luks: bool,
    /// Its size in V (its extents' bytes).
    pub bytes: u64,
}

impl LvAt {
    pub fn full(&self) -> String {
        format!("{}/{}", self.vg, self.lv)
    }
}

/// `LvAt` for source disk DISK of V: None where its largest partition
/// holds no LVM (on it, or inside LUKS on it) on one physical volume, or
/// fill-lv would grow no LV there.
pub fn fill_lv_at(v: &Value, disk: &str) -> Option<LvAt> {
    let (part, _, _) = largest(v, disk)?;
    let ty = |dev: &str| {
        device(v, dev)
            .and_then(|d| d.get("content"))
            .and_then(|c| s(c, "type"))
    };
    let (pv_dev, luks) = match ty(&part).as_deref() {
        Some("LVM2_member") => (part.clone(), false),
        Some("crypto_LUKS") => {
            let dm = above(v, std::slice::from_ref(&part)).into_iter().next()?;
            (ty(&dm).as_deref() == Some("LVM2_member")).then_some(())?;
            (dm, true)
        }
        _ => return None,
    };
    let vgs = v
        .at(&["storage", "lvm", "volume_groups"])
        .and_then(Value::as_array)?;
    let vi = vgs.iter().position(|g| {
        g.get("physical_volumes")
            .and_then(Value::as_array)
            .is_some_and(|pvs| {
                pvs.len() == 1 && s(&pvs[0], "device").as_deref() == Some(pv_dev.as_str())
            })
    })?;
    let p = pick_lv(v, vi, "", "").ok()?;
    if super::sizes::vg_impossible(&vgs[vi]).is_some() {
        return None;
    }
    let extent = u(&vgs[vi], "extent_size_bytes")?;
    let extents: u64 = vgs[vi]
        .at(&["logical_volumes", &p.li.to_string(), "segments"])
        .and_then(Value::as_array)?
        .iter()
        .map(|x| u(x, "extent_count").unwrap_or(0))
        .sum();
    Some(LvAt {
        vg: p.vg,
        lv: p.lv,
        part,
        pv_dev,
        luks,
        bytes: extents * extent,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A MiB and a GiB in 512-byte sectors.
    const M: u64 = MIB / 512;
    const G: u64 = GIB / 512;
    const GIB: u64 = 1 << 30;

    /// A dump of one disk, as the fixtures need it.
    struct D {
        table: &'static str,
        /// The disk's size in sectors.
        total: u64,
        parts: Vec<String>,
        dm: Vec<String>,
        vgs: Vec<String>,
        mounts: Vec<String>,
        family: Option<&'static str>,
        /// How far short of the disk's own end the table ends.
        short: u64,
    }

    impl D {
        fn new(table: &'static str, total: u64) -> Self {
            Self {
                table,
                total,
                parts: vec![],
                dm: vec![],
                vgs: vec![],
                mounts: vec![],
                family: None,
                short: 0,
            }
        }
        fn gpt(total: u64) -> Self {
            Self::new("gpt", total)
        }
        fn mbr(total: u64) -> Self {
            Self::new("dos", total)
        }
        /// A partition: number, start, sectors, its content's JSON, and any
        /// more fields of its own ("\"logical\": true").
        fn part(mut self, n: u32, start: u64, sectors: u64, content: &str, more: &str) -> Self {
            let comma = if more.is_empty() { "" } else { ", " };
            self.parts.push(format!(
                r#"{{"name": "vda{n}", "number": {n}, "start_lba": {start}, "end_lba": {}, "sectors": {sectors},
                     "start_bytes": {}, "size_bytes": {}, "type": "0fc63daf-8483-4772-8e79-3d69d8477de4",
                     "uuid": "aa000000-0000-4000-8000-00000000000{n}", "partlabel": "p{n}", "attributes": "0x0000000000000000",
                     "matches_kernel": true{comma}{more}, "content": {content}}}"#,
                start + sectors - 1,
                start * 512,
                sectors * 512
            ));
            self
        }
        fn dm(mut self, json: String) -> Self {
            self.dm.push(json);
            self
        }
        fn vg(mut self, json: String) -> Self {
            self.vgs.push(json);
            self
        }
        /// What the dump says is mounted from DEV: its size and what's used.
        fn mount(mut self, dev: &str, size: u64, used: u64) -> Self {
            self.mounts.push(format!(
                r#"{{"target": "/m{}", "source": "/dev/{dev}", "device": "{dev}", "fstype": "x", "size_bytes": {size}, "used_bytes": {used}, "available_bytes": {}}}"#,
                self.mounts.len(),
                size - used
            ));
            self
        }
        /// DEV mounted at TARGET: its size and what's used.
        fn mount_on(mut self, dev: &str, target: &str, size: u64, used: u64) -> Self {
            self.mounts.push(format!(
                r#"{{"target": "{target}", "source": "/dev/{dev}", "device": "{dev}", "fstype": "x", "size_bytes": {size}, "used_bytes": {used}, "available_bytes": {}}}"#,
                size - used
            ));
            self
        }
        fn family(mut self, f: &'static str) -> Self {
            self.family = Some(f);
            self
        }
        /// The table ends SECTORS short of the disk's own end, as it does on
        /// a disk grown without moving its GPT.
        fn short(mut self, sectors: u64) -> Self {
            self.short = sectors;
            self
        }

        fn build(&self) -> Value {
            let t = match self.table {
                "gpt" => format!(
                    r#"{{"type": "gpt", "sector_size": 512, "disk_guid": "aa000000-0000-4000-8000-0000000000ff",
                         "first_usable_lba": 34, "last_usable_lba": {}, "entries_lba": 2, "entry_count": 128, "entry_size": 128,
                         "primary_header_ok": true, "backup_header": "ok", "backup_lba": {}, "backup_at_end": true,
                         "protective_mbr": {{"present": true, "hybrid": false, "entries": [
                           {{"number": 1, "start_lba": 1, "sectors": {}, "size_bytes": {}, "type": "0xee", "bootable": false}}]}}}}"#,
                    self.total - 34 - self.short,
                    self.total - 1 - self.short,
                    self.total - 1 - self.short,
                    (self.total - 1 - self.short) * 512
                ),
                _ => r#"{"type": "dos", "sector_size": 512, "disk_signature": "1f2e3d4c"}"#
                    .to_string(),
            };
            let fam = self
                .family
                .map(|f| format!(", \"family\": \"{f}\""))
                .unwrap_or_default();
            let text = format!(
                r#"{{"format": "bko-holt", "schema": 1, "privileged": true, "host": {{"hostname": "t"}},
                     "os": {{"id": "debian", "version_id": "13"{fam}}}, "firmware": {{"mode": "bios"}},
                     "storage": {{
                       "disks": [{{"name": "vda", "kind": "disk", "size_bytes": {}, "size": "{}", "logical_sector_size": 512,
                         "model": null, "serial": null, "wwid": null, "partition_table": {t},
                         "partitions": [{}], "content": null}}],
                       "md_arrays": [], "dm_devices": [{}], "lvm": {{"volume_groups": [{}]}},
                       "btrfs": [], "mounts": [{}], "fstab": []}}}}"#,
                self.total * 512,
                human(self.total * 512),
                self.parts.join(", "),
                self.dm.join(", "),
                self.vgs.join(", "),
                self.mounts.join(", ")
            );
            crate::json::parse(&text).unwrap_or_else(|e| panic!("{e} in {text}"))
        }
    }

    fn ext4(blocks: u64, free: Option<u64>) -> String {
        let f = free
            .map(|n| format!(", \"free_blocks\": {n}"))
            .unwrap_or_default();
        format!(
            r#"{{"type": "ext4", "usage": "filesystem", "uuid": "0b0e2c6e-1111-4222-8333-444455556666", "label": null,
                 "block_size": 4096, "blocks": {blocks}, "size_bytes": {}, "blocks_per_group": 32768, "inode_size": 256,
                 "features": ["has_journal", "extent", "64bit"]{f}}}"#,
            blocks * 4096
        )
    }

    /// An ext4 filling a device of SECTORS, with FREE bytes free.
    fn ext4_on(sectors: u64, free: u64) -> String {
        ext4(sectors / 8, Some(free / 4096))
    }

    fn xfs(blocks: u64, ag: u64) -> String {
        format!(
            r#"{{"type": "xfs", "usage": "filesystem", "uuid": "0b0e2c6e-1111-4222-8333-444455557777", "label": null,
                 "block_size": 4096, "blocks": {blocks}, "size_bytes": {}, "ag_blocks": {ag}, "ag_count": {},
                 "log_blocks": 2560, "free_blocks": {}, "features": ["crc", "finobt"]}}"#,
            blocks * 4096,
            blocks.div_ceil(ag),
            blocks / 2
        )
    }

    fn btrfs(bytes: u64) -> String {
        format!(
            r#"{{"type": "btrfs", "usage": "filesystem", "uuid": "b7b7b7b7-0000-4000-8000-000000000003", "label": null,
                 "node_size": 16384, "sector_size": 4096, "total_bytes": {bytes}, "devid": 1, "features": ["no_holes"]}}"#
        )
    }

    fn swap() -> String {
        r#"{"type": "swap", "usage": "other", "uuid": "5e5e5e5e-0000-4000-8000-000000000002", "label": null, "page_size": 4096}"#.to_string()
    }

    /// A FAT whose BPB records HIDDEN as the sector its partition starts at.
    fn vfat(hidden: u64) -> String {
        format!(
            r#"{{"type": "vfat", "usage": "filesystem", "uuid": "1234-ABCD", "label": "ESP", "fat_bits": 32,
                 "bytes_per_sector": 512, "sectors_per_cluster": 8, "fats": 2, "reserved_sectors": 32,
                 "root_entries": 0, "hidden_sectors": {hidden}, "media": 248}}"#
        )
    }

    fn luks(offset: u64) -> String {
        format!(
            r#"{{"type": "crypto_LUKS", "usage": "crypto", "uuid": "6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a", "version": "2",
                 "segments": {{"0": {{"encryption": "aes-xts-plain64", "offset": "{offset}", "sector_size": 512}}}},
                 "keyslots": {{"0": {{"kdf": "argon2id", "key_bits": 512}}}}}}"#
        )
    }

    fn pv() -> String {
        r#"{"type": "LVM2_member", "usage": "raid", "uuid": "bkoLVM-0000-0000-0000-0000-0000-000001"}"#.to_string()
    }

    /// The dm device a LUKS container on ON was opened as.
    fn crypt_dm(name: &str, on: &str, bytes: u64, content: &str) -> String {
        format!(
            r#"{{"name": "{name}", "kind": "dm", "size_bytes": {bytes}, "size": "{}", "logical_sector_size": 512,
                 "slaves": ["{on}"], "holders": [], "partition_table": null, "partitions": [],
                 "dm": {{"dm_name": "{on}_crypt", "mapper_path": "/dev/mapper/{on}_crypt", "target": "crypt",
                         "crypt_type": "LUKS2", "luks_uuid": "6c3e5f0e-6b0a-4d6c-9a2e-8f7e1d2c3b4a"}},
                 "content": {content}}}"#,
            human(bytes)
        )
    }

    fn lv_dm(name: &str, lv: &str, on: &str, bytes: u64, content: &str) -> String {
        format!(
            r#"{{"name": "{name}", "kind": "dm", "size_bytes": {bytes}, "size": "{}", "logical_sector_size": 512,
                 "slaves": ["{on}"], "holders": [], "partition_table": null, "partitions": [],
                 "dm": {{"dm_name": "vg0-{lv}", "mapper_path": "/dev/mapper/vg0-{lv}", "target": "lvm", "vg": "vg0", "lv": "{lv}"}},
                 "content": {content}}}"#,
            human(bytes)
        )
    }

    /// The extent size of every volume group here.
    const EXT: u64 = 4 * MIB;

    /// A volume group of one PV on DEV, with LVS as (name, extents, the
    /// physical extent each stripe starts at).
    fn vg(dev: &str, dev_size: u64, pe_count: u64, lvs: &[(&str, u64, Vec<u64>)]) -> String {
        let body: Vec<String> = lvs
            .iter()
            .enumerate()
            .map(|(i, (name, extents, at))| {
                let stripes: Vec<String> = at.iter().map(|a| format!("\"pv0\", {a}")).collect();
                format!(
                    r#"{{"name": "{name}", "id": "bkoLVM-0000-0000-0000-0000-0000-00000{}", "status": ["READ", "WRITE", "VISIBLE"], "flags": [],
                         "size_bytes": {}, "segments": [{{"start_extent": 0, "extent_count": {extents}, "type": "striped",
                         "stripe_count": {}, "stripes": [{}]}}]}}"#,
                    i + 3,
                    extents * EXT,
                    at.len(),
                    stripes.join(", ")
                )
            })
            .collect();
        format!(
            r#"{{"name": "vg0", "id": "bkoLVM-0000-0000-0000-0000-0000-000002", "seqno": 4, "format": "lvm2",
                 "status": ["RESIZEABLE", "READ", "WRITE"], "flags": [], "extent_size_bytes": {EXT},
                 "max_lv": 0, "max_pv": 0, "metadata_copies": 0,
                 "physical_volumes": [{{"name": "pv0", "id": "bkoLVM-0000-0000-0000-0000-0000-000001", "device_hint": "/dev/{dev}",
                   "dev_size_bytes": {dev_size}, "pe_start_bytes": {MIB}, "pe_count": {pe_count}, "status": ["ALLOCATABLE"], "device": "{dev}"}}],
                 "logical_volumes": [{}]}}"#,
            body.join(", ")
        )
    }

    /// `data_wont_fit`'s figures (`RT10b`; `RT10d` adds the mount and the most).
    #[test]
    fn data_wont_fit_carries_its_figures() {
        let (total, d) = one_root(2 * GIB);
        let f = fit(&d.build(), &one_target((total - 2 * G) * 512), 50);
        let p = &f.problems[0];
        assert_eq!(p.code, ProblemCode::DataWontFit);
        let n = |k: &str| p.field(k).and_then(Value::as_u64);
        assert_eq!(
            (p.str_field("dev"), n("used_bytes"), n("margin_bytes")),
            (Some("vda1"), Some(18 * GIB), Some(GIB))
        );
        // The figure the test decides by: the 20 GiB filesystem less its
        // 2 GiB free, and the GiB to spare.
        assert_eq!(n("needed_bytes"), Some(19 * GIB));
        // Every field of the table, in its order: its mount (the dump's,
        // /m0), and the most it would get, its 20 GiB less the 2 GiB shrink
        // (RT10d).  The test: needed_bytes <= most_bytes, which fails.
        let keys: Vec<(&str, bool)> = p
            .fields
            .iter()
            .map(|(k, v)| (k.as_str(), v.is_null()))
            .collect();
        assert_eq!(
            keys,
            [
                ("disk", false),
                ("target", false),
                ("dev", false),
                ("mount", false),
                ("used_bytes", false),
                ("margin_bytes", false),
                ("needed_bytes", false),
                ("most_bytes", false)
            ]
        );
        assert_eq!(
            (p.str_field("mount"), n("most_bytes")),
            (Some("/m0"), Some(18 * GIB))
        );
        assert!(n("needed_bytes") > n("most_bytes"));
    }

    fn one_target(size: u64) -> Vec<Target> {
        vec![Target {
            disk: "vda".into(),
            path: "/dev/sdb".into(),
            size_bytes: size,
        }]
    }

    /// The fit of V onto a target of SIZE bytes, which must hold.
    fn fitted(v: &Value, size: u64, pct: u64) -> (Value, Fit) {
        let f = fit(v, &one_target(size), pct);
        assert!(f.problems.is_empty(), "problems: {:?}", f.problems);
        (f.v.clone().expect("a rewritten dump"), f)
    }

    /// Why the fit of V onto a target of SIZE bytes was refused: the
    /// problems' text, and the first one's code (`RT10b`).
    fn refused(v: &Value, size: u64, pct: u64) -> Refused {
        let f = fit(v, &one_target(size), pct);
        assert!(f.v.is_none(), "it wasn't refused: {:?}", f.disks);
        assert!(!f.problems.is_empty(), "no problem said why");
        // Every refusal is coded, about the pair, its reason one the spec
        // lists.
        for p in &f.problems {
            assert!(
                matches!(
                    p.code,
                    ProblemCode::FitRefused
                        | ProblemCode::FitOverPct
                        | ProblemCode::DataWontFit
                        | ProblemCode::DataUnknown
                ),
                "{p:?} {:?}",
                p.code
            );
            assert_eq!(
                (p.str_field("disk"), p.str_field("target")),
                (Some("vda"), Some("sdb")),
                "{p}"
            );
            assert!(p.text.starts_with("vda -> /dev/sdb: "), "{p}");
            if p.code == ProblemCode::FitRefused {
                assert!(
                    p.str_field("reason")
                        .is_some_and(|r| crate::load::codes::FIT_REASONS.contains(&r)),
                    "{p}: {:?}",
                    p.field("reason")
                );
            }
        }
        Refused {
            text: f.problems.join("\n"),
            first: f.problems[0].clone(),
        }
    }

    struct Refused {
        text: String,
        first: Problem,
    }

    impl Refused {
        /// Asserts the first problem is `fit_refused` for REASON, or has the
        /// code REASON.
        fn is(self, reason: &str) -> Self {
            let got = if self.first.code == ProblemCode::FitRefused {
                self.first.str_field("reason").unwrap_or("").to_string()
            } else {
                self.first.code.as_str().to_string()
            };
            assert_eq!(got, reason, "{}", self.text);
            self
        }
    }

    impl std::ops::Deref for Refused {
        type Target = str;
        fn deref(&self) -> &str {
            &self.text
        }
    }

    impl std::fmt::Display for Refused {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(&self.text)
        }
    }

    /// Every partition of the disk, as (number, start, sectors).
    fn geom(v: &Value) -> Vec<(u64, u64, u64)> {
        v.at(&["storage", "disks", "0", "partitions"])
            .and_then(Value::as_array)
            .unwrap()
            .iter()
            .map(|p| {
                (
                    u(p, "number").unwrap(),
                    u(p, "start_lba").unwrap(),
                    u(p, "sectors").unwrap(),
                )
            })
            .collect()
    }

    fn at(v: &Value, p: &[&str]) -> u64 {
        v.at(p)
            .and_then(Value::as_u64)
            .unwrap_or_else(|| panic!("no number at {p:?}"))
    }

    /// A volume group's field, by the path under it.
    fn vg_at(v: &Value, p: &[&str]) -> u64 {
        let mut path = vec!["storage", "lvm", "volume_groups", "0"];
        path.extend(p);
        at(v, &path)
    }

    /// The motivating layout: /boot 300 MiB, swap 16 GiB, and the rest one
    /// filesystem, on a 64 GiB disk.
    fn boot_swap_root() -> D {
        let total = 64 * G;
        let boot = 300 * M;
        let sw = 16 * G;
        let root_start = 2048 + boot + sw;
        let root = total - 34 - root_start + 1;
        D::gpt(total)
            .part(1, 2048, boot, &ext4_on(boot, 230 * MIB), "")
            .part(2, 2048 + boot, sw, &swap(), "")
            .part(3, root_start, root, &btrfs(root * 512), "")
            .mount("vda3", root * 512, 8 * GIB)
    }

    /// One 20 GiB ext4 partition filling the disk, with FREE bytes free.
    fn one_root(free: u64) -> (u64, D) {
        let root = 20 * G;
        let total = 2048 + root + 34;
        (
            total,
            D::gpt(total)
                .part(1, 2048, root, &ext4_on(root, free), "")
                .mount("vda1", 20 * GIB, 20 * GIB - free),
        )
    }

    #[test]
    fn the_motivating_example() {
        let v = boot_swap_root().build();
        let (out, f) = fitted(&v, 63 * GIB, 5);
        let (old, new) = (geom(&v), geom(&out));
        // /boot and swap keep their place and size; the root loses 1 GiB.
        assert_eq!(new[0], old[0]);
        assert_eq!(new[1], old[1]);
        assert_eq!(new[2], (3, old[2].1, old[2].2 - G));
        // The disk, the last usable LBA and the backup header follow.
        assert_eq!(at(&out, &["storage", "disks", "0", "size_bytes"]), 63 * GIB);
        assert_eq!(
            at(
                &out,
                &[
                    "storage",
                    "disks",
                    "0",
                    "partition_table",
                    "last_usable_lba"
                ]
            ),
            63 * G - 34
        );
        assert_eq!(
            at(
                &out,
                &["storage", "disks", "0", "partition_table", "backup_lba"]
            ),
            63 * G - 1
        );
        assert_eq!(
            at(
                &out,
                &[
                    "storage",
                    "disks",
                    "0",
                    "partition_table",
                    "protective_mbr",
                    "entries",
                    "0",
                    "sectors"
                ]
            ),
            63 * G - 1
        );
        // The btrfs on it fills the partition, as mkfs.btrfs makes it.
        assert_eq!(
            at(
                &out,
                &[
                    "storage",
                    "disks",
                    "0",
                    "partitions",
                    "2",
                    "content",
                    "total_bytes"
                ]
            ),
            new[2].2 * 512
        );
        // /boot's and the swap's entries, identifiers and all, are untouched.
        for i in ["0", "1"] {
            assert_eq!(
                v.at(&["storage", "disks", "0", "partitions", i]),
                out.at(&["storage", "disks", "0", "partitions", i])
            );
        }
        let p = f.disks[0].part.as_ref().unwrap();
        assert_eq!((p.number, p.what.as_str()), (3, "btrfs"));
        assert!(f.disks[0].moved.is_empty());
        let r = f.report().join("\n");
        assert!(
            r.contains("vda -> /dev/sdb: fitted with --fit-largest 5%: 64 GiB -> 63 GiB"),
            "{r}"
        );
        assert!(r.contains("vda3 (btrfs) shrinks by 1 GiB"), "{r}");
        assert!(r.contains("8 GiB used"), "{r}");
    }

    #[test]
    fn exactly_pct_passes_and_one_sector_over_refuses() {
        // A 20 GiB root that has to give up exactly 2 GiB: 10% of it.
        let root = 20 * G;
        let total = 2048 + G + root + 34;
        let v = D::gpt(total)
            .part(1, 2048, G, &ext4_on(G, 512 * MIB), "")
            .part(2, 2048 + G, root, &ext4_on(root, 16 * GIB), "")
            .mount("vda2", 20 * GIB, 4 * GIB)
            .build();
        // The largest target whose overrun is exactly 2 GiB: the root ends
        // on the last usable sector, so the table's own 34 come off too.
        let exact = (total - 2 * G - 1) * 512;
        let (out, _) = fitted(&v, exact, 10);
        assert_eq!(geom(&out)[1], (2, 2048 + G, root - 2 * G));
        assert_eq!(
            at(
                &out,
                &[
                    "storage",
                    "disks",
                    "0",
                    "partitions",
                    "1",
                    "content",
                    "blocks"
                ]
            ),
            (root - 2 * G) / 8
        );
        assert!(
            refused(&v, exact, 9)
                .is("fit_over_pct")
                .contains("more than 9%")
        );
        // One sector smaller: the shrink rounds up to the next whole MiB,
        // which 10% of the root no longer covers.
        assert!(
            refused(&v, exact - 512, 10)
                .is("fit_over_pct")
                .contains("more than 10%")
        );
        let (out, _) = fitted(&v, exact - 512, 11);
        assert_eq!(geom(&out)[1], (2, 2048 + G, root - 2 * G - M));
    }

    #[test]
    fn only_the_sources_slack_is_lost() {
        // The root ends 4 GiB before the last usable sector.
        let root = 20 * G;
        let total = 2048 + root + 4 * G + 34;
        let v = D::gpt(total)
            .part(1, 2048, root, &ext4_on(root, GIB), "")
            .build();
        let (out, f) = fitted(&v, (total - 2 * G) * 512, 1);
        assert_eq!(geom(&out), geom(&v));
        assert!(f.disks[0].part.is_none());
        assert_eq!(
            at(
                &out,
                &[
                    "storage",
                    "disks",
                    "0",
                    "partition_table",
                    "last_usable_lba"
                ]
            ),
            total - 2 * G - 34
        );
        assert!(
            f.disks[0].notes[0].contains("no partition changes"),
            "{:?}",
            f.disks[0].notes
        );
        // Nothing shrinks, so how full it is doesn't come into it.
        assert!(f.disks[0].fits.is_empty());
    }

    /// A raw partition (crate::rawpart) is never the one fit resizes: its
    /// size is exact.
    #[test]
    fn a_raw_largest_is_refused() {
        let small = G;
        let big = 8 * G;
        let total = 2048 + small + big + 34;
        let v = D::gpt(total)
            .part(1, 2048, small, &ext4_on(small, GIB), "")
            .part(
                2,
                2048 + small,
                big,
                "null",
                &format!(r#""raw_partition": {{"image": "/.bko-holt/rawpart/x.img", "why": "w", "empty": false, "size_bytes": {}, "sha256": null}}"#, big * 512),
            )
            .build();
        let why = refused(&v, (total - M) * 512, 50).is("raw_partition");
        assert!(why.contains("vda2 is a raw partition"), "{why}");
    }

    #[test]
    fn a_tie_for_largest_is_refused() {
        let half = 8 * G;
        let total = 2048 + 2 * half + 34;
        let v = D::gpt(total)
            .part(1, 2048, half, &ext4_on(half, GIB), "")
            .part(2, 2048 + half, half, &ext4_on(half, GIB), "")
            .build();
        let why = refused(&v, (total - M) * 512, 50).is("tied");
        assert!(
            why.contains("vda1 (8 GiB) and vda2 (8 GiB) are the same size"),
            "{why}"
        );
    }

    #[test]
    fn the_largest_isnt_last_and_the_rest_move() {
        // /boot, root, swap: the root shrinks and the swap moves down.
        let root = 20 * G;
        let total = 2048 + G + root + 2 * G + 34;
        let v = D::mbr(total)
            .part(1, 2048, G, &ext4_on(G, 512 * MIB), "\"bootable\": true")
            .part(2, 2048 + G, root, &xfs(root / 8, root / 32), "")
            .part(3, 2048 + G + root, 2 * G, &swap(), "")
            .mount("vda2", 20 * GIB, 2 * GIB)
            .build();
        let (out, f) = fitted(&v, (total - M) * 512, 50);
        let (old, new) = (geom(&v), geom(&out));
        assert_eq!(new[0], old[0]);
        assert_eq!(new[1], (2, old[1].1, old[1].2 - M));
        assert_eq!(new[2], (3, old[2].1 - M, old[2].2));
        assert_eq!(f.disks[0].moved, vec![(3, -(M as i64))]);
        // An MBR has no last usable LBA to move, and the swap keeps its UUID.
        assert!(
            out.at(&[
                "storage",
                "disks",
                "0",
                "partition_table",
                "last_usable_lba"
            ])
            .is_none()
        );
        assert_eq!(
            v.at(&["storage", "disks", "0", "partitions", "2", "content"]),
            out.at(&["storage", "disks", "0", "partitions", "2", "content"])
        );
        // The XFS keeps its allocation group size, and counts them again.
        let blocks = at(
            &out,
            &[
                "storage",
                "disks",
                "0",
                "partitions",
                "1",
                "content",
                "blocks",
            ],
        );
        let ag = at(
            &out,
            &[
                "storage",
                "disks",
                "0",
                "partitions",
                "1",
                "content",
                "ag_blocks",
            ],
        );
        assert_eq!(blocks, (root - M) / 8);
        assert_eq!(ag, root / 32);
        assert_eq!(
            at(
                &out,
                &[
                    "storage",
                    "disks",
                    "0",
                    "partitions",
                    "1",
                    "content",
                    "ag_count"
                ]
            ),
            blocks.div_ceil(ag)
        );
    }

    #[test]
    fn the_last_allocation_group_is_never_a_stub() {
        // An XFS of five whole 5 GiB allocation groups on a 25 GiB
        // partition, shrunk by a little less than one of them.
        let root = 25 * G;
        let total = 2048 + root + 34;
        let ag = 5 * GIB / 4096;
        let v = D::gpt(total)
            .part(1, 2048, root, &xfs(root / 8, ag), "")
            .mount("vda1", 25 * GIB, 8 * GIB)
            .build();
        let blocks = |out: &Value| {
            at(
                out,
                &[
                    "storage",
                    "disks",
                    "0",
                    "partitions",
                    "0",
                    "content",
                    "blocks",
                ],
            )
        };
        // 8 MiB of a fifth group would be left: mkfs.xfs refuses that, so
        // the fit leaves it out and keeps four whole groups.
        let (out, _) = fitted(&v, (total - 5 * G + 8 * M) * 512, 50);
        assert_eq!(blocks(&out), 4 * ag);
        assert_eq!(
            at(
                &out,
                &[
                    "storage",
                    "disks",
                    "0",
                    "partitions",
                    "0",
                    "content",
                    "ag_count"
                ]
            ),
            4
        );
        // 64 MiB of it is group enough to keep.
        let (out, _) = fitted(&v, (total - 5 * G + 64 * M) * 512, 50);
        assert_eq!(blocks(&out), 4 * ag + 64 * MIB / 4096);
        assert_eq!(
            at(
                &out,
                &[
                    "storage",
                    "disks",
                    "0",
                    "partitions",
                    "0",
                    "content",
                    "ag_count"
                ]
            ),
            5
        );
    }

    /// `BackShot2`'s fail-005 ext4 (alpine324-uefi's vda3, drifted): 4 KiB
    /// blocks, 32768 a group, 32096 inodes a group, 261 reserved GDT blocks.
    fn ext4_full(blocks: u64, free: u64) -> String {
        let groups = blocks.div_ceil(32768);
        format!(
            r#"{{"type": "ext4", "usage": "filesystem", "uuid": "0b0e2c6e-1111-4222-8333-444455556666", "label": null,
                 "block_size": 4096, "blocks": {blocks}, "size_bytes": {}, "free_blocks": {free}, "reserved_blocks": 176921,
                 "blocks_per_group": 32768, "first_data_block": 0, "inode_size": 256, "inodes_per_group": 32096,
                 "inodes": {}, "free_inodes": {}, "reserved_gdt_blocks": 261, "flex_bg_size": 16, "descriptor_size": 64,
                 "features": ["has_journal", "ext_attr", "resize_inode", "dir_index", "filetype", "extent", "64bit", "flex_bg",
                              "sparse_super", "large_file", "huge_file", "dir_nlink", "extra_isize", "metadata_csum"]}}"#,
            blocks * 4096,
            groups * 32096,
            groups * 32096 - 40000
        )
    }

    #[test]
    fn a_resized_ext_keeps_its_blocks_and_inodes_per_group() {
        let c = crate::json::parse(&ext4_full(3_538_432, 2_000_000)).unwrap();
        // fail-005's shrink: 108 groups to 105, and their inodes; the
        // source's 3466368 inodes would be 33013 a group, more than an
        // inode bitmap block's 32768.
        let e = ext_resized(&c, 3_424_947).unwrap().unwrap();
        assert_eq!(
            (e.blocks, e.groups, e.ipg, e.inodes),
            (3_424_947, 105, 32096, 105 * 32096)
        );
        assert_eq!(e.reserved_gdt_blocks, Some(261));
        assert_eq!(e.reserved_blocks, Some(171_246));
        // A last group of 100 blocks is dropped, one of its own overhead
        // (2 bitmaps, 2006 inode-table blocks) and 50 kept.
        assert_eq!(
            ext_resized(&c, 104 * 32768 + 100).unwrap().unwrap().blocks,
            104 * 32768
        );
        assert_eq!(
            ext_resized(&c, 104 * 32768 + 2058).unwrap().unwrap().groups,
            105
        );
        // Group 125 (5^3) holds a backup: the superblock, 2 descriptor
        // blocks and the 261 reserved come on top.
        let e = ext_resized(&c, 125 * 32768 + 2058).unwrap().unwrap();
        assert_eq!((e.blocks, e.groups), (125 * 32768, 125));
        assert_eq!(
            ext_resized(&c, 125 * 32768 + 2322).unwrap().unwrap().groups,
            126
        );
        // The reserved GDT blocks take up what the descriptors give back
        // (2 blocks of 64 to 1), or give it (to 3), as resize2fs has them.
        assert_eq!(
            ext_resized(&c, 64 * 32768)
                .unwrap()
                .unwrap()
                .reserved_gdt_blocks,
            Some(262)
        );
        assert_eq!(
            ext_resized(&c, 129 * 32768)
                .unwrap()
                .unwrap()
                .reserved_gdt_blocks,
            Some(260)
        );
        // Less than a group's own overhead is no filesystem.
        assert!(ext_resized(&c, 1000).is_err());
        // Without inodes per group in the dump, nothing to go by.
        let bare = crate::json::parse(&ext4(3_538_432, None)).unwrap();
        assert_eq!(ext_resized(&bare, 3_424_947), Ok(None));
    }

    /// An ext4 of BLOCKS blocks of BS bytes with FEATS, 4096 inodes and RSV
    /// reserved GDT blocks: a big one, as the dump has it.
    fn ext4_big(bs: u64, blocks: u64, feats: &str, rsv: u64) -> String {
        let first = u64::from(bs == 1024);
        let bpg = (bs * 8).min(65528);
        let names: Vec<String> = feats.split(' ').map(|f| format!("\"{f}\"")).collect();
        format!(
            r#"{{"type": "ext4", "usage": "filesystem", "uuid": "0b0e2c6e-1111-4222-8333-444455556666", "label": null,
                 "block_size": {bs}, "blocks": {blocks}, "size_bytes": {}, "free_blocks": {}, "blocks_per_group": {bpg},
                 "first_data_block": {first}, "inode_size": 256, "inodes_per_group": 4096, "inodes": {},
                 "reserved_gdt_blocks": {rsv}, "descriptor_size": {}, "features": ["extent", "sparse_super", {}]}}"#,
            blocks * bs,
            blocks / 2,
            (blocks - first).div_ceil(bpg) * 4096,
            if feats.contains("64bit") { 64 } else { 32 },
            names.join(", ")
        )
    }

    /// `--fit vda=fill` of vda1, which the filesystem C of BYTES fills, onto
    /// a disk MORE bytes bigger: its content then, and the disk's fit.
    fn filled(c: &str, bytes: u64, more: u64) -> (Value, DiskFit) {
        let total = 2048 + bytes / 512 + 34;
        let v = D::gpt(total)
            .part(1, 2048, bytes / 512, c, "")
            .mount("vda1", bytes, bytes / 2)
            .build();
        let mut f = fit_by(&v, total * 512 + more, By::Fill);
        assert!(f.problems.is_empty(), "{:?}", f.problems);
        let out = f.v.unwrap();
        assert_eq!(
            geom(&out)[0],
            (1, 2048, (bytes + more) / 512),
            "the partition takes it all"
        );
        let c = out.at(&["storage", "disks", "0", "partitions", "0", "content"]);
        (c.unwrap().clone(), f.disks.remove(0))
    }

    /// An ext grows to what mke2fs makes with the source's features, and no
    /// further (QA 53): past it mke2fs refuses the size, or turns
    /// `resize_inode` off or `meta_bg` on, which format's read-back refuses,
    /// both after the disk is wiped.  The figures are mke2fs 1.47.2's own.
    #[test]
    fn a_growing_ext_stops_where_mke2fs_does() {
        const TIB: u64 = 1 << 40;
        const MAX: u64 = u32::MAX as u64;
        let mut wrong = vec![];
        // (what, block size, its features, blocks, reserved GDT blocks, the
        // TiB more, the blocks it gets, and the feature that stops it)
        #[rustfmt::skip]
        let cases = [
            ("no 64bit, 4 KiB", 4096, "resize_inode", 9 << 28, 448, 8, MAX, "no 64bit"),
            ("no 64bit, nor resize_inode", 4096, "flex_bg", 9 << 28, 0, 8, MAX, "no 64bit"),
            ("no 64bit, 2 KiB", 2048, "resize_inode", 1 << 30, 512, 8, MAX, "no 64bit"),
            // 65528 blocks a group: the last 63 are no group.
            ("no 64bit, 64 KiB", 65536, "resize_inode", 1 << 31, 16, 200, MAX - 63, "no 64bit"),
            ("64bit, resize_inode", 4096, "64bit resize_inode", 9 << 28, 896, 8, MAX, "resize_inode"),
            // The descriptors and the reserved blocks fill 3/4 of a group.
            ("no 64bit, 1 KiB", 1024, "flex_bg", 1 << 30, 0, 1, 1 + 6144 * 32 * 8192, "no meta_bg"),
            ("1 KiB, resize_inode", 1024, "resize_inode", 1 << 30, 256, 1, 1 + 5888 * 32 * 8192, "no meta_bg"),
            ("1 KiB, 64bit", 1024, "64bit", 1 << 29, 0, 1, 1 + 6144 * 16 * 8192, "no meta_bg"),
            // mke2fs would reserve 256: the source's own go further.
            ("1 KiB, 64bit, resize_inode", 1024, "64bit resize_inode", 756_957_184, 256, 1, 1 + 6031 * 16 * 8192, "no meta_bg"),
            // Those mke2fs makes whole, as before.
            ("64bit alone", 4096, "64bit flex_bg", 9 << 28, 0, 8, 17 << 28, ""),
            ("meta_bg, 1 KiB", 1024, "64bit meta_bg", 1 << 29, 0, 1, 3 << 29, ""),
            ("no 64bit, to 16 TiB less a GiB", 4096, "resize_inode", (3 << 30) - (1 << 18), 256, 4, (1 << 32) - (1 << 18), ""),
            // More reserved than mke2fs's own (its -E resize=): 128 are left
            // at 17 TiB, load asks for them, and mke2fs keeps the feature.
            ("64bit, resize_inode, 1024 reserved", 4096, "64bit resize_inode", 10 << 28, 1024, 7, 17 << 28, ""),
            ("the same, until one is left", 4096, "64bit resize_inode", 10 << 28, 1024, 9, 2303 * 64 * 32768, "resize_inode"),
        ];
        for (what, bs, feats, blocks, rsv, more, want, why) in cases {
            let c = ext4_big(bs, blocks, feats, rsv);
            let (c, d) = filled(&c, blocks * bs, more * TIB);
            let (got, left) = (at(&c, &["blocks"]), blocks * bs + more * TIB);
            let unused: Vec<&String> = d.notes.iter().filter(|n| n.contains("unused")).collect();
            let says = match unused.as_slice() {
                [] => why.is_empty(),
                [n] => {
                    !why.is_empty()
                        && n.contains(&format!("({why})"))
                        && n.ends_with(&format!(
                            ": {} of vda1 stays unused",
                            human(left - got * bs)
                        ))
                }
                _ => false,
            };
            if got != want || !says || at(&c, &["size_bytes"]) != got * bs || d.stays.is_some() {
                wrong.push(format!("{what}: {got} blocks, want {want}; {:?}", d.notes));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// A growing bigalloc ext keeps the inodes it has, so it has fewer a group
    /// as its groups go up, and smaller inode tables: it stops where mke2fs
    /// does with those, not where the source's would have it (QA 53).  The
    /// figures are mke2fs 1.47.2's own.
    #[test]
    fn a_growing_bigalloc_ext_stops_where_mke2fs_does() {
        // (what, blocks, blocks a group, inodes, the blocks it's to have, the
        // blocks it gets, and the feature that stops it)
        #[rustfmt::skip]
        let cases = [
            // 1 TiB to 2.5 TiB: inode tables of 3272 blocks, not 8192.
            ("-i 2048", 1_u64 << 30, 16384, 1 << 29, 5 << 29, 5 << 29, ""),
            ("-g 2048", 114_755_584, 4096, 28_689_408, 184_353_792, 184_353_792, ""),
            // The descriptors and the reserved blocks fill 3/4 of a group.
            ("-i 2048, to 4 TiB", 1 << 30, 16384, 1 << 29, 1 << 32, 12032 * 16 * 16384, "no meta_bg"),
            // They and the inode table fill one.
            ("-g 2048, more inodes", 114_755_584, 4096, 49_309_920, 184_353_792, 2701 * 16 * 4096, "no meta_bg"),
        ];
        let mut wrong = vec![];
        for (what, blocks, bpg, inodes, to, want, why) in cases {
            let bytes = blocks * 1024;
            let c = format!(
                r#"{{"type": "ext4", "usage": "filesystem", "uuid": "0b0e2c6e-1111-4222-8333-444455557777", "label": null,
                     "block_size": 1024, "cluster_size": 2048, "blocks": {blocks}, "size_bytes": {bytes}, "free_blocks": {},
                     "blocks_per_group": {bpg}, "first_data_block": 0, "inode_size": 1024, "inodes": {inodes},
                     "inodes_per_group": {}, "reserved_gdt_blocks": 256, "descriptor_size": 64,
                     "features": ["extent", "sparse_super", "64bit", "resize_inode", "bigalloc"]}}"#,
                blocks / 2,
                inodes / blocks.div_ceil(bpg),
            );
            let (c, d) = filled(&c, bytes, (to - blocks) * 1024);
            let got = at(&c, &["blocks"]);
            let says = match d.notes.as_slice() {
                [] => why.is_empty(),
                [n] => !why.is_empty() && n.contains(&format!("({why})")),
                _ => false,
            };
            if got != want || !says || at(&c, &["inodes"]) != inodes || d.stays.is_some() {
                wrong.push(format!("{what}: {got} blocks, want {want}; {:?}", d.notes));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// The same for f2fs, whose mkfs refuses a device of over 16 TiB, and
    /// inside an LV that `--fit vda=fill-lv` grows.  One that is as big as
    /// its mkfs makes it keeps its size: the verdict says so, and fill-lv
    /// refuses it, as one that didn't fill its LV.
    #[test]
    fn a_filesystem_as_big_as_its_mkfs_makes_it_keeps_its_size() {
        const TIB: u64 = 1 << 40;
        let f2fs = |bytes: u64| {
            format!(
                r#"{{"type": "f2fs", "usage": "filesystem", "uuid": "0b0e2c6e-1111-4222-8333-444455558888", "label": null,
                     "block_size": 4096, "blocks": {}, "size_bytes": {bytes}, "sector_size": 512, "features": []}}"#,
                bytes / 4096
            )
        };
        let (c, d) = filled(&f2fs(10 * TIB), 10 * TIB, 8 * TIB);
        assert_eq!(
            (at(&c, &["blocks"]), at(&c, &["size_bytes"])),
            (1 << 32, 16 * TIB)
        );
        let note =
            "vda1: the f2fs stops at 16 TiB, the most mkfs.f2fs makes: 2 TiB of vda1 stays unused";
        assert_eq!((d.notes, d.stays), (vec![note.to_string()], None));
        let (c, d) = filled(&f2fs(16 * TIB), 16 * TIB, 8 * TIB);
        assert_eq!(at(&c, &["blocks"]), 1 << 32);
        let note =
            "vda1: the f2fs keeps its 16 TiB, the most mkfs.f2fs makes: 8 TiB of vda1 stays unused";
        assert_eq!(
            (d.notes, d.stays.as_deref()),
            (vec![note.to_string()], Some(note))
        );
        let max = u64::from(u32::MAX);
        let (c, d) = filled(&ext4_big(4096, max, "resize_inode", 0), max * 4096, 8 * TIB);
        assert_eq!(at(&c, &["blocks"]), max);
        let note = "vda1: the ext4 keeps its 16 TiB, the most mke2fs makes with the source's features (no 64bit): 8 TiB of vda1 stays unused";
        assert_eq!(
            (d.notes, d.stays.as_deref()),
            (vec![note.to_string()], Some(note))
        );

        // vda1 a PV with one LV of BYTES on all of it, holding FS; and a
        // disk 8 TiB bigger.
        let lvm = |fs: &str, bytes: u64| {
            let pv_bytes = bytes + EXT;
            let total = 2048 + pv_bytes / 512 + 34;
            let v = D::gpt(total)
                .part(1, 2048, pv_bytes / 512, &pv(), "")
                .vg(vg(
                    "vda1",
                    pv_bytes,
                    bytes / EXT,
                    &[("root", bytes / EXT, vec![0])],
                ))
                .dm(lv_dm("dm-0", "root", "vda1", bytes, fs))
                .mount_on("dm-0", "/", bytes, TIB)
                .build();
            (v, total * 512 + 8 * TIB)
        };
        let (v, size) = lvm(&ext4_big(4096, 9 << 28, "resize_inode", 448), 9 * TIB);
        let f = fit_by(&v, size, By::FillLv);
        assert!(f.problems.is_empty(), "{:?}", f.problems);
        let dm =
            f.v.as_ref()
                .unwrap()
                .at(&["storage", "dm_devices", "0"])
                .unwrap();
        assert_eq!(
            (at(dm, &["size_bytes"]), at(dm, &["content", "blocks"])),
            (17 * TIB, max)
        );
        assert!(
            f.disks[0]
                .notes
                .iter()
                .any(|n| n.starts_with("dm-0: the ext4 stops at 16 TiB, ")
                    && n.ends_with(": 1 TiB of dm-0 stays unused")),
            "{:?}",
            f.disks[0].notes
        );
        let (v, size) = lvm(&f2fs(16 * TIB), 16 * TIB);
        assert_eq!(
            lv_refused(&v, size),
            "vda -> /dev/sdb: --fit vda=fill-lv: the f2fs on vg0/root is as big as its mkfs makes it, so it keeps its size"
        );
    }

    #[test]
    fn ext_backups_are_in_groups_0_1_and_powers_of_3_5_7() {
        let sparse = ["sparse_super"];
        let with: Vec<u64> = (0..130).filter(|&g| ext_has_super(g, &sparse)).collect();
        assert_eq!(with, [0, 1, 3, 5, 7, 9, 25, 27, 49, 81, 125]);
        assert!((0..10).all(|g| ext_has_super(g, &[])));
    }

    #[test]
    fn a_shrunk_ext_gets_the_inodes_its_groups_have() {
        // fail-005: the partition (and so the ext4) loses 464835584 bytes.
        let blocks = 3_538_432;
        let root = blocks * 8;
        let total = 2048 + root + 34;
        let v = D::gpt(total)
            .part(1, 2048, root, &ext4_full(blocks, 2_000_000), "")
            .mount("vda1", blocks * 4096, 6 * GIB)
            .build();
        let (out, f) = fitted(&v, (total - 464_835_584 / 512) * 512, 9);
        let c = out
            .at(&["storage", "disks", "0", "partitions", "0", "content"])
            .unwrap();
        let n = at(c, &["blocks"]);
        let groups = n.div_ceil(32768);
        assert!(groups < 108, "{groups} groups");
        assert_eq!(at(c, &["inodes"]), groups * 32096);
        let argv = crate::load::commands::mke2fs("/dev/sdb1", c).join(" ");
        assert!(
            argv.contains(&format!("-N {} -g 32768 ", groups * 32096)),
            "{argv}"
        );
        let r = f.report().join("\n");
        assert!(r.contains(&format!("vda1: the ext4 keeps 32096 inodes a group: {groups} groups, {} inodes (was 3466368)", groups * 32096)), "{r}");
    }

    #[test]
    fn a_shrunk_ext_whose_inodes_in_use_dont_fit_is_refused() {
        let blocks = 3_538_432;
        let root = blocks * 8;
        let total = 2048 + root + 34;
        // 3.4 M inodes in use: the 105 groups' 3.37 M can't hold them.
        let ext = ext4_full(blocks, 2_000_000)
            .replace(r#""free_inodes": 3426368"#, r#""free_inodes": 60000"#);
        let v = D::gpt(total)
            .part(1, 2048, root, &ext, "")
            .mount("vda1", blocks * 4096, 6 * GIB)
            .build();
        let e = refused(&v, (total - 464_835_584 / 512) * 512, 9).is("inodes");
        assert!(e.contains("inodes in use"), "{e}");
    }

    /// Numbers no dump holds, in a damaged or edited layout: a problem, not
    /// a division by zero.
    #[test]
    fn sizes_of_0_are_refused() {
        let blocks = 20 * G / 8;
        let total = 2048 + 20 * G + 34;
        let smaller = (total - 2 * G) * 512;
        for (ty, size) in [("ext4", smaller), ("f2fs", smaller), ("xfs", smaller), ("ext4", (total + 2 * G) * 512)] {
            let c = if ty == "xfs" {
                xfs(blocks, blocks / 4)
            } else {
                ext4(blocks, Some(blocks / 2)).replace("ext4", ty)
            };
            let c = c.replace(r#""block_size": 4096"#, r#""block_size": 0"#);
            let v = D::gpt(total)
                .part(1, 2048, 20 * G, &c, "")
                .mount("vda1", blocks * 4096, 6 * GIB)
                .build();
            let e = refused(&v, size, 50).is("other");
            assert!(e.contains("doesn't give the block size of the") && e.contains("on vda1"), "{ty}: {e}");
        }
        // The largest, another one, and one that only its bytes give.
        for (n, sectors) in [(1, 0), (2, 0), (2, 1)] {
            let mut d = D::gpt(total)
                .part(1, 2048, 1, &ext4_on(8, 0), "")
                .part(2, 4096, 1, &ext4_on(8, 0), "");
            if n == 2 {
                d.parts[0] = d.parts[0].replace(r#""sectors": 1,"#, &format!(r#""sectors": {},"#, 10 * G));
            } else {
                d.parts[0] = d.parts[0].replace(r#""sectors": 1,"#, r#""sectors": 0,"#);
            }
            d.parts[1] = if sectors == 0 {
                d.parts[1].replace(r#""sectors": 1,"#, r#""sectors": 0,"#)
            } else {
                d.parts[1].replace(r#""sectors": 1,"#, "").replace(r#""size_bytes": 512,"#, r#""size_bytes": 511,"#)
            };
            let e = refused(&d.build(), smaller, 50).is("other");
            assert!(e.contains(&format!("gives partition {n} a size of 0")), "{e}");
        }
    }

    #[test]
    fn growth_is_capped_by_pct_and_by_room() {
        let (total, d) = one_root(16 * GIB);
        let v = d.build();
        let root = 20 * G;
        // 10% of 20 GiB is 2 GiB, and there are 16 GiB to grow into.
        let (out, f) = fitted(&v, (total + 16 * G) * 512, 10);
        assert_eq!(geom(&out)[0], (1, 2048, root + 2 * G));
        assert_eq!(
            at(
                &out,
                &[
                    "storage",
                    "disks",
                    "0",
                    "partitions",
                    "0",
                    "content",
                    "blocks"
                ]
            ),
            (root + 2 * G) / 8
        );
        assert!(
            f.disks[0].fits.is_empty(),
            "nothing shrinks, so there's nothing to check"
        );
        // The 14 GiB PCT held it back from is said to stay unused, as it is
        // without the flag.
        assert!(
            f.disks[0]
                .notes
                .iter()
                .any(|n| n == "the target is bigger; the extra 14 GiB stays unused"),
            "{:?}",
            f.disks[0].notes
        );
        assert!(
            f.report()
                .iter()
                .any(|l| l.contains("the extra 14 GiB stays unused")),
            "{:?}",
            f.report()
        );
        // Room first: one GiB of disk, where 10% would allow two.
        let (out, _) = fitted(&v, (total + G) * 512, 10);
        assert_eq!(geom(&out)[0], (1, 2048, root + G));
        // Less than a MiB to grow into: the extra stays unused.
        let (out, f) = fitted(&v, (total + 1024) * 512, 10);
        assert_eq!(geom(&out), geom(&v));
        assert!(
            f.disks[0].notes[0].contains("doesn't grow"),
            "{:?}",
            f.disks[0].notes
        );
    }

    /// A GPT whose tail past its last usable LBA is FreeBSD's 40 sectors,
    /// not 33 (ghostbsd26-af1ea92d38c793c9, freebsd15-1401ca62724b2d49): a
    /// bigger target keeps it (writetable::gpt_last_kept), so the last
    /// usable LBA moves by the growth and the largest grows no further; a
    /// smaller one ends at its backup entries, as before.
    #[test]
    fn a_bigger_gpt_keeps_the_sources_tail() {
        let root = 20 * G;
        let total = 2048 + root + 41;
        let mut v = D::gpt(total)
            .part(1, 2048, root, &ext4_on(root, 4 * GIB), "")
            .mount("vda1", 20 * GIB, 16 * GIB)
            .build();
        let lu: Vec<String> = ["storage", "disks", "0", "partition_table", "last_usable_lba"]
            .iter()
            .map(ToString::to_string)
            .collect();
        set_path(&mut v, &lu, (total - 41).into()).unwrap();
        let last = |out: &Value| {
            at(out, &["storage", "disks", "0", "partition_table", "last_usable_lba"])
        };
        // 16 GiB less 4 sectors more: 40 sectors of tail leave 16 GiB less
        // 3 sectors past the root, so it grows by 16 GiB less a MiB; with
        // 33 it would have grown by 16 GiB, into the kept tail.
        let grow = 16 * G - 4;
        let (out, f) = fitted(&v, (total + grow) * 512, 100);
        assert_eq!(f.disks[0].old_last, total - 41);
        assert_eq!(f.disks[0].new_last, total - 41 + grow);
        assert_eq!(last(&out), total - 41 + grow);
        assert_eq!(geom(&out)[0], (1, 2048, root + 16 * G - 2048));
        assert!(2048 + root + 16 * G - 2048 - 1 <= f.disks[0].new_last);
        // The usual 33: as before, the backup entries' start.
        let (total33, d) = one_root(4 * GIB);
        let (out, f) = fitted(&d.build(), (total33 + grow) * 512, 100);
        assert_eq!(f.disks[0].new_last, total33 + grow - 34);
        assert_eq!(last(&out), total33 + grow - 34);
        // Smaller: the backup entries' start, as before this rule.
        let (_, f) = fitted(&v, (total - G) * 512, 100);
        assert_eq!(f.disks[0].new_last, total - G - 34);
    }

    /// The fit of V onto a target of SIZE bytes as BY asks (`--fit`).
    fn fit_by(v: &Value, size: u64, by: By) -> Fit {
        fit_each(v, &[(one_target(size).remove(0), by)])
    }

    /// `--fit SRC=fill` (J16): the largest takes the whole extra, past any
    /// percentage; `--fit SRC=PCT` goes to 99; a shrink goes as far as the
    /// data lets it, and its texts name the flag given.
    #[test]
    fn fill_and_a_disks_own_percentage() {
        let (total, d) = one_root(4 * GIB);
        let v = d.build();
        let root = 20 * G;
        // 30 GiB more: 150 % of the root, more than any percentage.
        let f = fit_by(&v, (total + 30 * G) * 512, By::Fill);
        assert!(f.problems.is_empty(), "{:?}", f.problems);
        assert_eq!(geom(f.v.as_ref().unwrap())[0], (1, 2048, root + 30 * G));
        assert_eq!((f.disks[0].unused_bytes, f.disks[0].by), (0, By::Fill));
        assert!(
            f.report()[0].starts_with("vda -> /dev/sdb: fitted with --fit vda=fill: "),
            "{:?}",
            f.report()
        );
        assert!(
            f.disks[0].notes.iter().all(|n| !n.contains("unused")),
            "{:?}",
            f.disks[0].notes
        );
        // --fit vda=99 stops at 99 % of it, the rest said to stay unused.
        let f = fit_by(&v, (total + 30 * G) * 512, By::Pct(99));
        let grown = root * 99 / 100 / 2048 * 2048;
        assert_eq!(geom(f.v.as_ref().unwrap())[0], (1, 2048, root + grown));
        assert!(f.disks[0].unused_bytes > 0);
        assert!(f.report()[0].contains("fitted with --fit vda=99: "));
        // A shrink of 14 GiB of the 20 (70 %): 16 GiB used, 4 free, so the
        // data doesn't fit, whatever the flag; fill says so, never a
        // percentage.
        let small = (total - 14 * G) * 512;
        let e = fit_by(&v, small, By::Fill);
        assert_eq!(e.problems[0].code, ProblemCode::DataWontFit, "{:?}", e.problems);
        // 4 GiB used of 20 (16 free): 14 GiB out needs 15 free, and has it.
        let (total, d) = one_root(16 * GIB);
        let v = d.build();
        let small = (total - 14 * G) * 512;
        // --fit-largest stops at 50 %; the disk's own --fit takes 70.
        let e = fit_by(&v, small, By::Pct(69));
        assert_eq!(e.problems[0].code, ProblemCode::FitOverPct);
        assert!(
            e.problems[0].text.starts_with("vda -> /dev/sdb: --fit vda=69: vda1 would have to shrink by 14 GiB of its 20 GiB, more than 69%"),
            "{}",
            e.problems[0].text
        );
        for by in [By::Pct(70), By::Pct(99), By::Fill] {
            let f = fit_by(&v, small, by);
            assert!(f.problems.is_empty(), "{by:?}: {:?}", f.problems);
            assert_eq!(geom(f.v.as_ref().unwrap())[0], (1, 2048, root - 14 * G), "{by:?}");
            assert_eq!(f.disks[0].fits[0].shrink, 14 * GIB);
        }
        // A refusal in fit's words names the flag given: --fit, never
        // --fit-largest, which wasn't.
        let blind = D::gpt(total)
            .part(1, 2048, 20 * G, &ext4(20 * G / 8, None), "")
            .build();
        let e = fit_by(&blind, (total - M) * 512, By::Fill);
        assert_eq!(e.problems[0].code, ProblemCode::DataUnknown);
        assert!(
            e.problems.iter().all(|p| !p.text.contains("--fit-largest")),
            "{:?}",
            e.problems
        );
        // --fit-largest's own texts are as they were.
        let e = fit(&blind, &one_target((total - M) * 512), 50);
        assert!(e.problems[0].text.contains("--fit-largest"), "{:?}", e.problems);
    }

    /// `fitted_already`'s test (`wrote`): a table a fit wrote at 51 to 99 %,
    /// or with fill, is recognised as this layout's, with the least flag
    /// that writes it (RT10n).
    #[test]
    fn a_table_fitted_by_fit_is_recognised() {
        let (total, d) = one_root(16 * GIB);
        let v = d.build();
        let t = |size: u64| one_target(size).remove(0);
        let sectors = |x: &Value| -> Vec<(u32, u64, u64)> {
            geom(x)
                .into_iter()
                .map(|(n, s, l)| (n as u32, s, l))
                .collect()
        };
        // A shrink of 14 GiB of the 20: 70 %, past --fit-largest's 50.
        let small = (total - 14 * G) * 512;
        let f = fit_by(&v, small, By::Pct(80));
        let have = sectors(f.v.as_ref().unwrap());
        assert_eq!(wrote(&v, &t(small), &have), Some((1, -14 * G as i64, By::Pct(70))));
        // Grown by 30 GiB, 150 % of the root: fill alone writes it.
        let big = (total + 30 * G) * 512;
        let f = fit_by(&v, big, By::Fill);
        let have = sectors(f.v.as_ref().unwrap());
        assert_eq!(wrote(&v, &t(big), &have), Some((1, 30 * G as i64, By::Fill)));
        // Grown by 99 % of it: that percentage, and no other.
        let f = fit_by(&v, big, By::Pct(99));
        let have = sectors(f.v.as_ref().unwrap());
        let grown = (20 * G * 99 / 100 / 2048 * 2048) as i64;
        assert_eq!(wrote(&v, &t(big), &have), Some((1, grown, By::Pct(99))));
        // Grown by 60 %: 60.
        let f = fit_by(&v, big, By::Pct(60));
        let have = sectors(f.v.as_ref().unwrap());
        assert_eq!(wrote(&v, &t(big), &have).map(|w| w.2), Some(By::Pct(60)));
        // The source's own table on that disk is no fit's.
        assert_eq!(wrote(&v, &t(big), &sectors(&v)), None);
    }

    /// `sizes[].grow`: fill's new size for a bigger disk, or why it can't
    /// grow; none for a smaller one.
    #[test]
    fn the_verdict_says_how_far_fill_grows() {
        let (total, d) = one_root(16 * GIB);
        let v = d.build();
        let z = verdict(&v, "vda", "sdb", (total + 30 * G) * 512);
        assert_eq!(z.verdict, "bigger");
        assert_eq!(
            z.grow,
            Some(Grow {
                possible: true,
                to_bytes: Some(50 * GIB),
                why: None,
                mount_stays: None,
                unused_bytes: 0,
                lv: None,
            })
        );
        let j = z.to_json();
        assert_eq!(j.at(&["grow", "mount_stays"]), Some(&Value::Null));
        // No LVM: no grow.lv.
        assert_eq!(j.at(&["grow", "lv"]), Some(&Value::Null));
        assert_eq!(j.at(&["grow", "unused_bytes"]).and_then(Value::as_u64), Some(0));
        // 150 % is past every percentage: no fit_pct uses the whole extra.
        assert_eq!(z.fit_pct, None);
        // 10 GiB more: 50 %, so --fit vda=50 does, and fill comes to the same.
        let z = verdict(&v, "vda", "sdb", (total + 10 * G) * 512);
        assert_eq!((z.fit_pct, z.new_bytes), (Some(50), Some(30 * GIB)));
        assert_eq!(z.grow.as_ref().and_then(|g| g.to_bytes), Some(30 * GIB));
        let j = z.to_json();
        assert_eq!(j.at(&["grow", "possible"]).and_then(Value::as_bool), Some(true));
        // Less than a MiB more: nothing grows, and fit says why.
        let z = verdict(&v, "vda", "sdb", (total + 1024) * 512);
        let g = z.grow.unwrap();
        assert!(!g.possible && g.to_bytes.is_none());
        assert!(g.why.unwrap().contains("less than 1 MiB"));
        // Smaller: no grow.
        let z = verdict(&v, "vda", "sdb", (total - G) * 512);
        assert_eq!((z.verdict, &z.grow), ("smaller", &None));
        assert!(z.to_json().get("grow").is_some_and(Value::is_null));
        // A shrink of 70 %, its data fitting: smaller since RT10n, at 70.
        let z = verdict(&v, "vda", "sdb", (total - 14 * G) * 512);
        assert_eq!((z.verdict, z.fit_pct, z.data_fits, z.fill), ("smaller", Some(70), Some(true), false));
    }

    /// A shrink past 99 % whose data fits: no percentage reaches it, and
    /// `--fit SRC=fill` takes it, so the verdict is smaller with `fill`
    /// (the data decides), never `beyond_limit`.  Past the data, it is
    /// `data_wont_fit`.
    #[test]
    fn a_shrink_past_every_percentage_is_fills() {
        // A 1000 GiB root holding 1 GiB.
        let root = 1000 * G;
        let total = 2048 + root + 34;
        let v = D::gpt(total)
            .part(1, 2048, root, &ext4_on(root, 999 * GIB), "")
            .mount("vda1", root * 512, GIB)
            .build();
        // 995 GiB out of the 1000: 99.5 %.
        let small = (total - 995 * G) * 512;
        let z = verdict(&v, "vda", "sdb", small);
        assert_eq!((z.verdict, z.fit_pct, z.fill, z.data_fits), ("smaller", None, true, Some(true)), "{z:?}");
        assert!(z.change_pct.is_some_and(|c| c > 99.0), "{z:?}");
        assert!(z.new_bytes.is_some() && z.most_bytes.is_some());
        let j = z.to_json();
        assert_eq!(j.get("fill").and_then(Value::as_bool), Some(true));
        assert_eq!(j.get("fit_pct"), Some(&Value::Null));
        // And --fit vda=fill writes it: the plan the screen runs agrees.
        let f = fit_by(&v, small, By::Fill);
        assert!(f.problems.is_empty(), "{:?}", f.problems);
        // Holding 99 GiB instead, the data doesn't fit at any flag.
        let full = D::gpt(total)
            .part(1, 2048, root, &ext4_on(root, GIB), "")
            .mount("vda1", root * 512, 999 * GIB)
            .build();
        let z = verdict(&full, "vda", "sdb", small);
        assert_eq!((z.verdict, z.fill, z.data_fits), ("data_wont_fit", false, Some(false)), "{z:?}");
    }

    /// Fill on an MBR disk past an entry's reach: possible, and the room
    /// it still leaves unused said, so a screen doesn't claim the disk is
    /// filled.
    #[test]
    fn the_grow_says_what_an_mbr_leaves_unused() {
        let root = 3_774_873_600;
        let total = 2048 + root;
        let v = D::mbr(total)
            .part(1, 2048, root, &ext4_on(root, 512 * GIB), "")
            .mount("vda1", root * 512, 256 * GIB)
            .build();
        let z = verdict(&v, "vda", "sdb", 4 << 40);
        let g = z.grow.unwrap();
        assert!(g.possible && g.unused_bytes > 0 && g.mount_stays.is_none(), "{g:?}");
    }

    #[test]
    fn mbr_growth_stops_where_a_partition_entry_does() {
        // An MBR partition reaching most of the way to the 32-bit limit: a
        // 4 TiB target has room for half of it again, and an MBR entry
        // hasn't, so the fit stops at the last sector one can hold.
        let root = 3_774_873_600;
        let total = 2048 + root;
        let v = D::mbr(total)
            .part(1, 2048, root, &ext4_on(root, 512 * GIB), "")
            .mount("vda1", root * 512, 256 * GIB)
            .build();
        let (out, f) = fitted(&v, 4 << 40, 50);
        let (number, start, sectors) = geom(&out)[0];
        assert_eq!((number, start), (1, 2048));
        assert_eq!(
            start + sectors - 1,
            MBR_LAST,
            "it grows to the last sector an entry reaches"
        );
        assert_eq!(
            at(
                &out,
                &[
                    "storage",
                    "disks",
                    "0",
                    "partitions",
                    "0",
                    "content",
                    "blocks"
                ]
            ),
            sectors / 8
        );
        // And the 2 TiB it couldn't take is said to stay unused.
        assert!(
            f.disks[0]
                .notes
                .iter()
                .any(|n| n.contains("the extra 2 TiB stays unused")),
            "{:?}",
            f.disks[0].notes
        );
        // A partition already at the limit doesn't grow at all.
        let v = D::mbr(MBR_LAST + 1)
            .part(1, 2048, MBR_LAST - 2047, &ext4_on(MBR_LAST - 2047, GIB), "")
            .build();
        let (out, f) = fitted(&v, 4 << 40, 50);
        assert_eq!(geom(&out), geom(&v));
        assert!(
            f.disks[0]
                .notes
                .iter()
                .any(|n| n.contains("an MBR partition entry reaches no further")),
            "{:?}",
            f.disks[0].notes
        );
    }

    #[test]
    fn a_table_short_of_the_disks_end() {
        // A disk grown without moving its GPT: its last usable sector says
        // nothing about how much smaller the target is, and on a target
        // bigger by less than the table's own tail there's no room at all.
        let root = 20 * G;
        let total = 2048 + root + 20 * G + 34;
        let v = D::gpt(total)
            .short(20 * G)
            .part(1, 2048, root, &ext4_on(root, GIB), "")
            .build();
        let (out, f) = fitted(&v, (total - 4 * G) * 512, 10);
        assert_eq!(geom(&out), geom(&v));
        let notes = f.disks[0].notes.join("; ");
        assert!(notes.contains("no partition changes"), "{notes}");
        assert!(
            notes.contains("only 4 GiB of the source's unused space is gone"),
            "{notes}"
        );
        // The same table with its last partition run into the tail, on a
        // target 16 sectors bigger: nothing past it to grow into.
        let v = D::gpt(total)
            .part(1, 2048, total - 2048, &ext4_on(root, GIB), "")
            .build();
        let (out, f) = fitted(&v, (total + 16) * 512, 10);
        assert_eq!(geom(&out), geom(&v));
        assert!(
            f.disks[0]
                .notes
                .iter()
                .any(|n| n.contains("less than 1 MiB to grow into")),
            "{:?}",
            f.disks[0].notes
        );
    }

    #[test]
    fn a_moved_fat_is_told_where_it_now_starts() {
        // mkfs.fat -h writes the partition's first sector into the BPB, so
        // a FAT after the largest partition has to be given the new one.
        let root = 20 * G;
        let esp = 512 * M;
        let total = 2048 + root + esp + 34;
        let start = 2048 + root;
        let d = |hidden: u64| {
            D::gpt(total)
                .part(1, 2048, root, &ext4_on(root, 8 * GIB), "")
                .part(2, start, esp, &vfat(hidden), "")
                .mount("vda1", 20 * GIB, 4 * GIB)
        };
        let src = d(start).build();
        let (out, _) = fitted(&src, (total - G) * 512, 10);
        assert_eq!(geom(&out)[1], (2, start - G, esp));
        assert_eq!(
            at(
                &out,
                &[
                    "storage",
                    "disks",
                    "0",
                    "partitions",
                    "1",
                    "content",
                    "hidden_sectors"
                ]
            ),
            start - G
        );
        // Nothing else about it changes, identifiers and all.
        for k in ["uuid", "label", "fat_bits", "reserved_sectors", "media"] {
            let p = ["storage", "disks", "0", "partitions", "1", "content", k];
            assert_eq!(src.at(&p), out.at(&p), "{k}");
        }
        // One that records no start keeps that: it says nothing about where
        // the partition is.
        let (out, _) = fitted(&d(0).build(), (total - G) * 512, 10);
        assert_eq!(
            at(
                &out,
                &[
                    "storage",
                    "disks",
                    "0",
                    "partitions",
                    "1",
                    "content",
                    "hidden_sectors"
                ]
            ),
            0
        );
        // One recording something else isn't a start the fit can mend.
        assert!(
            refused(&d(1).build(), (total - G) * 512, 10)
                .is("fat_start")
                .contains("records sector 1 as its first, not its own start")
        );
    }

    #[test]
    fn a_two_group_stub_has_to_hold_the_log() {
        // mkfs.xfs puts the internal log in allocation group agcount/2,
        // which is the last of two: a stub too small for the log as well is
        // left out, as a stub under the minimum already is.
        let ag = 4 * GIB / 4096;
        let root = 8 * G;
        let total = 2048 + root + 34;
        let v = D::gpt(total)
            .part(1, 2048, root, &xfs(2 * ag, ag), "")
            .mount("vda1", 8 * GIB, GIB)
            .build();
        let blocks = |out: &Value| {
            at(
                out,
                &[
                    "storage",
                    "disks",
                    "0",
                    "partitions",
                    "0",
                    "content",
                    "blocks",
                ],
            )
        };
        let groups = |out: &Value| {
            at(
                out,
                &[
                    "storage",
                    "disks",
                    "0",
                    "partitions",
                    "0",
                    "content",
                    "ag_count",
                ],
            )
        };
        // 20 MiB of a second group: past the 16 MiB minimum, and short of
        // that again plus the 10 MiB log, so the group goes.
        let (out, _) = fitted(&v, (total - 4076 * M) * 512, 50);
        assert_eq!((blocks(&out), groups(&out)), (ag, 1));
        // 40 MiB of it holds the log and its own headers.
        let (out, _) = fitted(&v, (total - 4056 * M) * 512, 50);
        assert_eq!((blocks(&out), groups(&out)), (ag + 10240, 2));
    }

    /// mut-5's fix: an XFS whose stub would leave it one group, which
    /// mkfs.xfs makes only under fstests' variables (a log under 64 MiB, as
    /// above), keeps its whole size as two groups of half each instead.
    /// Every other size is fitted as before.
    #[test]
    fn a_one_group_xfs_with_a_full_log_is_two_half_groups() {
        let ag = 4 * GIB / 4096;
        let root = 16 * G;
        let total = 2048 + root + 34;
        let src = |su: u64| {
            D::gpt(total)
                .part(
                    1,
                    2048,
                    root,
                    &xfs(4 * ag, ag)
                        .replace(r#""log_blocks": 2560"#, r#""log_blocks": 16384"#)
                        .replace(
                            r#""features""#,
                            &format!(r#""stripe_unit": {su}, "stripe_width": {}, "features""#, su * 2),
                        ),
                    "",
                )
                .mount("vda1", 16 * GIB, GIB)
                .build()
        };
        let c = |out: &Value, k: &str| {
            at(
                out,
                &["storage", "disks", "0", "partitions", "0", "content", k],
            )
        };
        // One group and 40 MiB: short of the 16 MiB minimum plus the 64 MiB
        // log, so that stub would go (mut-5's x5).
        let (out, f) = fitted(&src(0), (total - (root - 4 * G - 40 * M)) * 512, 90);
        let blocks = c(&out, "blocks");
        assert!(blocks > ag && blocks < ag + 80 * M / 8, "{blocks}");
        assert_eq!(
            (c(&out, "ag_blocks"), c(&out, "ag_count")),
            (blocks.div_ceil(2), 2)
        );
        assert!(
            f.disks[0].notes.iter().any(|n| n.contains("allocation groups are made")),
            "{:?}",
            f.disks[0].notes
        );
        let cmd = crate::load::commands::mkfs_xfs("/dev/vdb1", out.at(&["storage", "disks", "0", "partitions", "0", "content"]).unwrap(), None).join(" ");
        assert!(
            cmd.starts_with("mkfs.xfs ")
                && cmd.contains(&format!(
                    "-d size={},agsize={}",
                    blocks * 4096,
                    blocks.div_ceil(2) * 4096
                )),
            "{cmd}"
        );
        // With a stripe unit, the group is a whole number of them.
        let (out, _) = fitted(&src(64), (total - (root - 4 * G - 40 * M)) * 512, 90);
        let (b, a) = (c(&out, "blocks"), c(&out, "ag_blocks"));
        assert!(a % 64 == 0 && a >= b.div_ceil(2) && a < b, "{a} {b}");
        assert_eq!(c(&out, "ag_count"), 2);
        // Control (x5c): one group and 400 MiB is two groups of the source's
        // size, as before.
        let (out, f) = fitted(&src(0), (total - (root - 4 * G - 400 * M)) * 512, 90);
        assert_eq!((c(&out, "ag_blocks"), c(&out, "ag_count")), (ag, 2));
        assert!(!f.disks[0].notes.iter().any(|n| n.contains("allocation groups are made")));
    }

    /// mut-5, the narrower shapes: an XFS fitted to exactly one of the
    /// source's groups is two halves where the last can hold the log, and
    /// where no two groups can hold it (a large log), one group with no
    /// fstests' variables is refused at plan time, not left to mkfs.xfs
    /// after the partition stage.
    #[test]
    fn a_one_group_xfs_halves_cant_hold_is_refused() {
        let ag = 2 * GIB / 4096;
        let root = 8 * G;
        let total = 2048 + root + 34;
        let src = |log: u64| {
            D::gpt(total)
                .part(
                    1,
                    2048,
                    root,
                    &xfs(4 * ag, ag)
                        .replace(r#""log_blocks": 2560"#, &format!(r#""log_blocks": {log}"#)),
                    "",
                )
                .mount("vda1", 8 * GIB, 64 * MIB)
                .build()
        };
        let c = |out: &Value, k: &str| {
            at(
                out,
                &["storage", "disks", "0", "partitions", "0", "content", k],
            )
        };
        let big_log = 1536 * MIB / 4096;
        let log_64m = 64 * MIB / 4096;
        // One group and 20 MiB with a 1.5 GiB log: the stub goes, and two
        // halves of 1 GiB and 10 MiB can't hold the log.
        let r = refused(&src(big_log), (total - (root - 2 * G - 20 * M)) * 512, 90);
        assert!(
            r.is("xfs_ag").contains("would be one allocation group of 2 GiB with an internal log of"),
        );
        // Exactly one group, the same log: refused too.
        let r = refused(&src(big_log), (total - (root - 2 * G)) * 512, 90);
        assert!(r.is("xfs_ag").contains("would be one allocation group of 2 GiB"));
        // Exactly one group with a 64 MiB log: two halves.
        let (out, f) = fitted(&src(log_64m), (total - (root - 2 * G)) * 512, 90);
        assert_eq!(
            (c(&out, "blocks"), c(&out, "ag_blocks"), c(&out, "ag_count")),
            (ag, ag / 2, 2)
        );
        assert!(
            f.disks[0].notes.iter().any(|n| n.contains("allocation groups are made")),
            "{:?}",
            f.disks[0].notes
        );
        // Control: a 10 MiB log is fstests' case, made as one group.
        let (out, _) = fitted(&src(2560), (total - (root - 2 * G)) * 512, 90);
        assert_eq!((c(&out, "ag_blocks"), c(&out, "ag_count")), (ag, 1));
    }

    /// The same XFS with its 1.5 GiB log on a device of its own (the dump's
    /// log external, on the device its `xfs_external_logs` names, which
    /// mkfs.xfs is given as -l logdev=): no group holds the log, so the
    /// halves of one group need hold none, and it is two halves, not
    /// refused ("the last couldn't hold the log" was false there): fitted
    /// to exactly one of its groups, or to one and 100 MiB.  A stripe unit
    /// that leaves no two groups is refused, saying so.  One whose log
    /// device the dump doesn't name gets an internal log from mkfs.xfs, so
    /// it is refused as the internal one is.
    #[test]
    fn a_one_group_xfs_with_its_log_on_its_own_device_is_two_halves() {
        let ag = 2 * GIB / 4096;
        let root = 8 * G;
        let total = 2048 + root + 34;
        let with_log = |log: u64, log_device: &str, su: u64| {
            let mut v = D::gpt(total)
                .part(
                    1,
                    2048,
                    root,
                    &xfs(4 * ag, ag).replace(
                        r#""log_blocks": 2560"#,
                        &format!(
                            r#""log_blocks": {}, "log_internal": false, "stripe_unit": {su}, "stripe_width": {su}"#,
                            log / 4096
                        ),
                    ),
                    "",
                )
                .mount("vda1", 8 * GIB, 64 * MIB)
                .build();
            let logs = format!(
                r#"[{{"filesystem_uuid": "0b0e2c6e-1111-4222-8333-444455557777", "filesystem_device": "vda1", "log_device": {log_device}, "logdev_option": null}}]"#
            );
            let s = v.at_mut(&["storage"]).unwrap();
            s.put("xfs_external_logs", crate::json::parse(&logs).unwrap());
            v
        };
        let src = |log_device: &str, su: u64| with_log(1536 * MIB, log_device, su);
        let c = |out: &Value, k: &str| {
            at(
                out,
                &["storage", "disks", "0", "partitions", "0", "content", k],
            )
        };
        // Exactly one group: two of 1 GiB, which mkfs.xfs makes with its
        // log on vdb1.
        let (out, f) = fitted(&src(r#""vdb1""#, 0), (total - (root - 2 * G)) * 512, 90);
        assert_eq!(
            (c(&out, "blocks"), c(&out, "ag_blocks"), c(&out, "ag_count")),
            (ag, ag / 2, 2)
        );
        let notes = &f.disks[0].notes;
        let made = |n: &String| n.contains("allocation groups are made");
        assert!(notes.iter().any(made), "{notes:?}");
        let content = out.at(&["storage", "disks", "0", "partitions", "0", "content"]);
        let cmd = crate::load::commands::mkfs_xfs("/dev/sdb1", content.unwrap(), Some("/dev/sdc1"));
        let cmd = cmd.join(" ");
        assert!(
            cmd.starts_with("mkfs.xfs ")
                && cmd.contains(&format!("-d size={},agsize={}", 2 * GIB, GIB))
                && cmd.contains("logdev=/dev/sdc1"),
            "{cmd}"
        );
        // A 32 MiB log there is fstests' case, as an internal one is: made as
        // one group.
        let small = with_log(32 * MIB, r#""vdb1""#, 0);
        let (out, _) = fitted(&small, (total - (root - 2 * G)) * 512, 90);
        assert_eq!((c(&out, "ag_blocks"), c(&out, "ag_count")), (ag, 1));
        // One group and 100 MiB: two of about half.
        let more = (total - (root - 2 * G - 100 * M)) * 512;
        let (out, _) = fitted(&src(r#""vdb1""#, 0), more, 90);
        let blocks = c(&out, "blocks");
        assert_eq!(blocks, ag + 100 * MIB / 4096);
        assert_eq!(
            (c(&out, "ag_blocks"), c(&out, "ag_count")),
            (blocks.div_ceil(2), 2)
        );
        // A stripe unit of 2 GiB: no two groups, refused for that.
        let r = refused(&src(r#""vdb1""#, ag), (total - (root - 2 * G)) * 512, 90);
        assert!(
            r.is("xfs_ag").contains("would be one allocation group of 2 GiB, which mkfs.xfs refuses (\"at least 2 superblocks\"), and as two groups in whole stripe units of 2 GiB the last would be under 16 MiB"),
        );
        // No log device in the dump: mkfs.xfs makes an internal log of 1.5
        // GiB, which no half holds.
        let r = refused(&src("null", 0), (total - (root - 2 * G)) * 512, 90);
        assert!(
            r.is("xfs_ag")
                .contains("would be one allocation group of 2 GiB with an internal log of 1.5 GiB, which mkfs.xfs refuses (\"at least 2 superblocks\"), and as two groups the last couldn't hold the log"),
        );
    }

    #[test]
    fn a_filesystem_smaller_than_its_partition_keeps_its_slack() {
        // An installer's XFS a GiB smaller than the partition it was made in.
        let root = 20 * G;
        let total = 2048 + root + 34;
        let blocks = (root - G) / 8;
        let v = D::gpt(total)
            .part(1, 2048, root, &xfs(blocks, blocks / 4), "")
            .mount("vda1", 19 * GIB, 2 * GIB)
            .build();
        let (out, _) = fitted(&v, (total - G) * 512, 20);
        // It loses the GiB the partition lost, and keeps the slack.
        assert_eq!(
            at(
                &out,
                &[
                    "storage",
                    "disks",
                    "0",
                    "partitions",
                    "0",
                    "content",
                    "blocks"
                ]
            ),
            blocks - G / 8
        );
        // Growing, a filesystem with slack keeps its size.
        let (out, f) = fitted(&v, (total + G) * 512, 20);
        assert_eq!(
            at(
                &out,
                &[
                    "storage",
                    "disks",
                    "0",
                    "partitions",
                    "0",
                    "content",
                    "blocks"
                ]
            ),
            blocks
        );
        assert!(
            f.disks[0]
                .notes
                .iter()
                .any(|n| n.contains("keeps that size")),
            "{:?}",
            f.disks[0].notes
        );
        assert!(f.disks[0].stays.as_deref().is_some_and(|x| x.contains("keeps that size")));
    }

    /// Audit 2026-12-14 fit-2: a filesystem that did fill its device, but for
    /// what its mkfs can't use, grows with it (layload.md: "one that filled its
    /// container fills it again"): short of the partition's end by part of a
    /// block (a cloud image's root after growpart), or by the last block group
    /// mke2fs leaves out.  The block counts are mke2fs 1.47.2's own for those
    /// sizes.
    #[test]
    #[ignore = "fit-2: --fit does not regrow a filesystem that filled its device to whole blocks"]
    fn a_filesystem_that_filled_its_device_to_whole_blocks_grows() {
        // A group of 32768 blocks of 4 KiB: more than that left over after
        // a fill is a filesystem that didn't grow.
        const GROUP: u64 = 128 << 20;
        let mut wrong = vec![];
        let e = |blocks: u64| ext4(blocks, Some(blocks / 2));
        // (what, the partition's start and sectors, the filesystem, its blocks)
        for (what, start, sectors, content, blocks) in [
            ("ext4, aligned (control)", 227_328, 41_715_672, e(5_214_459), 5_214_459),
            ("ext4, 3584 bytes short (growpart)", 227_328, 41_715_679, e(5_214_459), 5_214_459),
            ("XFS, 3584 bytes short (growpart)", 227_328, 41_715_679, xfs(5_214_459, 1_303_615), 5_214_459),
            ("ext4, 1 MiB short (8193 MiB)", 2048, 8193 * M, e(2_097_152), 2_097_152),
        ] {
            let total = start + sectors + 33;
            let v = D::gpt(total)
                .part(1, start, sectors, &content, "")
                .mount("vda1", blocks * 4096, blocks * 2048)
                .build();
            let f = fit_by(&v, (total + 30 * G) * 512, By::Fill);
            assert!(f.problems.is_empty(), "{what}: {:?}", f.problems);
            let out = f.v.as_ref().unwrap();
            let grown = geom(out)[0].2;
            assert_eq!(grown, sectors + 30 * G, "{what}");
            let got = at(out, &["storage", "disks", "0", "partitions", "0", "content", "blocks"]);
            if grown * 512 - got * 4096 >= GROUP {
                wrong.push(format!(
                    "{what}: the partition grows to {grown} sectors, the filesystem stays at {got} blocks: {:?}",
                    f.disks[0].notes
                ));
            }
        }
        // The same for fill-lv: a 10372 MiB LV holds a 10368 MiB ext4.
        let fs = |bytes: u64| ext4(bytes / 4096 - 1024, Some(bytes / 8192));
        let (d, n) = lv_disk(&fs, "root", "/", false, 2270);
        assert_eq!(n * EXT, 10372 << 20);
        let f = fit_by(&d.build(), LV_BIGGER, By::FillLv);
        if !f.problems.is_empty() {
            wrong.push(format!("fill-lv, 4 MiB short (10372 MiB LV): {:?}", f.problems));
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    #[test]
    fn every_other_stack_is_refused() {
        let root = 20 * G;
        let total = 2048 + root + 34;
        let smaller = (total - M) * 512;
        let case = |content: &str| {
            let v = D::gpt(total).part(1, 2048, root, content, "").build();
            refused(&v, smaller, 50)
        };
        assert!(case(&swap()).is("swap").contains("holds swap"));
        assert!(
            case(r#"{"type": "linux_raid_member", "uuid": "a"}"#)
                .is("member")
                .contains("md array's member")
        );
        assert!(
            case(r#"{"type": "zfs_member", "label": "rpool"}"#)
                .is("member")
                .contains("ZFS pool's member")
        );
        assert!(
            case(r#"{"type": "bcachefs", "uuid": "a"}"#)
                .is("fs_unsupported")
                .contains("isn't one it resizes")
        );
        assert!(
            case(r#"{"type": "vfat", "uuid": "1234-ABCD"}"#)
                .is("fs_unsupported")
                .contains("isn't one it resizes")
        );
        assert!(case("null").is("other").contains("nothing is on"));
        // btrfs over two devices.
        let v = D::gpt(total)
            .part(1, 2048, root, &btrfs(root * 512), "")
            .build();
        let two = crate::json::parse(&v.compact().replace(
            r#""btrfs":[]"#,
            r#""btrfs":[{"uuid":"b7b7b7b7-0000-4000-8000-000000000003","devices":["vda1","vdb1"]}]"#,
        ))
        .unwrap();
        assert!(
            refused(&two, smaller, 50)
                .is("multi_device")
                .contains("one of 2 devices")
        );
        // An MBR logical partition, and one that would have to move.
        let ext = root - 4 * G;
        let v = D::mbr(total)
            .part(1, 2048, 4 * G, &ext4_on(4 * G, GIB), "")
            .part(2, 2048 + 4 * G, ext, "null", "\"extended\": true")
            .part(
                5,
                2048 + 4 * G + 2,
                ext - 2,
                &ext4_on(ext - 2, GIB),
                "\"logical\": true",
            )
            .mount("vda5", 16 * GIB, GIB)
            .build();
        assert!(
            refused(&v, smaller, 50)
                .is("logical")
                .contains("is an MBR logical partition")
        );
        let v = D::mbr(total)
            .part(1, 2048, root - 4 * G, &ext4_on(root - 4 * G, 8 * GIB), "")
            .part(2, 2048 + root - 4 * G, 4 * G, "null", "\"extended\": true")
            .part(
                5,
                2048 + root - 4 * G + 2,
                4 * G - 2,
                &ext4_on(4 * G - 2, GIB),
                "\"logical\": true",
            )
            .mount("vda1", 16 * GIB, 8 * GIB)
            .build();
        assert!(
            refused(&v, smaller, 50)
                .is("logical")
                .contains("would have to move, and it's an MBR extended partition")
        );
        // A whole-disk layout with no table at all.
        let v = crate::json::parse(
            r#"{"format": "bko-holt", "schema": 1, "privileged": true, "os": {"id": "debian", "version_id": "13"},
                "storage": {"disks": [{"name": "vda", "size_bytes": 1073741824, "logical_sector_size": 512,
                  "partition_table": null, "partitions": [], "content": {"type": "xfs", "uuid": "a"}}]}}"#,
        )
        .unwrap();
        assert!(
            refused(&v, 1 << 29, 50)
                .is("no_table")
                .contains("no partition table")
        );
        // Another system's layout, whose table load writes itself.
        let v = D::gpt(total)
            .part(1, 2048, root, &ext4_on(root, GIB), "")
            .family("freebsd")
            .build();
        assert!(
            refused(&v, smaller, 50)
                .is("other_family")
                .contains("this dump is freebsd's")
        );
        let f = fit(&v, &one_target((total + 4 * G) * 512), 50);
        assert!(f.v.is_none() && f.problems.is_empty());
        assert!(
            f.notes[0].contains("doesn't grow a freebsd layout"),
            "{:?}",
            f.notes
        );
        assert_eq!(
            (
                f.notes[0].code,
                f.notes[0].str_field("target"),
                f.notes[0].field("bytes").and_then(Value::as_u64)
            ),
            (NoteCode::TargetBigger, Some("sdb"), Some(4 * GIB))
        );
        assert_eq!(f.new_end, vec!["vda".to_string()]);
    }

    #[test]
    fn a_moving_partition_whose_bytes_go_back_is_refused() {
        let root = 20 * G;
        let total = 2048 + root + 2 * M + 34;
        let v = D::gpt(total)
            .part(1, 2048, root, &ext4_on(root, 16 * GIB), "")
            .part(
                2,
                2048 + root,
                2 * M,
                &btrfs(2 * M * 512),
                r#""esp_image": [{"offset": 0, "b64": "AAA="}]"#,
            )
            .mount("vda1", 20 * GIB, GIB)
            .build();
        assert!(
            refused(&v, (total - M) * 512, 50)
                .is("moves_bytes")
                .contains("the dump holds its bytes to put back")
        );
    }

    #[test]
    fn the_data_has_to_fit_with_room_to_spare() {
        // 18 GiB used of 20: 2 GiB free, and a 2 GiB shrink needs 3.
        let (total, d) = one_root(2 * GIB);
        let why = refused(&d.build(), (total - 2 * G) * 512, 50).is("data_wont_fit");
        assert!(
            why.contains("holds 18 GiB of 20 GiB and would shrink by 2 GiB"),
            "{why}"
        );
        assert!(why.contains("1 GiB to spare"), "{why}");
        // A GiB of it: that fits, with the GiB to spare.
        let (_, f) = fitted(&d.build(), (total - G) * 512, 50);
        assert_eq!(
            f.disks[0].fits[0],
            DataFit {
                dev: "vda1".into(),
                kind: "ext4".into(),
                size: 20 * GIB,
                shrink: GIB,
                used: 18 * GIB,
                free: 2 * GIB,
                need: 2 * GIB
            }
        );
        // 5% of what's used, where that's more than a GiB: 120 GiB used of
        // 200, so a 76 GiB shrink needs 82 GiB free and has 80.
        let big = 200 * G;
        let btotal = 2048 + big + 34;
        let v = D::gpt(btotal)
            .part(1, 2048, big, &ext4_on(big, 80 * GIB), "")
            .mount("vda1", 200 * GIB, 120 * GIB)
            .build();
        let why = refused(&v, (btotal - 76 * G) * 512, 50).is("data_wont_fit");
        assert!(why.contains("would shrink by 76 GiB"), "{why}");
        assert!(
            why.contains("82 GiB free it needs (the shrink and 6 GiB to spare)"),
            "{why}"
        );
        let (_, f) = fitted(&v, (btotal - 70 * G) * 512, 50);
        assert_eq!(f.disks[0].fits[0].need, 76 * GIB);
        // The superblock's own free blocks, where nothing says it's mounted.
        let sb = D::gpt(total)
            .part(1, 2048, 20 * G, &ext4_on(20 * G, 4 * GIB), "")
            .build();
        let (_, f) = fitted(&sb, (total - 2 * G) * 512, 50);
        assert_eq!(
            (f.disks[0].fits[0].free, f.disks[0].fits[0].used),
            (4 * GIB, 16 * GIB)
        );
        // Nothing says how full it is: the shrink is refused.
        let blind = D::gpt(total)
            .part(1, 2048, 20 * G, &ext4(20 * G / 8, None), "")
            .build();
        assert!(
            refused(&blind, (total - M) * 512, 50)
                .is("data_unknown")
                .contains("doesn't say how much of it is used")
        );
    }

    #[test]
    fn luks_keeps_its_payload_offset() {
        let root = 20 * G;
        let total = 2048 + root + 34;
        let off = 16 * MIB;
        let inner = root * 512 - off;
        let v = D::gpt(total)
            .part(1, 2048, root, &luks(off), "")
            .dm(crypt_dm(
                "dm-0",
                "vda1",
                inner,
                &ext4(inner / 4096, Some(GIB / 4096)),
            ))
            .mount("dm-0", inner, 4 * GIB)
            .build();
        let (out, f) = fitted(&v, (total - G) * 512, 50);
        assert_eq!(geom(&out)[0], (1, 2048, root - G));
        assert_eq!(
            at(&out, &["storage", "dm_devices", "0", "size_bytes"]),
            inner - GIB
        );
        assert_eq!(
            at(&out, &["storage", "dm_devices", "0", "content", "blocks"]),
            (inner - GIB) / 4096
        );
        // The header's offset and the LUKS UUID are still the source's.
        assert_eq!(
            v.at(&["storage", "disks", "0", "partitions", "0", "content"]),
            out.at(&["storage", "disks", "0", "partitions", "0", "content"])
        );
        assert_eq!(f.disks[0].part.as_ref().unwrap().what, "ext4 on LUKS");
        assert_eq!(f.disks[0].fits[0].dev, "dm-0");
    }

    /// A 20 GiB LVM partition: a PV of 5119 extents of 4 MiB, root and
    /// `swap_1` on it, and FREE extents left over at the top.
    fn lvm_disk(free: u64) -> D {
        let root = 5119 - 256 - free;
        let part = 20 * G;
        let total = 2048 + part + 34;
        D::gpt(total)
            .part(1, 2048, part, &pv(), "")
            .vg(vg(
                "vda1",
                part * 512,
                5119,
                &[("root", root, vec![0]), ("swap_1", 256, vec![root])],
            ))
            .dm(lv_dm(
                "dm-0",
                "root",
                "vda1",
                root * EXT,
                &ext4(root * EXT / 4096, Some(root * MIB / 4096)),
            ))
            .dm(lv_dm("dm-1", "swap_1", "vda1", 256 * EXT, &swap()))
            .mount("dm-0", root * EXT, root * 2 * MIB)
    }

    /// The 20 GiB LVM disk's size in sectors.
    const LVM_TOTAL: u64 = 2048 + 20 * G + 34;

    /// A thin pool's data LV the largest: it may shrink only down to the
    /// data the pool had in use, and `data_wont_fit` says so with a
    /// filesystem's figures (no margin, no mount).
    #[test]
    fn thin_pool_data_wont_fit_carries_its_figures() {
        let data = 5119 - 256;
        let g = vg(
            "vda1",
            20 * G * 512,
            5119,
            &[("pool_tdata", data, vec![0]), ("swap_1", 256, vec![data])],
        );
        let with_used = |used: u64| {
            let pool = format!(
                r#", {{"name": "pool", "id": "bkoLVM-0000-0000-0000-0000-0000-000009", "status": ["READ", "WRITE", "VISIBLE"], "flags": [], "size_bytes": {},
                     "segments": [{{"start_extent": 0, "extent_count": {data}, "type": "thin-pool", "pool": "pool_tdata"}}], "data_used_bytes": {used}}}]}}"#,
                data * EXT
            );
            D::gpt(LVM_TOTAL)
                .part(1, 2048, 20 * G, &pv(), "")
                .vg(format!("{}{pool}", g.strip_suffix("]}").unwrap()))
                .dm(lv_dm("dm-1", "swap_1", "vda1", 256 * EXT, &swap()))
                .build()
        };
        // A GiB has to go: 256 extents, leaving the pool 4607 (18 GiB).
        let r = refused(&with_used(19 * GIB), (LVM_TOTAL - G) * 512, 10).is("data_wont_fit");
        assert!(
            r.contains("thin pool vg0/pool would shrink to ")
                && r.contains(" of data its source had in use"),
            "{}",
            &*r
        );
        let p = &r.first;
        let keys: Vec<(&str, String)> = p
            .fields
            .iter()
            .map(|(k, v)| (k.as_str(), v.compact()))
            .collect();
        assert_eq!(
            keys,
            [
                ("disk", "\"vda\"".to_string()),
                ("target", "\"sdb\"".to_string()),
                ("dev", "\"vg0/pool\"".to_string()),
                ("mount", "null".to_string()),
                ("used_bytes", (19 * GIB).to_string()),
                ("margin_bytes", "0".to_string()),
                ("needed_bytes", (19 * GIB).to_string()),
                ("most_bytes", (4607 * EXT).to_string()),
            ]
        );
    }

    /// A thin pool takes a bigger PV's new extents: its data LV's size is
    /// counted from its extents where the dump leaves it unknown (probe/lvm.rs
    /// `vg_summary`'s null), never from 0; with its extents unknown too, the
    /// room stays free in the group (the review of og2 322f48a8244e45ed's
    /// fix, fit.rs `grow_pool`).
    #[test]
    fn a_thin_pool_grows_from_what_it_had() {
        let data = 5119 - 256;
        let g = vg(
            "vda1",
            20 * G * 512,
            5119,
            &[("pool_tdata", data, vec![0]), ("swap_1", 256, vec![data])],
        );
        let pool = format!(
            r#", {{"name": "pool", "id": "bkoLVM-0000-0000-0000-0000-0000-000009", "status": ["READ", "WRITE", "VISIBLE"], "flags": [], "size_bytes": {},
                 "segments": [{{"start_extent": 0, "extent_count": {data}, "type": "thin-pool", "pool": "pool_tdata"}}]}}]}}"#,
            data * EXT
        );
        let v = D::gpt(LVM_TOTAL)
            .part(1, 2048, 20 * G, &pv(), "")
            .vg(format!("{}{pool}", g.strip_suffix("]}").unwrap()))
            .dm(lv_dm("dm-1", "swap_1", "vda1", 256 * EXT, &swap()))
            .build();
        let tdata = |k: &[&str]| {
            let mut p = vec!["storage", "lvm", "volume_groups", "0", "logical_volumes", "0"];
            p.extend(k);
            path(&p)
        };
        let made = format!("all of it to thin pool vg0/pool, whose data is made {}", crate::report::human((data + 256) * EXT));
        let mut unknown = v.clone();
        set_path(&mut unknown, &tdata(&["size_bytes"]), Value::Null).unwrap();
        for v in [&v, &unknown] {
            let (out, f) = fitted(v, (LVM_TOTAL + G) * 512, 10);
            assert!(f.disks[0].notes.iter().any(|n| n.contains(&made)), "{made}: {:?}", f.disks[0].notes);
            assert_eq!(vg_at(&out, &["logical_volumes", "0", "size_bytes"]), (data + 256) * EXT);
            assert_eq!(vg_at(&out, &["logical_volumes", "0", "segments", "0", "extent_count"]), data + 256);
        }
        set_path(&mut unknown, &tdata(&["segments", "0", "extent_count"]), Value::Null).unwrap();
        let (out, f) = fitted(&unknown, (LVM_TOTAL + G) * 512, 10);
        assert!(f.disks[0].notes.iter().any(|n| n.contains("stay free in it")), "{:?}", f.disks[0].notes);
        assert_eq!(
            unknown.at(&["storage", "lvm", "volume_groups", "0", "logical_volumes"]),
            out.at(&["storage", "lvm", "volume_groups", "0", "logical_volumes"])
        );
    }

    /// Counts a superblock holds in 32 bits, past them in a dump, are
    /// refused with the field named, not multiplied (fit.rs `resize_fs`).
    #[test]
    fn superblock_counts_past_32_bits_are_refused() {
        for (fs, k) in [("ext4", "inodes_per_group"), ("ext4", "blocks_per_group"), ("xfs", "ag_blocks"), ("xfs", "log_blocks")] {
            let (total, d) = one_root(2 * GIB);
            let mut v = d.build();
            let c = path(&["storage", "disks", "0", "partitions", "0", "content"]);
            let c: Vec<&str> = c.iter().map(String::as_str).collect();
            let c = v.at_mut(&c).unwrap();
            c.put("type", Value::from(fs));
            c.put(k, Value::from(1u64 << 32));
            let why = refused(&v, (total + G) * 512, 10).is("other");
            assert!(why.contains(&format!("the {fs} on vda1 has {k} 4294967296 in the dump, more than any {fs} has")), "{fs} {k}: {}", &*why);
        }
    }

    #[test]
    fn lvm_gives_up_free_extents_first() {
        // 512 free extents at the top, of which a GiB's worth has to go.
        let v = lvm_disk(512).build();
        let (out, f) = fitted(&v, (LVM_TOTAL - G) * 512, 10);
        // The PV shrinks; no logical volume changes at all.
        assert_eq!(
            vg_at(&out, &["physical_volumes", "0", "pe_count"]),
            5119 - 256
        );
        assert_eq!(
            vg_at(&out, &["physical_volumes", "0", "dev_size_bytes"]),
            (20 * G - G) * 512
        );
        assert_eq!(
            v.at(&["storage", "lvm", "volume_groups", "0", "logical_volumes"]),
            out.at(&["storage", "lvm", "volume_groups", "0", "logical_volumes"])
        );
        assert_eq!(
            v.at(&["storage", "dm_devices"]),
            out.at(&["storage", "dm_devices"])
        );
        assert!(
            f.disks[0]
                .notes
                .iter()
                .any(|n| n.contains("all of them free")),
            "{:?}",
            f.disks[0].notes
        );
        assert!(f.disks[0].fits.is_empty());
        // A shrink that changes the PV alone names the group too (load's
        // seqno, `Mapping::fitted_vgs`).
        assert_eq!(f.vgs(&v), vec!["vg0".to_string()]);
    }

    #[test]
    fn lvm_shrinks_its_largest_volume_and_compacts() {
        // No free extents: the root volume gives up 256 of them, and swap_1,
        // which sits above it, is renumbered down.
        let v = lvm_disk(0).build();
        let root = 5119 - 256;
        let (out, f) = fitted(&v, (LVM_TOTAL - G) * 512, 10);
        assert_eq!(f.vgs(&v), vec!["vg0".to_string()]);
        assert_eq!(
            vg_at(&out, &["physical_volumes", "0", "pe_count"]),
            5119 - 256
        );
        assert_eq!(
            vg_at(&out, &["logical_volumes", "0", "size_bytes"]),
            (root - 256) * EXT
        );
        assert_eq!(
            vg_at(
                &out,
                &["logical_volumes", "0", "segments", "0", "extent_count"]
            ),
            root - 256
        );
        // root keeps its first extent; swap_1 moves down by the 256 dropped.
        assert_eq!(
            vg_at(
                &out,
                &["logical_volumes", "0", "segments", "0", "stripes", "1"]
            ),
            0
        );
        assert_eq!(
            vg_at(
                &out,
                &["logical_volumes", "1", "segments", "0", "stripes", "1"]
            ),
            root - 256
        );
        assert_eq!(
            vg_at(&out, &["logical_volumes", "1", "size_bytes"]),
            256 * EXT
        );
        assert_eq!(
            vg_at(
                &out,
                &["logical_volumes", "1", "segments", "0", "extent_count"]
            ),
            256
        );
        // The volume's device and its filesystem shrink with it.
        assert_eq!(
            at(&out, &["storage", "dm_devices", "0", "size_bytes"]),
            (root - 256) * EXT
        );
        assert_eq!(
            at(&out, &["storage", "dm_devices", "0", "content", "blocks"]),
            (root - 256) * EXT / 4096
        );
        // swap_1's own device, UUID and all, doesn't change.
        assert_eq!(
            v.at(&["storage", "dm_devices", "1"]),
            out.at(&["storage", "dm_devices", "1"])
        );
        assert_eq!(f.disks[0].fits[0].dev, "dm-0");
        assert!(
            f.disks[0]
                .notes
                .iter()
                .any(|n| n.contains("256 of them from the end of vg0/root")),
            "{:?}",
            f.disks[0].notes
        );
        // The volume's own size is held to the same percentage: a GiB is 5%
        // of the 20 GiB partition, and 5.2% of the 19 GiB volume.
        let why = refused(&v, (LVM_TOTAL - G) * 512, 5).is("fit_over_pct");
        assert!(
            why.contains("vg0/root would have to shrink by 1 GiB of its 19 GiB, more than 5%"),
            "{why}"
        );
    }

    #[test]
    fn a_shrink_the_physical_volumes_own_room_covers() {
        // A PV whose extents stop short of its end: a megabyte off the disk
        // takes none of them, so the group stays exactly as it was.  (It
        // never gains free extents from a disk that got smaller.)
        let part = 20 * G;
        let root = 4700;
        let v = D::gpt(LVM_TOTAL)
            .part(1, 2048, part, &pv(), "")
            .vg(vg(
                "vda1",
                part * 512,
                5000,
                &[("root", root, vec![0]), ("swap_1", 256, vec![root])],
            ))
            .dm(lv_dm(
                "dm-0",
                "root",
                "vda1",
                root * EXT,
                &ext4(root * EXT / 4096, Some(root * MIB / 4096)),
            ))
            .dm(lv_dm("dm-1", "swap_1", "vda1", 256 * EXT, &swap()))
            .mount("dm-0", root * EXT, root * 2 * MIB)
            .build();
        let (out, f) = fitted(&v, (LVM_TOTAL - M) * 512, 10);
        assert_eq!(vg_at(&out, &["physical_volumes", "0", "pe_count"]), 5000);
        assert_eq!(
            vg_at(&out, &["physical_volumes", "0", "dev_size_bytes"]),
            (part - M) * 512
        );
        assert_eq!(
            v.at(&["storage", "lvm", "volume_groups", "0", "logical_volumes"]),
            out.at(&["storage", "lvm", "volume_groups", "0", "logical_volumes"])
        );
        let notes = f.disks[0].notes.join("; ");
        assert!(
            notes.contains("keeps its 5000 extents") && notes.contains("1 MiB the disk lost"),
            "{notes}"
        );
        assert!(
            !notes.contains("grows"),
            "a smaller disk doesn't grow the group: {notes}"
        );
    }

    #[test]
    fn an_untouched_striped_volume_keeps_its_size() {
        // Free extents cover the shrink, so no logical volume changes at
        // all: a striped one's extents count as its own, not per stripe.
        let part = 20 * G;
        let total = 2048 + part + 34;
        let a = 4000;
        let v = D::gpt(total)
            .part(1, 2048, part, &pv(), "")
            .vg(vg("vda1", part * 512, 5119, &[("a", a, vec![0, a / 2])]))
            .dm(lv_dm(
                "dm-0",
                "a",
                "vda1",
                a * EXT,
                &ext4(a * EXT / 4096, Some(15 * GIB / 4096)),
            ))
            .mount("dm-0", a * EXT, GIB)
            .build();
        let (out, f) = fitted(&v, (total - G) * 512, 10);
        assert_eq!(
            vg_at(&out, &["physical_volumes", "0", "pe_count"]),
            5119 - 256
        );
        assert_eq!(
            v.at(&["storage", "lvm", "volume_groups", "0", "logical_volumes"]),
            out.at(&["storage", "lvm", "volume_groups", "0", "logical_volumes"])
        );
        assert_eq!(
            v.at(&["storage", "dm_devices"]),
            out.at(&["storage", "dm_devices"])
        );
        assert!(
            f.disks[0].fits.is_empty(),
            "nothing shrinks, so there's nothing to check"
        );
        assert!(
            f.disks[0]
                .notes
                .iter()
                .any(|n| n.contains("all of them free")),
            "{:?}",
            f.disks[0].notes
        );
    }

    #[test]
    fn lvm_growth_leaves_the_new_extents_free() {
        let v = lvm_disk(0).build();
        let (out, f) = fitted(&v, (LVM_TOTAL + G) * 512, 10);
        assert_eq!(
            vg_at(&out, &["physical_volumes", "0", "pe_count"]),
            5119 + 256
        );
        assert_eq!(
            v.at(&["storage", "lvm", "volume_groups", "0", "logical_volumes"]),
            out.at(&["storage", "lvm", "volume_groups", "0", "logical_volumes"])
        );
        assert_eq!(
            v.at(&["storage", "dm_devices"]),
            out.at(&["storage", "dm_devices"])
        );
        assert!(
            f.disks[0]
                .notes
                .iter()
                .any(|n| n.contains("stay free in it")),
            "{:?}",
            f.disks[0].notes
        );
        // So / keeps its size: the verdict's grow says so, in fit's words
        // (a screen naming / as what grows would be wrong).
        assert!(f.disks[0].stays.as_deref().is_some_and(|x| x.contains("stay free in it")));
        let z = verdict(&v, "vda", "sdb", (LVM_TOTAL + 500 * G) * 512);
        let g = z.grow.as_ref().unwrap();
        assert!(g.possible, "{g:?}");
        assert!(g.mount_stays.as_deref().is_some_and(|x| x.contains("no logical volume changes")), "{g:?}");
        assert!(z.mount.is_some(), "the root LV's mount names it: {z:?}");
        assert!(z.to_json().at(&["grow", "mount_stays"]).and_then(Value::as_str).is_some());
        // The group the fit changed, by name, for load's seqno
        // (`Mapping::fitted_vgs`); a fit that leaves it alone names none.
        let name = v
            .at(&["storage", "lvm", "volume_groups", "0", "name"])
            .and_then(Value::as_str)
            .unwrap()
            .to_string();
        assert_eq!(f.vgs(&v), vec![name]);
        assert!(Fit::default().vgs(&v).is_empty());
    }

    // ---- --fit SRC=fill-lv (holt-json.md's open question 37) ------------

    /// Ten GiB more than `LVM_TOTAL`: vda1 grows from 20 to 30 GiB, and the
    /// PV from 5119 extents to 7679 (2560 new).
    const LV_BIGGER: u64 = (LVM_TOTAL + 10 * G) * 512;
    const LV_GAIN: u64 = 2560;

    /// vda1 a PV of 5119 extents: NAME's LV (FS of its bytes, mounted at
    /// MOUNT) and swap_1's (256), NAME first unless SWAP_FIRST, FREE
    /// extents left free at the end.  The LV's extents.
    fn lv_disk(fs: &dyn Fn(u64) -> String, name: &str, mount: &str, swap_first: bool, free: u64) -> (D, u64) {
        let n = 5119 - 256 - free;
        let lvs = if swap_first {
            vec![("swap_1", 256, vec![0]), (name, n, vec![256])]
        } else {
            vec![(name, n, vec![0]), ("swap_1", 256, vec![n])]
        };
        let d = D::gpt(LVM_TOTAL)
            .part(1, 2048, 20 * G, &pv(), "")
            .vg(vg("vda1", 20 * G * 512, 5119, &lvs))
            .dm(lv_dm("dm-0", name, "vda1", n * EXT, &fs(n * EXT)))
            .dm(lv_dm("dm-1", "swap_1", "vda1", 256 * EXT, &swap()))
            .mount_on("dm-0", mount, n * EXT, n * EXT / 2);
        (d, n)
    }

    fn ext4_of(bytes: u64) -> String {
        ext4(bytes / 4096, Some(bytes / 8192))
    }

    /// Why fill-lv refuses V on a target of SIZE bytes: its first problem's
    /// text, checked to be the pair's `fit_refused`.
    fn lv_refused(v: &Value, size: u64) -> String {
        let f = fit_by(v, size, By::FillLv);
        assert!(f.v.is_none(), "it wasn't refused: {:?}", f.disks);
        let p = &f.problems[0];
        assert_eq!(p.code, ProblemCode::FitRefused, "{p:?}");
        assert!(
            p.str_field("reason").is_some_and(|r| crate::load::codes::FIT_REASONS.contains(&r)),
            "{p}"
        );
        assert!(p.text.starts_with("vda -> /dev/sdb: --fit vda=fill-lv"), "{p}");
        p.text.clone()
    }

    /// The root's LV takes every new extent, and its filesystem grows with
    /// it: ext4 and XFS, the last segment lengthened where it ends at the
    /// PV's old end, else a segment added; the extents free at the backup
    /// stay free where they were, swap keeps its size, and the dm device and
    /// the filesystem have the LV's new size.
    #[test]
    fn fill_lv_grows_the_roots_lv_and_its_fs() {
        // Root first, swap after it, 10 extents free at the end: a segment
        // is added past them.
        let (d, n) = lv_disk(&ext4_of, "root", "/", false, 10);
        let v = d.build();
        let f = fit_by(&v, LV_BIGGER, By::FillLv);
        assert!(f.problems.is_empty(), "{:?}", f.problems);
        let out = f.v.clone().unwrap();
        let disk = &f.disks[0];
        assert_eq!(geom(&out)[0], (1, 2048, 30 * G));
        assert_eq!(vg_at(&out, &["physical_volumes", "0", "pe_count"]), 5119 + LV_GAIN);
        let (old_b, new_b) = (n * EXT, (n + LV_GAIN) * EXT);
        assert_eq!(
            disk.lv,
            Some(LvFit {
                name: "vg0/root".into(),
                mount: Some("/".into()),
                what: "ext4".into(),
                old_bytes: old_b,
                new_bytes: new_b,
            })
        );
        assert_eq!(disk.stays, None, "the filesystem grows");
        let root = ["logical_volumes", "0"];
        let seg = |i: &str, k: &str| vg_at(&out, &[root[0], root[1], "segments", i, k]);
        assert_eq!((seg("0", "start_extent"), seg("0", "extent_count")), (0, n));
        assert_eq!(
            (seg("1", "start_extent"), seg("1", "extent_count"), seg("1", "stripe_count")),
            (n, LV_GAIN, 1)
        );
        assert_eq!(
            out.at(&["storage", "lvm", "volume_groups", "0", "logical_volumes", "0", "segments", "1", "stripes"])
                .map(Value::compact),
            Some(r#"["pv0",5119]"#.to_string())
        );
        assert_eq!(vg_at(&out, &["logical_volumes", "0", "size_bytes"]), new_b);
        // swap_1 as it was, and so the extents free at the backup (n + 256
        // to 5118) are still free: nothing moved.
        assert_eq!(
            v.at(&["storage", "lvm", "volume_groups", "0", "logical_volumes", "1"]),
            out.at(&["storage", "lvm", "volume_groups", "0", "logical_volumes", "1"])
        );
        assert_eq!(at(&out, &["storage", "dm_devices", "0", "size_bytes"]), new_b);
        assert_eq!(at(&out, &["storage", "dm_devices", "0", "content", "blocks"]) * 4096, new_b);
        assert_eq!(v.at(&["storage", "dm_devices", "1"]), out.at(&["storage", "dm_devices", "1"]));
        assert!(
            disk.notes.iter().any(|x| x == "vg0/root grows by 10 GiB (all 2560 new extents), and its ext4 with it"),
            "{:?}",
            disk.notes
        );
        assert!(!disk.notes.iter().any(|x| x.contains("stay free")), "{:?}", disk.notes);
        let r = f.report();
        assert!(r[0].contains("fitted with --fit vda=fill-lv: "), "{r:?}");
        assert!(r.iter().any(|x| x.starts_with("  vg0/root (ext4) grows by 10 GiB: ")), "{r:?}");
        // The table is fill's: `wrote` gives fill (the record tells them
        // apart).  30 GiB more is past every percentage.
        let big = (LVM_TOTAL + 30 * G) * 512;
        let f30 = fit_by(&v, big, By::FillLv);
        assert!(f30.problems.is_empty(), "{:?}", f30.problems);
        let have: Vec<(u32, u64, u64)> = geom(f30.v.as_ref().unwrap())
            .into_iter()
            .map(|(a, b, c)| (a as u32, b, c))
            .collect();
        let t = one_target(big).remove(0);
        assert_eq!(wrote(&v, &t, &have).map(|w| w.2), Some(By::Fill));
        // fill on the same disk leaves the extents free, as before.
        let fill = fit_by(&v, LV_BIGGER, By::Fill);
        assert_eq!(fill.disks[0].lv, None);
        assert_eq!(
            v.at(&["storage", "lvm", "volume_groups", "0", "logical_volumes"]),
            fill.v.as_ref().unwrap().at(&["storage", "lvm", "volume_groups", "0", "logical_volumes"])
        );
        assert_eq!(geom(fill.v.as_ref().unwrap()), geom(&out));

        // Swap first, root last to the PV's end: its segment lengthened.
        let (d, n) = lv_disk(&ext4_of, "root", "/", true, 0);
        let f = fit_by(&d.build(), LV_BIGGER, By::FillLv);
        assert!(f.problems.is_empty(), "{:?}", f.problems);
        let out = f.v.unwrap();
        let segs = out
            .at(&["storage", "lvm", "volume_groups", "0", "logical_volumes", "1", "segments"])
            .and_then(Value::as_array)
            .unwrap()
            .clone();
        assert_eq!(segs.len(), 1);
        assert_eq!((u(&segs[0], "extent_count"), u(&segs[0], "start_extent")), (Some(n + LV_GAIN), Some(0)));
        assert_eq!(f.disks[0].lv.as_ref().map(|l| l.new_bytes), Some((n + LV_GAIN) * EXT));

        // XFS: by its blocks, the last allocation group rule.
        let ag = 262_144;
        let (d, n) = lv_disk(&|b| xfs(b / 4096, ag), "root", "/", false, 0);
        let f = fit_by(&d.build(), LV_BIGGER, By::FillLv);
        assert!(f.problems.is_empty(), "{:?}", f.problems);
        let out = f.v.unwrap();
        let blocks = at(&out, &["storage", "dm_devices", "0", "content", "blocks"]);
        assert_eq!(blocks, (n + LV_GAIN) * EXT / 4096);
        assert_eq!(at(&out, &["storage", "dm_devices", "0", "content", "ag_count"]), blocks.div_ceil(ag));
        assert_eq!(f.disks[0].lv.as_ref().map(|l| l.what.as_str()), Some("xfs"));

        // The verdict: fill leaves / its size (mount_stays), fill-lv grows
        // it, in grow.lv.
        let (d, n) = lv_disk(&ext4_of, "root", "/", false, 0);
        let z = verdict(&d.build(), "vda", "sdb", LV_BIGGER);
        let g = z.grow.unwrap();
        assert!(g.mount_stays.is_some(), "{g:?}");
        assert_eq!(
            g.lv,
            Some(GrowLv {
                possible: true,
                name: Some("vg0/root".into()),
                mount: Some("/".into()),
                old_bytes: Some(n * EXT),
                to_bytes: Some((n + LV_GAIN) * EXT),
                why: None,
                luks: false,
            })
        );
    }

    /// No `/` in the group: the largest LV, named by its mount.
    #[test]
    fn fill_lv_takes_the_largest_without_root() {
        let (d, n) = lv_disk(&ext4_of, "home", "/home", false, 0);
        let f = fit_by(&d.build(), LV_BIGGER, By::FillLv);
        assert!(f.problems.is_empty(), "{:?}", f.problems);
        let l = f.disks[0].lv.clone().unwrap();
        assert_eq!((l.name.as_str(), l.mount.as_deref()), ("vg0/home", Some("/home")));
        assert_eq!(l.new_bytes, (n + LV_GAIN) * EXT);
    }

    /// LUKS on the LV: the header stays, the opened device and its ext4
    /// gain what the LV gained.
    #[test]
    fn fill_lv_grows_luks_on_the_lv() {
        let off = 16 * MIB;
        let n = 5119 - 256;
        let v = D::gpt(LVM_TOTAL)
            .part(1, 2048, 20 * G, &pv(), "")
            .vg(vg("vda1", 20 * G * 512, 5119, &[("root", n, vec![0]), ("swap_1", 256, vec![n])]))
            .dm(lv_dm("dm-0", "root", "vda1", n * EXT, &luks(off)))
            .dm(lv_dm("dm-1", "swap_1", "vda1", 256 * EXT, &swap()))
            .dm(crypt_dm("dm-2", "dm-0", n * EXT - off, &ext4_of(n * EXT - off)))
            .mount_on("dm-2", "/", n * EXT - off, GIB)
            .build();
        let f = fit_by(&v, LV_BIGGER, By::FillLv);
        assert!(f.problems.is_empty(), "{:?}", f.problems);
        let out = f.v.unwrap();
        let new_b = (n + LV_GAIN) * EXT;
        let l = f.disks[0].lv.clone().unwrap();
        assert_eq!((l.name.as_str(), l.mount.as_deref(), l.what.as_str()), ("vg0/root", Some("/"), "ext4 on LUKS"));
        assert_eq!(at(&out, &["storage", "dm_devices", "0", "size_bytes"]), new_b);
        assert_eq!(at(&out, &["storage", "dm_devices", "2", "size_bytes"]), new_b - off);
        assert_eq!(at(&out, &["storage", "dm_devices", "2", "content", "blocks"]) * 4096, new_b - off);
        // The LUKS content itself (its offset) is untouched.
        assert_eq!(v.at(&["storage", "dm_devices", "0", "content"]), out.at(&["storage", "dm_devices", "0", "content"]));
    }

    /// LUKS on the LV that a smaller disk shrinks, under fill, a percentage
    /// or --fit-largest: refused as before fill-lv (the largest LV's
    /// content isn't one the fit resizes), so only fill-lv's growth
    /// resizes LUKS on an LV (open question 37's review).
    #[test]
    fn luks_on_a_shrinking_lv_is_refused_as_before() {
        let off = 16 * MIB;
        let n = 5119 - 256;
        let v = D::gpt(LVM_TOTAL)
            .part(1, 2048, 20 * G, &pv(), "")
            .vg(vg("vda1", 20 * G * 512, 5119, &[("root", n, vec![0]), ("swap_1", 256, vec![n])]))
            .dm(lv_dm("dm-0", "root", "vda1", n * EXT, &luks(off)))
            .dm(lv_dm("dm-1", "swap_1", "vda1", 256 * EXT, &swap()))
            .dm(crypt_dm("dm-2", "dm-0", n * EXT - off, &ext4_of(n * EXT - off)))
            .mount_on("dm-2", "/", n * EXT - off, GIB)
            .build();
        let smaller = (LVM_TOTAL - G) * 512;
        for by in [By::Fill, By::Pct(10), By::Largest(10)] {
            let f = fit_by(&v, smaller, by);
            assert!(f.v.is_none(), "{by:?}: {:?}", f.disks);
            assert!(
                f.problems.iter().any(|p| p.text.contains("vg0/root holds crypto_LUKS, which isn't one the fit resizes")),
                "{by:?}: {:?}",
                f.problems
            );
        }
        // fill-lv still grows it.
        assert!(fit_by(&v, LV_BIGGER, By::FillLv).problems.is_empty());
    }

    /// LVM inside LUKS on the partition (partition, LUKS, PV): the header
    /// kept, the opened device, the PV and the root's LV all grown.
    #[test]
    fn fill_lv_grows_lvm_inside_luks_on_the_partition() {
        let off = 16 * MIB;
        let pv_bytes = 20 * GIB - off;
        let count = (pv_bytes - MIB) / EXT;
        let n = count - 256;
        let v = D::gpt(LVM_TOTAL)
            .part(1, 2048, 20 * G, &luks(off), "")
            .dm(crypt_dm("dm-5", "vda1", pv_bytes, &pv()))
            .vg(vg("dm-5", pv_bytes, count, &[("root", n, vec![0]), ("swap_1", 256, vec![n])]))
            .dm(lv_dm("dm-0", "root", "dm-5", n * EXT, &ext4_of(n * EXT)))
            .dm(lv_dm("dm-1", "swap_1", "dm-5", 256 * EXT, &swap()))
            .mount_on("dm-0", "/", n * EXT, GIB)
            .build();
        let f = fit_by(&v, LV_BIGGER, By::FillLv);
        assert!(f.problems.is_empty(), "{:?}", f.problems);
        let out = f.v.clone().unwrap();
        let new_count = (30 * GIB - off - MIB) / EXT;
        assert_eq!(f.disks[0].part.as_ref().map(|p| p.what.as_str()), Some("LVM (vg0) on LUKS"));
        assert_eq!(at(&out, &["storage", "dm_devices", "0", "size_bytes"]), 30 * GIB - off);
        assert_eq!(vg_at(&out, &["physical_volumes", "0", "pe_count"]), new_count);
        assert_eq!(
            f.disks[0].lv.as_ref().map(|l| (l.name.as_str(), l.new_bytes)),
            Some(("vg0/root", (n + new_count - count) * EXT))
        );
        assert_eq!(at(&out, &["storage", "dm_devices", "1", "size_bytes"]), (n + new_count - count) * EXT);
        // The partition's LUKS content (its offset) as it was.
        assert_eq!(
            v.at(&["storage", "disks", "0", "partitions", "0", "content"]),
            out.at(&["storage", "disks", "0", "partitions", "0", "content"])
        );
        // The resume guards' view of it.
        let a = fill_lv_at(&v, "vda").unwrap();
        assert_eq!(
            (a.full(), a.part.as_str(), a.pv_dev.as_str(), a.luks, a.bytes),
            ("vg0/root".to_string(), "vda1", "dm-5", true, n * EXT)
        );
        let a = fill_lv_at(&out, "vda").unwrap();
        assert_eq!(a.bytes, (n + new_count - count) * EXT);
        // The screen's "inside LUKS on vda1".
        let g = verdict(&v, "vda", "sdb", LV_BIGGER).grow.unwrap().lv.unwrap();
        assert!(g.possible && g.luks, "{g:?}");
        // The group on the PV inside LUKS, by name; and by fill alone.
        assert_eq!(f.vgs(&v), vec!["vg0".to_string()]);
        let f = fit_by(&v, LV_BIGGER, By::Fill);
        assert!(f.problems.is_empty(), "{:?}", f.problems);
        assert_eq!(f.vgs(&v), vec!["vg0".to_string()]);
    }

    /// A linear root beside a thin pool: the root takes the new extents,
    /// the pool keeps its size (fill gives them to the pool, as before).
    #[test]
    fn fill_lv_leaves_a_thin_pool_beside_a_linear_root() {
        let root = 3000;
        let g = vg(
            "vda1",
            20 * G * 512,
            5119,
            &[("root", root, vec![0]), ("pool_tdata", 1000, vec![root]), ("pool_tmeta", 16, vec![root + 1000])],
        );
        let pool = format!(
            r#", {{"name": "pool", "id": "bkoLVM-0000-0000-0000-0000-0000-000009", "status": ["READ", "WRITE", "VISIBLE"], "flags": [], "size_bytes": {},
                 "segments": [{{"start_extent": 0, "extent_count": 1000, "type": "thin-pool", "pool": "pool_tdata", "metadata": "pool_tmeta"}}], "data_used_bytes": 0}},
                {{"name": "thin1", "id": "bkoLVM-0000-0000-0000-0000-0000-00000a", "status": ["READ", "WRITE", "VISIBLE"], "flags": [], "size_bytes": {},
                 "segments": [{{"start_extent": 0, "extent_count": 500, "type": "thin", "thin_pool": "pool"}}]}}]}}"#,
            1000 * EXT,
            500 * EXT
        );
        let v = D::gpt(LVM_TOTAL)
            .part(1, 2048, 20 * G, &pv(), "")
            .vg(format!("{}{pool}", g.strip_suffix("]}").unwrap()))
            .dm(lv_dm("dm-0", "root", "vda1", root * EXT, &ext4_of(root * EXT)))
            .mount_on("dm-0", "/", root * EXT, GIB)
            .build();
        let f = fit_by(&v, LV_BIGGER, By::FillLv);
        assert!(f.problems.is_empty(), "{:?}", f.problems);
        let out = f.v.unwrap();
        assert_eq!(f.disks[0].lv.as_ref().map(|l| l.new_bytes), Some((root + LV_GAIN) * EXT));
        for i in ["1", "2", "3", "4"] {
            assert_eq!(
                v.at(&["storage", "lvm", "volume_groups", "0", "logical_volumes", i]),
                out.at(&["storage", "lvm", "volume_groups", "0", "logical_volumes", i]),
                "LV {i}"
            );
        }
        // fill: the pool takes them, the root keeps its size.
        let f = fit_by(&v, LV_BIGGER, By::Fill);
        assert!(f.disks[0].stays.as_deref().is_some_and(|x| x.contains("thin pool")), "{:?}", f.disks[0]);
    }

    /// fill-lv's refusals: never the partition alone, never another LV.
    #[test]
    fn fill_lv_refusals() {
        // A smaller disk.
        let (d, _) = lv_disk(&ext4_of, "root", "/", false, 0);
        let v = d.build();
        let r = lv_refused(&v, (LVM_TOTAL - G) * 512);
        assert!(r.contains("only grows, and the target is 1 GiB smaller; --fit vda=fill shrinks"), "{r}");
        // No LVM on the largest.
        let (total, d) = one_root(4 * GIB);
        let r = lv_refused(&d.build(), (total + 30 * G) * 512);
        assert!(r.contains("vda1 holds ext4, not LVM: --fit vda=fill grows it"), "{r}");
        // A filesystem that didn't fill its LV keeps its size.
        let (d, _) = lv_disk(&|b| ext4((b - GIB) / 4096, Some(1000)), "root", "/", false, 0);
        let r = lv_refused(&d.build(), LV_BIGGER);
        assert!(r.contains("the ext4 on vg0/root was ") && r.contains(" LV at the backup, so it keeps its size"), "{r}");
        // The largest, without /, is swap: no fall back.
        let n = 5119 - 256;
        let v = D::gpt(LVM_TOTAL)
            .part(1, 2048, 20 * G, &pv(), "")
            .vg(vg("vda1", 20 * G * 512, 5119, &[("swap_1", n, vec![0]), ("root", 256, vec![n])]))
            .dm(lv_dm("dm-0", "swap_1", "vda1", n * EXT, &swap()))
            .dm(lv_dm("dm-1", "root", "vda1", 256 * EXT, &ext4_of(256 * EXT)))
            .build();
        let r = lv_refused(&v, LV_BIGGER);
        assert!(r.contains("vg0/swap_1 holds swap"), "{r}");
        // A tie, without /.
        let v = D::gpt(LVM_TOTAL)
            .part(1, 2048, 20 * G, &pv(), "")
            .vg(vg("vda1", 20 * G * 512, 5118, &[("a", 2559, vec![0]), ("b", 2559, vec![2559])]))
            .dm(lv_dm("dm-0", "a", "vda1", 2559 * EXT, &ext4_of(2559 * EXT)))
            .dm(lv_dm("dm-1", "b", "vda1", 2559 * EXT, &ext4_of(2559 * EXT)))
            .build();
        let r = lv_refused(&v, LV_BIGGER);
        assert!(r.contains("vg0/a and vg0/b are the same size"), "{r}");
        // A thin root: the pool takes the room with fill.
        let g = vg("vda1", 20 * G * 512, 5119, &[("pool_tdata", 4000, vec![0]), ("pool_tmeta", 16, vec![4000])]);
        let thin = format!(
            r#", {{"name": "pool", "id": "bkoLVM-0000-0000-0000-0000-0000-000009", "status": ["READ", "WRITE", "VISIBLE"], "flags": [], "size_bytes": {},
                 "segments": [{{"start_extent": 0, "extent_count": 4000, "type": "thin-pool", "pool": "pool_tdata", "metadata": "pool_tmeta"}}], "data_used_bytes": 0}},
                {{"name": "root", "id": "bkoLVM-0000-0000-0000-0000-0000-00000a", "status": ["READ", "WRITE", "VISIBLE"], "flags": [], "size_bytes": {},
                 "segments": [{{"start_extent": 0, "extent_count": 2000, "type": "thin", "thin_pool": "pool"}}]}}]}}"#,
            4000 * EXT,
            2000 * EXT
        );
        let v = D::gpt(LVM_TOTAL)
            .part(1, 2048, 20 * G, &pv(), "")
            .vg(format!("{}{thin}", g.strip_suffix("]}").unwrap()))
            .dm(lv_dm("dm-0", "root", "vda1", 2000 * EXT, &ext4_of(2000 * EXT)))
            .mount_on("dm-0", "/", 2000 * EXT, GIB)
            .build();
        let r = lv_refused(&v, LV_BIGGER);
        assert!(r.contains("/ is on thin LV vg0/root; the new room goes to its pool with --fit vda=fill"), "{r}");
        // ... and the verdict says so in grow.lv, fill still growing.
        let g = verdict(&v, "vda", "sdb", LV_BIGGER).grow.unwrap();
        assert!(g.possible);
        let lv = g.lv.unwrap();
        assert!(!lv.possible && lv.to_bytes.is_none());
        assert!(lv.why.as_deref().is_some_and(|w| w.contains("/ is on thin LV vg0/root")), "{lv:?}");
        // raid1: version 1 grows a linear LV.
        let (d, _) = lv_disk(&ext4_of, "root", "/", false, 0);
        let v = crate::json::parse(
            &d.build()
                .compact()
                .replacen(r#""type":"striped","stripe_count":1"#, r#""type":"raid1","stripe_count":1"#, 1),
        )
        .unwrap();
        let r = lv_refused(&v, LV_BIGGER);
        assert!(r.contains("vg0/root is a raid1 LV, and version 1 grows a linear LV"), "{r}");
        // The origin of a classic snapshot.
        let n = 5119 - 256 - 100;
        let g = vg("vda1", 20 * G * 512, 5119, &[("root", n, vec![0]), ("swap_1", 256, vec![n]), ("snap", 100, vec![n + 256])]);
        let snap = r#", {"name": "snapshot0", "id": "bkoLVM-0000-0000-0000-0000-0000-00000b", "status": ["READ"], "flags": [],
                 "segments": [{"start_extent": 0, "extent_count": 4763, "type": "snapshot", "chunk_size": 8, "origin": "root", "cow_store": "snap"}]}]}"#;
        let v = D::gpt(LVM_TOTAL)
            .part(1, 2048, 20 * G, &pv(), "")
            .vg(format!("{}{snap}", g.strip_suffix("]}").unwrap()))
            .dm(lv_dm("dm-0", "root", "vda1", n * EXT, &ext4_of(n * EXT)))
            .mount_on("dm-0", "/", n * EXT, GIB)
            .build();
        let r = lv_refused(&v, LV_BIGGER);
        assert!(r.contains("vg0/root is the origin of a snapshot, and version 1 grows a linear LV"), "{r}");
        // Two PVs.
        let (d, _) = lv_disk(&ext4_of, "root", "/", false, 0);
        let two = d.build().compact().replacen(
            r#""device":"vda1"}]"#,
            r#""device":"vda1"},{"name":"pv1","id":"bkoLVM-0000-0000-0000-0000-0000-00000c","device_hint":"/dev/vdb1","dev_size_bytes":1073741824,"pe_start_bytes":1048576,"pe_count":255,"status":["ALLOCATABLE"],"device":"vdb1"}]"#,
            1,
        );
        assert_ne!(two, d.build().compact(), "the second PV went in");
        let f = fit_by(&crate::json::parse(&two).unwrap(), LV_BIGGER, By::FillLv);
        assert_eq!(f.problems[0].str_field("reason"), Some("multi_device"), "{:?}", f.problems);
        // Less than a MiB more: nothing grows, so fill-lv is refused.
        let (d, _) = lv_disk(&ext4_of, "root", "/", false, 0);
        let r = lv_refused(&d.build(), (LVM_TOTAL + 1024) * 512);
        assert!(r.contains("no logical volume grows"), "{r}");
    }

    #[test]
    fn lvm_refusals() {
        let part = 20 * G;
        let total = 2048 + part + 34;
        let smaller = (total - G) * 512;
        let root = 5119 - 256;
        // The largest volume is swap.
        let v = D::gpt(total)
            .part(1, 2048, part, &pv(), "")
            .vg(vg(
                "vda1",
                part * 512,
                5119,
                &[("swap_1", root, vec![0]), ("root", 256, vec![root])],
            ))
            .dm(lv_dm("dm-0", "swap_1", "vda1", root * EXT, &swap()))
            .dm(lv_dm(
                "dm-1",
                "root",
                "vda1",
                256 * EXT,
                &ext4(256 * EXT / 4096, Some(M)),
            ))
            .build();
        assert!(
            refused(&v, smaller, 50)
                .is("swap")
                .contains("is swap, which the fit never shrinks")
        );
        // Two volumes of the same size, with nothing free between them.
        let v = D::gpt(total)
            .part(1, 2048, part, &pv(), "")
            .vg(vg(
                "vda1",
                part * 512,
                5118,
                &[("a", 2559, vec![0]), ("b", 2559, vec![2559])],
            ))
            .dm(lv_dm(
                "dm-0",
                "a",
                "vda1",
                2559 * EXT,
                &ext4(2559 * EXT / 4096, Some(M)),
            ))
            .dm(lv_dm(
                "dm-1",
                "b",
                "vda1",
                2559 * EXT,
                &ext4(2559 * EXT / 4096, Some(M)),
            ))
            .build();
        assert!(
            refused(&v, smaller, 50)
                .is("tied")
                .contains("same size, so there's no one largest logical volume")
        );
        // The largest volume is a raw one, ext4 or not.
        let dm = lv_dm(
            "dm-0",
            "ct",
            "vda1",
            root * EXT,
            &ext4(root * EXT / 4096, Some(M)),
        );
        let raw = dm.replacen('{', r#"{"raw_volume": {"activated": true}, "#, 1);
        let v = D::gpt(total)
            .part(1, 2048, part, &pv(), "")
            .vg(vg("vda1", part * 512, 5119, &[("ct", 5119, vec![0])]))
            .dm(raw)
            .build();
        assert!(
            refused(&v, smaller, 50)
                .is("fs_unsupported")
                .contains("vg0/ct is a raw volume, which comes back byte for byte")
        );
        // The largest volume is striped.
        let v = D::gpt(total)
            .part(1, 2048, part, &pv(), "")
            .vg(vg(
                "vda1",
                part * 512,
                5119,
                &[("a", 4000, vec![0, 2000]), ("b", 1119, vec![4000])],
            ))
            .dm(lv_dm(
                "dm-0",
                "a",
                "vda1",
                4000 * EXT,
                &ext4(4000 * EXT / 4096, Some(M)),
            ))
            .dm(lv_dm(
                "dm-1",
                "b",
                "vda1",
                1119 * EXT,
                &ext4(1119 * EXT / 4096, Some(M)),
            ))
            .build();
        assert!(
            refused(&v, smaller, 50)
                .is("other")
                .contains("vg0/a is striped, and version 1 shrinks a linear one")
        );
        // A striped volume that would have to move: 97 free extents below
        // it, and the rest off the end of the linear volume below those.
        let v = D::gpt(total)
            .part(1, 2048, part, &pv(), "")
            .vg(vg(
                "vda1",
                part * 512,
                5119,
                &[("b", 4000, vec![0]), ("a", 1022, vec![4097, 4608])],
            ))
            .dm(lv_dm(
                "dm-0",
                "b",
                "vda1",
                4000 * EXT,
                &ext4(4000 * EXT / 4096, Some(8 * GIB / 4096)),
            ))
            .dm(lv_dm(
                "dm-1",
                "a",
                "vda1",
                1022 * EXT,
                &ext4(1022 * EXT / 4096, Some(M)),
            ))
            .mount("dm-0", 4000 * EXT, 2 * GIB)
            .build();
        assert!(
            refused(&v, smaller, 50)
                .is("other")
                .contains("vg0/a is striped, and it would have to move")
        );
        // A second physical volume somewhere else.
        let two = crate::json::parse(&lvm_disk(0).build().compact().replace(
            r#""device":"vda1"}]"#,
            r#""device":"vda1"},{"name":"pv1","id":"x","dev_size_bytes":1024,"pe_start_bytes":1048576,"pe_count":1,"device":"vdb1"}]"#,
        ))
        .unwrap();
        assert!(
            refused(&two, smaller, 50)
                .is("multi_device")
                .contains("has 2 physical volumes")
        );
        // The largest LV one of two devices of a btrfs: what the mount says is
        // in use is on both.  Free extents that cover the loss are enough, and
        // on one device it shrinks.
        let on_btrfs = |free: u64, devices: &str| {
            let root = 5119 - 256 - free;
            let v = D::gpt(LVM_TOTAL)
                .part(1, 2048, 20 * G, &pv(), "")
                .vg(vg(
                    "vda1",
                    20 * G * 512,
                    5119,
                    &[("root", root, vec![0]), ("swap_1", 256, vec![root])],
                ))
                .dm(lv_dm("dm-0", "root", "vda1", root * EXT, &btrfs(root * EXT)))
                .dm(lv_dm("dm-1", "swap_1", "vda1", 256 * EXT, &swap()))
                .mount("dm-0", root * EXT, GIB)
                .build();
            let pool = format!(
                r#""btrfs":[{{"uuid":"b7b7b7b7-0000-4000-8000-000000000003","devices":[{devices}]}}]"#
            );
            crate::json::parse(&v.compact().replace(r#""btrfs":[]"#, &pool)).unwrap()
        };
        let two = r#""dm-0","vdb1""#;
        let less = (LVM_TOTAL - G) * 512;
        assert!(
            refused(&on_btrfs(0, two), less, 50)
                .is("multi_device")
                .contains("vg0/root holds one of 2 devices of a btrfs filesystem")
        );
        fitted(&on_btrfs(512, two), less, 50);
        fitted(&on_btrfs(0, r#""dm-0""#), less, 50);
        // Thin pools and thin LVs hold no extents of their own: with
        // nothing else in the group, nothing can give any up.
        let thin = crate::json::parse(
            &lvm_disk(0)
                .build()
                .compact()
                .replace(r#""type":"striped""#, r#""type":"thin-pool""#),
        )
        .unwrap();
        let e = refused(&thin, smaller, 50);
        assert!(
            e.contains("--fit-largest: ") && !e.contains("has a thin-pool segment"),
            "{e}"
        );
    }

    #[test]
    fn a_table_fitted_before_is_recognised() {
        let v = boot_swap_root().build();
        let t = |size: u64| Target {
            disk: "vda".into(),
            path: "/dev/sdb".into(),
            size_bytes: size,
        };
        let sectors = |x: &Value| -> Vec<(u32, u64, u64)> {
            geom(x)
                .into_iter()
                .map(|(n, s, l)| (n as u32, s, l))
                .collect()
        };
        let same = sectors(&v);
        // The source's own table, on a target of the source's size: no fit.
        assert_eq!(wrote(&v, &t(64 * GIB), &same), None);
        // The root a GiB smaller, as a fit onto a 63 GiB disk wrote it.
        let (out, _) = fitted(&v, 63 * GIB, 5);
        let after = sectors(&out);
        assert_eq!(wrote(&v, &t(63 * GIB), &after), Some((3, -(G as i64), By::Pct(3))));
        // On that disk the source's own table is no fit of it either: every
        // percentage takes the GiB out of the root.
        assert_eq!(wrote(&v, &t(63 * GIB), &same), None);
        // Nor is the fitted table on a disk no fit of it leaves that way.
        assert_eq!(wrote(&v, &t(62 * GIB), &after), None);
        // A table of another layout altogether, and a half-written one.
        assert_eq!(
            wrote(
                &v,
                &t(63 * GIB),
                &[(1, 2048, 1024), (2, 4096, 1024), (3, 8192, 1024)]
            ),
            None
        );
        assert_eq!(wrote(&v, &t(63 * GIB), &after[..2]), None);
        // A partition someone resized by hand: a fit would have taken the
        // whole overrun, not four kilobytes of it.
        let mut by_hand = after.clone();
        by_hand[2].2 -= 8;
        assert_eq!(wrote(&v, &t(63 * GIB), &by_hand), None);
    }

    #[test]
    fn the_paths_it_writes_must_be_there() {
        let v = boot_swap_root().build();
        let mut x = v.clone();
        assert!(
            set_path(
                &mut x,
                &path(&["storage", "disks", "0", "size_bytes"]),
                Value::UInt(7)
            )
            .is_ok()
        );
        assert_eq!(at(&x, &["storage", "disks", "0", "size_bytes"]), 7);
        assert!(
            set_path(
                &mut x,
                &path(&["storage", "disks", "0", "nope"]),
                Value::UInt(7)
            )
            .unwrap_err()
            .contains("no key nope")
        );
        assert!(
            set_path(
                &mut x,
                &path(&["storage", "disks", "9", "size_bytes"]),
                Value::UInt(7)
            )
            .unwrap_err()
            .contains("no element 9")
        );
    }

    #[test]
    fn free_runs_and_compaction() {
        let mut used = vec![(0, 10), (20, 5)];
        assert_eq!(free_runs(30, &mut used).unwrap(), vec![(10, 10), (25, 5)]);
        let mut over = vec![(0, 10), (5, 5)];
        assert!(free_runs(30, &mut over).is_err());
        let mut past = vec![(0, 40)];
        assert!(free_runs(30, &mut past).is_err());
        let free = vec![(10, 10), (25, 5)];
        assert_eq!(take_from_top(&free, 3), vec![(27, 3)]);
        assert_eq!(take_from_top(&free, 8), vec![(17, 3), (25, 5)]);
        assert_eq!(below(&[(17, 3), (25, 5)], 20), 3);
        assert_eq!(below(&[(17, 3), (25, 5)], 30), 8);
        assert_eq!(below(&[(17, 3), (25, 5)], 0), 0);
    }

    /// Every scenario's dump and every fixture here, fitted to a target of
    /// each size: whatever comes back keeps the table sound.
    #[test]
    fn every_layout_keeps_the_table_sound() {
        let mut dumps: Vec<(String, Value)> = crate::scenarios::dumps()
            .into_iter()
            .map(|(n, v)| (n.to_string(), v))
            .collect();
        let root = 20 * G;
        let total = 2048 + root + 34;
        dumps.push(("fixture-gpt".into(), boot_swap_root().build()));
        dumps.push(("fixture-lvm".into(), lvm_disk(512).build()));
        dumps.push(("fixture-lvm-lv".into(), lvm_disk(0).build()));
        dumps.push((
            "fixture-mbr".into(),
            D::mbr(total)
                .part(1, 2048, G, &ext4_on(G, 512 * MIB), "")
                .part(
                    2,
                    2048 + G,
                    root - 3 * G,
                    &xfs((root - 3 * G) / 8, (root - 3 * G) / 32),
                    "",
                )
                .part(3, 2048 + root - 2 * G, 2 * G, &swap(), "")
                .mount("vda2", (root - 3 * G) * 512, GIB)
                .build(),
        ));
        dumps.push((
            "fixture-luks".into(),
            D::gpt(total)
                .part(1, 2048, root, &luks(16 * MIB), "")
                .dm(crypt_dm(
                    "dm-0",
                    "vda1",
                    root * 512 - 16 * MIB,
                    &ext4((root * 512 - 16 * MIB) / 4096, Some(GIB / 4096)),
                ))
                .mount("dm-0", root * 512 - 16 * MIB, 2 * GIB)
                .build(),
        ));
        let mut fits = 0;
        for (name, v) in dumps {
            for disk in v
                .at(&["storage", "disks"])
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
            {
                let Some(size) = u(&disk, "size_bytes").filter(|&s| s > 4 * MIB) else {
                    continue;
                };
                let dn = s(&disk, "name").unwrap_or_default();
                let sector = u(&disk, "logical_sector_size").unwrap_or(512).max(512);
                for delta in [
                    -(MIB as i64),
                    -4 * MIB as i64,
                    -(GIB as i64),
                    MIB as i64,
                    GIB as i64,
                ] {
                    if size as i64 + delta <= 4 * MIB as i64 {
                        continue;
                    }
                    let want = (size as i64 + delta) as u64;
                    let t = vec![Target {
                        disk: dn.clone(),
                        path: "/dev/sdz".into(),
                        size_bytes: want,
                    }];
                    for pct in [1, 50] {
                        let f = fit(&v, &t, pct);
                        let Some(out) = &f.v else { continue };
                        fits += 1;
                        check_sound(
                            &format!("{name} {dn} {delta} {pct}%"),
                            &v,
                            out,
                            &dn,
                            sector,
                            want,
                        );
                    }
                }
            }
        }
        assert!(fits > 20, "only {fits} of the layouts were fitted at all");
    }

    /// The fitted disk holds together: inside the disk, no overlaps, whole
    /// MiB moves, one partition resized, every identifier the source's.
    fn check_sound(what: &str, v: &Value, out: &Value, name: &str, sector: u64, size: u64) {
        let find = |x: &Value| {
            x.at(&["storage", "disks"])
                .and_then(Value::as_array)
                .and_then(|a| a.iter().find(|d| s(d, "name").as_deref() == Some(name)))
                .cloned()
                .unwrap()
        };
        let (was, now) = (find(v), find(out));
        assert_eq!(
            u(&now, "size_bytes"),
            Some(size - size % sector),
            "{what}: the disk's size"
        );
        let table = now.at(&["partition_table"]).cloned().unwrap_or(Value::Null);
        let gpt = s(&table, "type").as_deref() == Some("gpt");
        let total = (size - size % sector) / sector;
        let tail = if gpt {
            2 + (u(&table, "entry_count").unwrap_or(128) * u(&table, "entry_size").unwrap_or(128))
                .div_ceil(sector)
        } else {
            1
        };
        let last = total - tail;
        if gpt {
            assert_eq!(
                u(&table, "last_usable_lba"),
                Some(last),
                "{what}: the last usable LBA"
            );
            assert_eq!(
                u(&table, "backup_lba"),
                Some(total - 1),
                "{what}: the backup header"
            );
        }
        let parts = |d: &Value| {
            d.get("partitions")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        let (pw, pn) = (parts(&was), parts(&now));
        assert_eq!(pw.len(), pn.len(), "{what}: as many partitions");
        let mut resized = 0;
        let mut spans: Vec<(u64, u64, bool)> = Vec::new();
        for (a, b) in pw.iter().zip(pn.iter()) {
            let (s0, n0) = (u(a, "start_lba").unwrap(), u(a, "sectors").unwrap());
            let (s1, n1) = (u(b, "start_lba").unwrap(), u(b, "sectors").unwrap());
            assert_eq!(u(a, "number"), u(b, "number"), "{what}: the numbers");
            // Identifiers and everything else about it stay the source's.
            for k in [
                "uuid",
                "type",
                "partlabel",
                "attributes",
                "bootable",
                "name",
            ] {
                assert_eq!(
                    a.get(k),
                    b.get(k),
                    "{what}: {k} of partition {:?}",
                    u(a, "number")
                );
            }
            if n0 != n1 {
                resized += 1;
                assert_eq!(s0, s1, "{what}: a resized partition keeps its start");
                assert_eq!(
                    (n1 as i64 - n0 as i64).unsigned_abs() * sector % MIB,
                    0,
                    "{what}: whole MiB"
                );
            }
            if s0 != s1 {
                assert_eq!(n0, n1, "{what}: a moved partition keeps its size");
                assert_eq!(
                    (s1 as i64 - s0 as i64).unsigned_abs() * sector % MIB,
                    0,
                    "{what}: whole MiB"
                );
            }
            assert!(
                s1 + n1 - 1 <= last,
                "{what}: partition {:?} ends past {last}",
                u(a, "number")
            );
            if b.get("end_lba").is_some() {
                assert_eq!(u(b, "end_lba"), Some(s1 + n1 - 1), "{what}: end_lba");
            }
            if b.get("size_bytes").is_some() {
                assert_eq!(u(b, "size_bytes"), Some(n1 * sector), "{what}: size_bytes");
            }
            let inside = b.get("logical").and_then(Value::as_bool) == Some(true);
            spans.push((s1, n1, inside));
        }
        assert!(resized <= 1, "{what}: {resized} partitions changed size");
        // Primaries don't overlap each other; logical partitions lie inside
        // their extended one, so they're only held apart from each other.
        for pass in [false, true] {
            let mut these: Vec<(u64, u64)> = spans
                .iter()
                .filter(|x| x.2 == pass)
                .map(|x| (x.0, x.1))
                .collect();
            these.sort();
            for w in these.windows(2) {
                assert!(
                    w[0].0 + w[0].1 <= w[1].0,
                    "{what}: {:?} and {:?} overlap",
                    w[0],
                    w[1]
                );
            }
        }
        // The table's own identity, and every filesystem's, are untouched.
        for k in [
            "disk_guid",
            "disk_signature",
            "first_usable_lba",
            "entry_count",
            "entry_size",
        ] {
            assert_eq!(
                was.at(&["partition_table", k]),
                now.at(&["partition_table", k]),
                "{what}: {k}"
            );
        }
        assert_eq!(
            uuids(v),
            uuids(out),
            "{what}: the filesystem and container identifiers"
        );
    }

    /// Every identifier anywhere in the dump.
    fn uuids(v: &Value) -> Vec<String> {
        let mut out = Vec::new();
        walk(v, &mut out);
        out.sort();
        out
    }

    fn walk(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Obj(kv) => {
                for (k, x) in kv {
                    if k.contains("uuid") || k.contains("label") || k == "id" || k == "name" {
                        out.push(format!("{k}={}", x.compact()));
                    }
                    walk(x, out);
                }
            }
            Value::Arr(a) => a.iter().for_each(|x| walk(x, out)),
            _ => {}
        }
    }

    /// OG4 C-LOAD (4Kn): a GPT disk of 4096-byte logical sectors, every
    /// count in 4096-byte units: swap at 256 (1 MiB), the largest an ext4,
    /// and a FAT after it whose BPB records its start (4096-byte BPB
    /// sectors).  SECTORS is the root's size; the table ends 6 sectors
    /// (128 x 128-byte entries in 4 sectors, and the header) short of the
    /// disk's end.
    fn dump_4kn(root: u64) -> (u64, Value) {
        const SS: u64 = 4096;
        let sw = 256 * MIB / SS;
        let fat = 256 * MIB / SS;
        let root_start = 256 + sw;
        let fat_start = root_start + root;
        let total = fat_start + fat + 5;
        let part = |n: u32, start: u64, sectors: u64, content: &str| {
            format!(
                r#"{{"name": "nvme0n1p{n}", "number": {n}, "start_lba": {start}, "end_lba": {}, "sectors": {sectors},
                     "start_bytes": {}, "size_bytes": {}, "type": "0fc63daf-8483-4772-8e79-3d69d8477de4",
                     "uuid": "aa000000-0000-4000-8000-00000000000{n}", "partlabel": "p{n}", "attributes": "0x0000000000000000",
                     "matches_kernel": true, "content": {content}}}"#,
                start + sectors - 1,
                start * SS,
                sectors * SS
            )
        };
        let vfat4k = format!(
            r#"{{"type": "vfat", "usage": "filesystem", "uuid": "1234-ABCD", "label": "DATA", "fat_bits": 32,
                 "bytes_per_sector": 4096, "sectors_per_cluster": 1, "fats": 2, "reserved_sectors": 32,
                 "root_entries": 0, "hidden_sectors": {fat_start}, "media": 248, "total_sectors": {fat}}}"#
        );
        let parts = [
            part(1, 256, sw, &swap()),
            part(2, root_start, root, &ext4(root, Some(root / 2))),
            part(3, fat_start, fat, &vfat4k),
        ];
        let text = format!(
            r#"{{"format": "bko-holt", "schema": 1, "privileged": true, "host": {{"hostname": "t"}},
                 "os": {{"id": "debian", "version_id": "13"}}, "firmware": {{"mode": "uefi"}},
                 "storage": {{
                   "disks": [{{"name": "vda", "kind": "disk", "size_bytes": {}, "size": "{}", "logical_sector_size": 4096,
                     "physical_sector_size": 4096, "model": null, "serial": null, "wwid": null,
                     "partition_table": {{"type": "gpt", "sector_size": 4096, "disk_guid": "aa000000-0000-4000-8000-0000000000ff",
                       "first_usable_lba": 6, "last_usable_lba": {}, "entries_lba": 2, "entry_count": 128, "entry_size": 128,
                       "primary_header_ok": true, "backup_header": "ok", "backup_lba": {}, "backup_at_end": true,
                       "protective_mbr": {{"present": true, "hybrid": false, "entries": [
                         {{"number": 1, "start_lba": 1, "sectors": {}, "size_bytes": {}, "type": "0xee", "bootable": false}}]}}}},
                     "partitions": [{}], "content": null}}],
                   "md_arrays": [], "dm_devices": [], "lvm": {{"volume_groups": []}},
                   "btrfs": [], "mounts": [{{"target": "/", "source": "/dev/nvme0n1p2", "device": "nvme0n1p2", "fstype": "ext4",
                     "size_bytes": {}, "used_bytes": {}, "available_bytes": {}}}], "fstab": []}}}}"#,
            total * SS,
            human(total * SS),
            total - 6,
            total - 1,
            total - 1,
            (total - 1) * SS,
            parts.join(", "),
            root * SS,
            root * SS / 4,
            root * SS / 2,
        );
        (
            total,
            crate::json::parse(&text).unwrap_or_else(|e| panic!("{e} in {text}")),
        )
    }

    /// OG4 C-LOAD (4Kn): `--fit-largest` on a 4Kn disk counts in 4096-byte
    /// sectors throughout: 1 MiB is 256 of them, a 1 GiB smaller target
    /// takes 262144 from the largest, a 2 GiB bigger one gives it 524288,
    /// the partition after it moves by as many and its FAT is told its new
    /// start in the same units, and the GPT's last usable LBA, backup and
    /// protective entry follow the new end with a 4-sector entry table.
    /// No figure is a 512-byte count (8 times as many).
    #[test]
    fn a_4kn_disk_fits_in_4096_byte_sectors() {
        const SS: u64 = 4096;
        let root = 20 * GIB / SS;
        let (total, v) = dump_4kn(root);
        let old = geom(&v);
        let tbl = |out: &Value, k: &str| at(out, &["storage", "disks", "0", "partition_table", k]);
        for (size, delta) in [
            ((total * SS) - GIB, -(GIB as i64 / SS as i64)),
            ((total * SS) + 2 * GIB, 2 * GIB as i64 / SS as i64),
        ] {
            let (out, f) = fitted(&v, size, 10);
            let new_total = size / SS;
            let new = geom(&out);
            assert_eq!(new[0], old[0], "the swap before the largest stays");
            assert_eq!(
                new[1],
                (2, old[1].1, (old[1].2 as i64 + delta) as u64),
                "the root changes by whole MiB of 256 sectors"
            );
            assert_eq!(
                new[2],
                (3, (old[2].1 as i64 + delta) as u64, old[2].2),
                "the FAT after it moves"
            );
            assert_eq!(delta.unsigned_abs() % 256, 0);
            let p = |i: &str, k: &str| at(&out, &["storage", "disks", "0", "partitions", i, k]);
            assert_eq!(p("1", "size_bytes"), new[1].2 * SS);
            assert_eq!(p("1", "end_lba"), new[1].1 + new[1].2 - 1);
            assert_eq!(p("2", "start_bytes"), new[2].1 * SS);
            assert_eq!(
                at(
                    &out,
                    &[
                        "storage",
                        "disks",
                        "0",
                        "partitions",
                        "2",
                        "content",
                        "hidden_sectors"
                    ]
                ),
                new[2].1,
                "the moved FAT's BPB start, in its 4096-byte sectors"
            );
            assert_eq!(
                at(
                    &out,
                    &[
                        "storage",
                        "disks",
                        "0",
                        "partitions",
                        "1",
                        "content",
                        "blocks"
                    ]
                ),
                new[1].2,
                "the ext4 fills its partition: a 4 KiB block is a sector"
            );
            assert_eq!(tbl(&out, "last_usable_lba"), new_total - 6);
            assert_eq!(tbl(&out, "backup_lba"), new_total - 1);
            assert_eq!(
                at(
                    &out,
                    &[
                        "storage",
                        "disks",
                        "0",
                        "partition_table",
                        "protective_mbr",
                        "entries",
                        "0",
                        "sectors"
                    ]
                ),
                new_total - 1
            );
            assert_eq!(at(&out, &["storage", "disks", "0", "size_bytes"]), size);
            assert_eq!(f.disks.len(), 1);
            assert_eq!(f.disks[0].sector, SS);
            // The partition end the table's last usable LBA allows: exactly
            // filled, nothing left over in 4096-byte units.
            assert_eq!(new[2].1 + new[2].2 - 1, new_total - 6);
        }
        // A target 1 MiB minus a sector smaller is rounded to whole 4096-byte
        // sectors and the largest still loses one whole MiB (256 sectors).
        let (out, _) = fitted(&v, total * SS - MIB + SS + 100, 10);
        assert_eq!(geom(&out)[1].2, root - 256);
    }

    /// `used_beyond_mounts` takes a pool by its GUID, so a stale exported
    /// pool of the same name on another disk neither lends its partition
    /// the imported pool's figure nor hides it; with no GUID, a name two
    /// pools share gives nothing.
    #[test]
    fn used_beyond_mounts_matches_pools_by_guid() {
        let member = |name: &str, guid: &str| {
            format!(
                r#"{{"name":"{name}","start_lba":2048,"sectors":1000000,"content":{{"type":"zfs_member","label":"zroot","pool_name":"zroot","uuid":"{guid}","pool_guid":"{guid}"}}}}"#
            )
        };
        let dump = |labels: &str, a: &str, b: &str| {
            crate::json::parse(&format!(
                r#"{{"storage":{{"disks":[{{"name":"vtbd0","partitions":[{a}]}},{{"name":"vtbd1","partitions":[{b}]}}],
                "zfs":{{"pools_from_labels":[{labels}],
                "tools":{{"imported_pools":[{{"name":"zroot","properties":{{"guid":"111"}},"allocated":7000000,"free":1}}]}}}}}}}}"#
            ))
            .unwrap()
        };
        let stale = r#"{"name":"zroot","pool_guid":"222","member_devices":["vtbd1p3"]}"#;
        let live = r#"{"name":"zroot","pool_guid":"111","member_devices":["vtbd0p3"]}"#;
        let v = dump(&format!("{stale},{live}"), &member("vtbd0p3", "111"), &member("vtbd1p3", "222"));
        assert_eq!(used_beyond_mounts(&v, "vtbd0p3"), Some(7_000_000));
        assert_eq!(used_beyond_mounts(&v, "vtbd1p3"), None);
        // No GUID in the content: by name, and only when one pool has it.
        let bare = r#"{"name":"vtbd0p3","content":{"type":"zfs_member","label":"zroot"}}"#;
        let v = dump(live, bare, r#"{"name":"vtbd1p1"}"#);
        assert_eq!(used_beyond_mounts(&v, "vtbd0p3"), Some(7_000_000));
        let v = dump(&format!("{stale},{live}"), bare, r#"{"name":"vtbd1p1"}"#);
        assert_eq!(used_beyond_mounts(&v, "vtbd0p3"), None);
    }

    /// A slice's disklabel partitions are its name and one letter, or start
    /// inside it: `DragonFly`'s vbd0s10a isn't vbd0s1's, and a start or size
    /// near u64's end doesn't wrap into a match.
    #[test]
    fn used_beyond_mounts_sums_only_the_slices_label() {
        let v = crate::json::parse(
            r#"{"storage":{"disks":[{"name":"vbd0",
            "partitions":[{"name":"vbd0s1","start_lba":63,"sectors":1000},
                          {"name":"vbd0s10","start_lba":2000,"sectors":1000},
                          {"name":"vbd0s2","start_lba":18446744073709551000,"sectors":18446744073709551000}],
            "label_partitions":[{"name":"vbd0s1a","start_lba":null},{"name":"vbd0s1d","start_lba":null},
                                {"name":"vbd0s10a","start_lba":null},{"name":"x0","start_lba":100},
                                {"name":"y0","start_lba":18446744073709551100}]}],
            "mounts":[{"device":"vbd0s1d","target":"/","used_bytes":3000000},
                      {"device":"vbd0s1a","target":"/boot","used_bytes":1000000},
                      {"device":"vbd0s10a","target":"/data","used_bytes":5000000},
                      {"device":"x0","target":"/x","used_bytes":9},
                      {"device":"y0","target":"/y","used_bytes":7}]}}"#,
        )
        .unwrap();
        assert_eq!(used_beyond_mounts(&v, "vbd0s1"), Some(4_000_009));
        assert_eq!(used_beyond_mounts(&v, "vbd0s10"), Some(5_000_000));
        assert_eq!(used_beyond_mounts(&v, "vbd0s2"), None);
    }

    // ---- Mutation audit 2026-12-14 -------------------------------------

    /// V with the first FROM in its compact JSON replaced by TO.
    fn edited(v: &Value, from: &str, to: &str) -> Value {
        let text = v.compact();
        assert!(text.contains(from), "{from} not in {text}");
        crate::json::parse(&text.replacen(from, to, 1)).unwrap()
    }

    /// A moving partition whose boot code load puts back byte for byte is
    /// refused, as one with an ESP image is.
    #[test]
    fn a_moving_partition_with_held_boot_code_is_refused() {
        let root = 20 * G;
        let total = 2048 + root + 2 * M + 34;
        let v = D::gpt(total)
            .part(1, 2048, root, &ext4_on(root, 16 * GIB), "")
            .part(2, 2048 + root, 2 * M, &swap(), r#""boot_code": {"image_b64": "AAA="}"#)
            .mount("vda1", 20 * GIB, GIB)
            .build();
        assert!(
            refused(&v, (total - M) * 512, 50)
                .is("moves_bytes")
                .contains("vda2 would have to move")
        );
    }

    /// Every partition a fit writes ends inside the new table's usable
    /// sectors, at each target size around a whole MiB, on GPT and MBR,
    /// whether its last partition runs to the source's end or short of it.
    #[test]
    fn no_partition_ends_past_the_new_tables_end() {
        let root = 20 * G;
        for gpt in [true, false] {
            // The GPT's last usable sector is 34 from the end, counting from 0.
            let tail = if gpt { 33 } else { 0 };
            let total = 2048 + root + tail;
            let d = if gpt { D::gpt(total) } else { D::mbr(total) };
            let v = d
                .part(1, 2048, root, &ext4_on(root, 16 * GIB), "")
                .mount("vda1", 20 * GIB, GIB)
                .build();
            for less in (0..4).chain(M - 2..M + 3).chain(2 * M - 2..2 * M + 3) {
                let new_total = total - less;
                let f = fit(&v, &one_target(new_total * 512), 50);
                assert!(f.problems.is_empty(), "gpt {gpt}, {less} less: {:?}", f.problems);
                let out = f.v.as_ref().unwrap_or(&v);
                let (_, start, sectors) = geom(out)[0];
                assert!(
                    start + sectors <= new_total - tail,
                    "gpt {gpt}, {less} less: ends before sector {}, the table's end is {}",
                    start + sectors,
                    new_total - tail
                );
            }
        }
    }

    /// An MBR growth stops where the entry of a partition that moves does,
    /// not just the largest's own.
    #[test]
    fn mbr_growth_keeps_a_moved_partition_in_reach() {
        let root = 3_774_873_600;
        let after = 2 * G;
        let total = 2048 + root + after;
        let v = D::mbr(total)
            .part(1, 2048, root, &ext4_on(root, 512 * GIB), "")
            .part(2, 2048 + root, after, &swap(), "")
            .mount("vda1", root * 512, 256 * GIB)
            .build();
        let (out, _) = fitted(&v, 4 << 40, 50);
        let (_, start, sectors) = geom(&out)[1];
        assert!(
            start + sectors - 1 <= MBR_LAST,
            "vda2 ends at {}, past what an MBR entry reaches",
            start + sectors - 1
        );
        assert!(geom(&out)[0].2 > root, "the largest still grows");
    }

    /// A partition that moves has every form of its start and end moved with
    /// it (boot stages read `start_bytes`).
    #[test]
    fn a_moved_partitions_bytes_and_end_follow_its_start() {
        let root = 20 * G;
        let total = 2048 + root + 2 * G + 34;
        let v = D::gpt(total)
            .part(1, 2048, root, &ext4_on(root, 16 * GIB), "")
            .part(2, 2048 + root, 2 * G, &swap(), "")
            .mount("vda1", 20 * GIB, GIB)
            .build();
        for size in [(total - G) * 512, (total + G) * 512] {
            let (out, _) = fitted(&v, size, 50);
            for i in ["0", "1"] {
                let n = |k: &str| at(&out, &["storage", "disks", "0", "partitions", i, k]);
                let start = n("start_lba");
                assert_eq!(n("start_bytes"), start * 512, "partition {i}");
                assert_eq!(n("end_lba"), start + n("sectors") - 1, "partition {i}");
                assert_eq!(n("size_bytes"), n("sectors") * 512, "partition {i}");
            }
        }
    }

    /// The GPT's tail is as long as the source's entry table, so a longer
    /// one than the usual 128 entries still has its room at the new end.
    #[test]
    fn a_long_gpt_entry_table_keeps_its_room_at_the_end() {
        let root = 20 * G;
        // 256 entries of 128 bytes: 64 sectors, and the header's two.
        let total = 2048 + root + 66;
        let v = D::gpt(total)
            .part(1, 2048, root, &ext4_on(root, 16 * GIB), "")
            .mount("vda1", 20 * GIB, GIB)
            .build();
        let v = edited(&v, r#""entry_count":128"#, r#""entry_count":256"#);
        let new_total = total - G;
        let (out, _) = fitted(&v, new_total * 512, 50);
        let last = at(
            &out,
            &["storage", "disks", "0", "partition_table", "last_usable_lba"],
        );
        assert_eq!(last, new_total - 66);
        let (_, start, sectors) = geom(&out)[0];
        assert!(start + sectors - 1 <= last);
    }

    /// Only the protective entry reaches the new end: a hybrid MBR's other
    /// entries keep the source's figures.
    #[test]
    fn a_hybrid_mbrs_other_entries_are_left_alone() {
        let (total, d) = one_root(16 * GIB);
        let other = r#"{"number":2,"start_lba":2048,"sectors":4096,"size_bytes":2097152,"type":"0x0c","bootable":true}"#;
        let v = edited(
            &d.build(),
            r#""type":"0xee","bootable":false}"#,
            &format!(r#""type":"0xee","bootable":false}},{other}"#),
        );
        let (out, _) = fitted(&v, (total - G) * 512, 10);
        let entry = |x: &Value, i: &str| {
            x.at(&["storage", "disks", "0", "partition_table", "protective_mbr", "entries", i])
                .map(Value::compact)
        };
        assert_eq!(entry(&out, "1"), entry(&v, "1"));
        assert_ne!(entry(&out, "0"), entry(&v, "0"));
    }

    /// A hybrid MBR's entries follow the partitions they name (audit
    /// fit-1): the largest's its new length, a moved one's its new start,
    /// their CHS bytes left for load to compute; an 0xEE entry that didn't
    /// reach the source's end stays as it was; one over bytes the fit moves
    /// that names no partition exactly refuses the fit.
    #[test]
    fn a_hybrid_mbrs_entries_follow_their_partitions() {
        let root = 20 * G;
        let total = 2048 + root + 2 * M + 34;
        let v = D::gpt(total)
            .part(1, 2048, root, &ext4_on(root, 16 * GIB), "")
            .part(2, 2048 + root, 2 * M, &swap(), "")
            .mount("vda1", 20 * GIB, GIB)
            .build();
        let entry = |n: u32, start: u64, sectors: u64, ty: &str| {
            format!(
                r#"{{"number":{n},"start_lba":{start},"sectors":{sectors},"start_bytes":{},"size_bytes":{},"type":"{ty}","bootable":false,"chs_start":"aabbcc","chs_end":"ddeeff"}}"#,
                start * 512,
                sectors * 512
            )
        };
        let hybrid = |entries: &[String]| {
            let mut x = edited(
                &v,
                &format!(r#""sectors":{},"size_bytes":{},"type":"0xee","bootable":false}}"#, total - 1, (total - 1) * 512),
                &format!(r#""sectors":2047,"size_bytes":{},"type":"0xee","bootable":false}},{}"#, 2047 * 512, entries.join(",")),
            );
            x = edited(&x, r#""hybrid":false"#, r#""hybrid":true"#);
            x
        };
        let v1 = hybrid(&[entry(2, 2048, root, "0x83"), entry(3, 2048 + root, 2 * M, "0x82")]);
        let (out, _) = fitted(&v1, (total - M) * 512, 10);
        let e = |x: &Value, i: &str, k: &str| {
            x.at(&["storage", "disks", "0", "partition_table", "protective_mbr", "entries", i, k])
                .map(Value::compact)
                .unwrap_or_default()
        };
        // The 0xEE entry covered sectors 1-2047 only: it still does.
        assert_eq!(e(&out, "0", "sectors"), (2047u64).to_string());
        assert_eq!(e(&out, "1", "start_lba"), (2048u64).to_string());
        assert_eq!(e(&out, "1", "sectors"), (root - M).to_string());
        // Both ends past CHS's reach before and after: the source's bytes.
        assert_eq!(e(&out, "1", "chs_start"), "\"aabbcc\"");
        assert_eq!(e(&out, "1", "chs_end"), "\"ddeeff\"");
        assert_eq!(e(&out, "2", "start_lba"), (2048 + root - M).to_string());
        assert_eq!(e(&out, "2", "start_bytes"), ((2048 + root - M) * 512).to_string());
        assert_eq!(e(&out, "2", "sectors"), (2 * M).to_string());
        assert_eq!(e(&out, "2", "chs_start"), "\"aabbcc\"");
        assert_eq!(geom(&out)[1].1, 2048 + root - M);
        // An entry over half of the moved swap partition can't follow it.
        let v2 = hybrid(&[entry(2, 2048 + root, M, "0x82")]);
        assert!(
            refused(&v2, (total - M) * 512, 10)
                .is("other")
                .contains("lists sectors 41945088+2048 (type 0x82): the fit would move or cut what they hold")
        );
        // Nor one past the largest's new end, inside it.
        let v3 = hybrid(&[entry(2, 2048 + root - M, M, "0x0c")]);
        assert!(refused(&v3, (total - M) * 512, 10).is("other").contains("can't follow"));
        // One wholly before it stays.
        let v4 = hybrid(&[entry(2, 2048, M, "0x0c")]);
        let (out, _) = fitted(&v4, (total - M) * 512, 10);
        assert_eq!(e(&out, "1", "chs_end"), "\"ddeeff\"");
        assert_eq!(e(&out, "1", "sectors"), (M).to_string());

        // Within CHS's reach, a sector that moves gets its CHS computed
        // again (load's writetable::pmbr_area): null here.
        let small = 2 * G;
        let st = 2048 + small + 2 * M + 34;
        let w = D::gpt(st)
            .part(1, 2048, small, &ext4_on(small, GIB), "")
            .part(2, 2048 + small, 2 * M, &swap(), "")
            .mount("vda1", 2 * GIB, GIB / 2)
            .build();
        let ee = |x: &Value, start: u64, n: u64, more: &[String]| {
            let mut x = edited(
                x,
                &format!(r#""start_lba":1,"sectors":{},"size_bytes":{},"type":"0xee","bootable":false}}"#, st - 1, (st - 1) * 512),
                &format!(r#""start_lba":{start},"sectors":{n},"size_bytes":{},"type":"0xee","bootable":false,"chs_start":"aabbcc","chs_end":"ddeeff"}}{}"#, n * 512, more.iter().map(|m| format!(",{m}")).collect::<String>()),
            );
            x = edited(&x, r#""hybrid":false"#, r#""hybrid":true"#);
            x
        };
        let w1 = ee(&w, 1, 2047, &[entry(2, 2048, small, "0x83"), entry(3, 2048 + small, 2 * M, "0x82")]);
        let (out, _) = fitted(&w1, (st - M) * 512, 10);
        assert_eq!(e(&out, "1", "sectors"), (small - M).to_string());
        assert_eq!(e(&out, "1", "chs_start"), "\"aabbcc\"");
        assert_eq!(e(&out, "1", "chs_end"), "null");
        assert_eq!(e(&out, "2", "chs_start"), "null");
        assert_eq!(e(&out, "2", "chs_end"), "null");
        // The 0xEE entry after the largest, to the disk's end (gdisk's
        // biggest gap): it moves with what follows the largest and reaches
        // the new end, so it neither overlaps the largest's entry nor
        // passes the disk.
        let w2 = ee(&w, 2048 + small, st - 2048 - small, &[entry(2, 2048, small, "0x07")]);
        for (size, to) in [(st - M, 2048 + small - M), (st + 4 * M, 2048 + small + 4 * M)] {
            let (out, _) = fitted(&w2, size * 512, 100);
            assert_eq!(e(&out, "0", "start_lba"), to.to_string(), "{size}");
            assert_eq!(e(&out, "0", "sectors"), (size - to).to_string(), "{size}");
            assert_eq!(e(&out, "0", "chs_start"), "null");
            assert_eq!(e(&out, "1", "sectors"), (to - 2048).to_string(), "{size}");
        }
        // One that ends where the largest does (the gap before a hybrid
        // entry after it) ends where the largest now does.
        let w3 = ee(&w, 1, 2048 + small - 1, &[entry(2, 2048 + small, 2 * M, "0x82")]);
        let (out, _) = fitted(&w3, (st - M) * 512, 10);
        assert_eq!(e(&out, "0", "start_lba"), "1");
        assert_eq!(e(&out, "0", "sectors"), (2048 + small - M - 1).to_string());
        assert_eq!(e(&out, "0", "chs_start"), "\"aabbcc\"");
        assert_eq!(e(&out, "0", "chs_end"), "null");
        assert_eq!(e(&out, "1", "start_lba"), (2048 + small - M).to_string());
        let (out, _) = fitted(&w3, (st + 4 * M) * 512, 100);
        assert_eq!(e(&out, "0", "sectors"), (2048 + small + 4 * M - 1).to_string());
        assert_eq!(e(&out, "1", "start_lba"), (2048 + small + 4 * M).to_string());
        // One that ends in the bytes the fit cuts can't follow.
        let w5 = ee(&w, 1, 2048 + small - M / 2, &[entry(2, 2048 + small, 2 * M, "0x82")]);
        assert!(refused(&w5, (st - M) * 512, 10).is("other").contains("the entry can't follow"));
        // A lone 0xEE entry short of the end (a plain protective MBR) is
        // stretched to the new end, as before.
        let w4 = edited(
            &w,
            &format!(r#""sectors":{},"size_bytes":{},"type":"0xee""#, st - 1, (st - 1) * 512),
            &format!(r#""sectors":{},"size_bytes":{},"type":"0xee""#, st - 40, (st - 40) * 512),
        );
        let (out, _) = fitted(&w4, (st - M) * 512, 10);
        assert_eq!(e(&out, "0", "sectors"), (st - M - 1).to_string());
    }

    /// A kept LUKS2 header (`--luks-header`'s) records its segment's size:
    /// only a `dynamic` one opens on a device of another size.
    #[test]
    fn a_kept_luks_header_with_a_fixed_segment_is_refused() {
        let root = 20 * G;
        let total = 2048 + root + 34;
        let off = 16 * MIB;
        let inner = root * 512 - off;
        let disk = D::gpt(total)
            .part(1, 2048, root, &luks(off), "")
            .dm(crypt_dm("dm-0", "vda1", inner, &ext4(inner / 4096, Some(inner / 8192))))
            .mount("dm-0", inner, 4 * GIB)
            .build();
        let kept = edited(
            &disk,
            r#""mounts":"#,
            r#""luks_headers":[{"device":"vda1","file":"vda1.luks"}],"mounts":"#,
        );
        let sized = |v: &Value, size: &str| {
            edited(v, r#""sector_size":512}}"#, &format!(r#""sector_size":512,"size":"{size}"}}}}"#))
        };
        for size in [(total - G) * 512, (total + G) * 512] {
            let fixed = sized(&kept, &inner.to_string());
            assert!(
                refused(&fixed, size, 50)
                    .is("kept_luks_header")
                    .contains("fixed segment size")
            );
            let (out, _) = fitted(&sized(&kept, "dynamic"), size, 50);
            assert_ne!(geom(&out), geom(&disk));
        }
    }

    /// A shrunk ext must keep 5% more inodes than it has in use, not merely
    /// enough for them.
    #[test]
    fn a_shrunk_ext_keeps_inodes_to_spare() {
        let blocks = 3_538_432;
        let root = blocks * 8;
        let total = 2048 + root + 34;
        // 108 groups' 3466368 inodes, 3.3 M in use: the 105 groups' 3370080
        // hold them, with less than 5% over.
        let ext = ext4_full(blocks, 2_000_000)
            .replace(r#""free_inodes": 3426368"#, r#""free_inodes": 166368"#);
        let v = D::gpt(total)
            .part(1, 2048, root, &ext, "")
            .mount("vda1", blocks * 4096, 6 * GIB)
            .build();
        let e = refused(&v, (total - 464_835_584 / 512) * 512, 9).is("inodes");
        assert!(e.contains("3300000 inodes in use"), "{e}");
    }

    /// A shrinking linear LV of two segments gives up its last logical
    /// extents: the second segment goes, empty ones aren't left in the group,
    /// and the first is trimmed from its end.
    #[test]
    fn a_shrunk_lv_loses_its_last_segment_first() {
        let part = 20 * G;
        // root: 4000 extents, then 100 more past swap; 763 free at the end.
        // A shrink of 4 GiB (1024 extents) takes those and 261 of root's.
        let v = D::gpt(LVM_TOTAL)
            .part(1, 2048, part, &pv(), "")
            .vg(vg(
                "vda1",
                part * 512,
                5119,
                &[("root", 4100, vec![0]), ("swap_1", 256, vec![4000])],
            ))
            .dm(lv_dm("dm-0", "root", "vda1", 4100 * EXT, &ext4_of(4100 * EXT)))
            .dm(lv_dm("dm-1", "swap_1", "vda1", 256 * EXT, &swap()))
            .mount("dm-0", 4100 * EXT, 2 * GIB)
            .build();
        let v = edited(
            &v,
            r#""segments":[{"start_extent":0,"extent_count":4100,"type":"striped","stripe_count":1,"stripes":["pv0",0]}]"#,
            r#""segments":[{"start_extent":0,"extent_count":4000,"type":"striped","stripe_count":1,"stripes":["pv0",0]},{"start_extent":4000,"extent_count":100,"type":"striped","stripe_count":1,"stripes":["pv0",4256]}]"#,
        );
        let (out, f) = fitted(&v, (LVM_TOTAL - 4 * G) * 512, 50);
        assert_eq!(vg_at(&out, &["physical_volumes", "0", "pe_count"]), 5119 - 1024);
        // 763 free, so root gives up 261: its 100 and 161 of the first.
        assert_eq!(
            out.at(&["storage", "lvm", "volume_groups", "0", "logical_volumes", "0", "segments"])
                .map(Value::compact),
            Some(
                r#"[{"start_extent":0,"extent_count":3839,"type":"striped","stripe_count":1,"stripes":["pv0",0]}]"#
                    .to_string()
            ),
            "{:?}",
            f.disks[0].notes
        );
        assert_eq!(vg_at(&out, &["logical_volumes", "0", "size_bytes"]), 3839 * EXT);
        assert_eq!(at(&out, &["storage", "dm_devices", "0", "size_bytes"]), 3839 * EXT);
    }

    /// A resized ext keeps the share of its blocks reserved, not the count
    /// (load sets it with tune2fs -r, which refuses more than half).
    #[test]
    fn a_resized_ext_keeps_its_reserved_share() {
        let blocks = 3_538_432;
        let root = blocks * 8;
        let total = 2048 + root + 34;
        let v = D::gpt(total)
            .part(1, 2048, root, &ext4_full(blocks, 2_000_000), "")
            .mount("vda1", blocks * 4096, 2 * GIB)
            .build();
        for size in [(total - 8 * G) * 512, (total + 8 * G) * 512] {
            let f = fit_by(&v, size, By::Fill);
            assert!(f.problems.is_empty(), "{:?}", f.problems);
            let c = ["storage", "disks", "0", "partitions", "0", "content"];
            let c = f.v.as_ref().unwrap().at(&c).unwrap();
            let (got, n) = (at(c, &["reserved_blocks"]), at(c, &["blocks"]));
            assert_ne!(n, blocks);
            // 176921 of 3538432: 5%, as resize2fs rounds it.
            assert!(
                got.abs_diff(n * 176_921 / blocks) <= 1,
                "{got} of {n} blocks reserved"
            );
        }
    }

    /// A table with a partition more than the fit wrote is someone's own
    /// (`wrote`), even though every partition of the fit's is in it.
    #[test]
    fn a_fitted_table_with_a_partition_added_is_not_recognised() {
        let (total, d) = one_root(16 * GIB);
        let v = d.build();
        let size = (total + 30 * G) * 512;
        let f = fit_by(&v, size, By::Fill);
        let mut have: Vec<(u32, u64, u64)> = geom(f.v.as_ref().unwrap())
            .into_iter()
            .map(|(n, s, l)| (n as u32, s, l))
            .collect();
        let t = one_target(size).remove(0);
        assert!(wrote(&v, &t, &have).is_some());
        have.push((2, total + 30 * G, G));
        assert_eq!(wrote(&v, &t, &have), None);
    }

    /// Audit mut-4: thin volumes and their pool hold no extents of their
    /// own.  A volume group with them that shrinks by less than its free
    /// extents resizes no volume, so nothing on a thin one is refitted or
    /// refused.  The pool has its `-pool` device-mapper layer, as an active
    /// one does.
    #[test]
    #[ignore = "mut-4: --fit counts thin volumes in a shrinking group"]
    fn a_shrinking_group_leaves_thin_volumes_alone() {
        let g = vg(
            "vda1",
            20 * G * 512,
            5119,
            &[("pool_tdata", 4000, vec![0]), ("pool_tmeta", 16, vec![4000])],
        );
        let thin = format!(
            r#", {{"name": "pool", "id": "bkoLVM-0000-0000-0000-0000-0000-000009", "status": ["READ", "WRITE", "VISIBLE"], "flags": [], "size_bytes": {},
                 "segments": [{{"start_extent": 0, "extent_count": 4000, "type": "thin-pool", "pool": "pool_tdata", "metadata": "pool_tmeta"}}], "data_used_bytes": 0}},
                {{"name": "root", "id": "bkoLVM-0000-0000-0000-0000-0000-00000a", "status": ["READ", "WRITE", "VISIBLE"], "flags": [], "size_bytes": {},
                 "segments": [{{"start_extent": 0, "extent_count": 2000, "type": "thin", "thin_pool": "pool"}}]}}]}}"#,
            4000 * EXT,
            2000 * EXT
        );
        let vgj = format!("{}{thin}", g.strip_suffix("]}").unwrap());
        let bytes = 2000 * EXT;
        let mut wrong = Vec::new();
        for (what, content) in [
            ("ext4", ext4(bytes / 4096, Some(bytes / 8192))),
            ("btrfs", btrfs(bytes)),
        ] {
            let v = D::gpt(LVM_TOTAL)
                .part(1, 2048, 20 * G, &pv(), "")
                .vg(vgj.clone())
                .dm(lv_dm("dm-0", "root", "vda1", bytes, &content))
                .dm(lv_dm("dm-1", "pool", "vda1", 4000 * EXT, "null"))
                .mount_on("dm-0", "/", bytes, GIB)
                .build();
            let f = fit(&v, &one_target((LVM_TOTAL - G) * 512), 50);
            if !f.problems.is_empty() {
                let p: Vec<String> = f.problems.iter().map(|p| p.text.clone()).collect();
                wrong.push(format!("{what}: refused: {p:?}"));
            } else if let Some(x) = f.disks[0].stays.as_deref().filter(|x| x.contains("0 B")) {
                wrong.push(format!("{what}: {x}"));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// Audit mut-5: an XFS shrunk to within a stub of one allocation group
    /// is left with that group alone, and mkfs.xfs refuses it ("Filesystem
    /// must have at least 2 superblocks for redundancy!", 6.13.0, -N) once
    /// the partition stage has wiped the disk, unless it runs under the
    /// test variables, which load adds only for a small filesystem or log.
    #[test]
    fn a_shrunk_xfs_is_one_mkfs_xfs_makes() {
        let ag = 4 * GIB / 4096;
        let root = 16 * G;
        let total = 2048 + root + 34;
        let content = xfs(4 * ag, ag).replace(r#""log_blocks": 2560"#, r#""log_blocks": 16384"#);
        let v = D::gpt(total)
            .part(1, 2048, root, &content, "")
            .mount("vda1", 16 * GIB, GIB)
            .build();
        // The whole disk loses all but one group and 8 MiB of the next.
        let left = 4 * G + 8 * M;
        let f = fit_by(&v, (total - (root - left)) * 512, By::Pct(90));
        let Some(out) = f.v else {
            return; // refused before anything is written
        };
        let c = out
            .at(&["storage", "disks", "0", "partitions", "0", "content"])
            .unwrap();
        let cmd = crate::load::commands::mkfs_xfs("/dev/vdb1", c, None);
        if cmd[0] == "env" {
            return;
        }
        let data = cmd.iter().position(|a| a == "-d").map(|i| cmd[i + 1].clone());
        let data = data.expect("-d");
        let n = |k: &str| {
            data.split(',')
                .find_map(|x| x.strip_prefix(k))
                .map(|x| x.parse::<u64>().unwrap())
        };
        let groups = n("agcount=").unwrap_or_else(|| {
            n("size=").unwrap().div_ceil(n("agsize=").unwrap())
        });
        assert!(groups >= 2, "one allocation group: {}", cmd.join(" "));
    }

    fn corpus(name: &str) -> Value {
        let at = env!("CARGO_MANIFEST_DIR");
        let p = format!("{at}/tests/corpus/{name}/src.json");
        crate::json::parse(&std::fs::read_to_string(p).unwrap()).unwrap()
    }

    /// A partition is named by where it was mounted, not by a shorter second view
    /// of one of its directories, unless there is nothing else.
    #[test]
    fn a_second_view_doesnt_name_the_partition() {
        let mut v = corpus("steamos3");
        assert_eq!(mount_of(&v, "nvme0n1p8").as_deref(), Some("/home"));
        assert_eq!(mount_of(&corpus("tinyhat64"), "vda3").as_deref(), Some("/persist"));
        assert_eq!(mount_of(&corpus("uc24"), "vda5").as_deref(), Some("/writable"));
        let mounts = v.at_mut(&["storage", "mounts"]).and_then(Value::as_array_mut);
        mounts.unwrap().retain(|m| m.get("alias_of").is_some());
        assert_eq!(mount_of(&v, "nvme0n1p8").as_deref(), Some("/nix"));
    }

    /// load takes no --fit for `SteamOS` and KDE Linux, so the size verdicts offer
    /// none: a bigger disk keeps the sizes, a smaller one can't be taken.
    #[test]
    fn systems_that_refuse_fit_are_offered_none() {
        for (name, disk, says) in [
            ("steamos3", "nvme0n1", "SteamOS with --fit isn't restored in version 1: the partsets"),
            ("kdelinux", "vda", "KDE Linux with --fit isn't restored in version 1: no test"),
        ] {
            let v = corpus(name);
            let size = source_size(&v, disk);
            assert_eq!(verdict(&v, disk, "sdb", size).verdict, "same");
            for bigger in [size + (1 << 20), size * 21 / 20, size * 4] {
                let z = verdict(&v, disk, "sdb", bigger);
                assert_eq!((z.verdict, z.fit_pct), ("bigger", None), "{name}");
                let g = z.grow.unwrap();
                assert!(!g.possible && g.to_bytes.is_none(), "{name}");
                assert!(g.why.unwrap().starts_with(says), "{name}");
            }
            for smaller in [size - (1 << 20), size * 19 / 20, size / 2] {
                let z = verdict(&v, disk, "sdb", smaller);
                assert_eq!((z.verdict, z.fit_pct, z.fill), ("cant_resize", None, false), "{name}");
                assert!(z.why.unwrap().starts_with(says), "{name}");
            }
        }
    }

    /// og2 7a06a2b590d77187: a dump whose source disk is smaller than its own
    /// table (4 KiB, a GPT's tail 34 sectors) is fitted by the table's own
    /// last usable LBA; without one, or with an MBR on less than a sector,
    /// there is no last sector to report, and the fit is refused (it was
    /// given as 2^64 - 34).
    #[test]
    fn a_source_disk_smaller_than_its_table_is_no_panic() {
        let total = 2048 + 8 * G + 34;
        let sized = |d: D, bytes: u64| {
            let mut v = d.part(1, 2048, 8 * G, &ext4_on(8 * G, GIB), "").build();
            set_path(&mut v, &path(&["storage", "disks", "0", "size_bytes"]), bytes.into()).unwrap();
            v
        };
        let v = sized(D::gpt(total), 4096);
        let big = (total + G) * 512;
        let (out, f) = fitted(&v, big, 50);
        assert_eq!(f.disks[0].old_last, total - 34);
        assert_eq!(f.disks[0].new_last, total + G - 34);
        assert_eq!(geom(&out), [(1, 2048, 9 * G)]);
        assert_eq!(verdict(&v, "vda", "sdb", big).verdict, "bigger");

        let mut none = v.clone();
        let lu = path(&["storage", "disks", "0", "partition_table", "last_usable_lba"]);
        set_path(&mut none, &lu, Value::Null).unwrap();
        for (v, size) in [(none, 4096), (sized(D::mbr(total), 100), 100)] {
            let why = refused(&v, big, 50).is("other");
            assert!(
                why.contains(&format!("gives vda a size_bytes of {size}, too small")),
                "{why}"
            );
        }
    }

    /// A largest partition of no sectors, past a smaller target's end: a
    /// refusal, not a division by zero (og2 7a06a2b590d77187's sweep); since
    /// top-20 fix 19 one before any fitting, for any partition of size 0.
    #[test]
    fn a_largest_partition_of_no_sectors_is_refused() {
        let total = 8 * G;
        let v = D::gpt(total).part(1, total - 2048, 0, "null", "").build();
        let small = (total - G) * 512;
        let e = refused(&v, small, 50).is("other");
        assert!(e.contains("the layout gives partition 1 a size of 0"), "{e}");
        assert_eq!(verdict(&v, "vda", "sdb", small).verdict, "cant_resize");
    }

    /// A filesystem whose blocks the dump says are 0 bytes: a refusal, not a
    /// division by zero (og2 7a06a2b590d77187's sweep).
    #[test]
    fn a_block_size_of_0_is_refused() {
        let root = 8 * G;
        let total = 2048 + root + 34;
        let ext = ext4_on(root, 4 * GIB);
        let no_blocks = |c: &str| c.replace("\"block_size\": 4096", "\"block_size\": 0");
        for c in [
            no_blocks(&ext),
            no_blocks(&ext).replace("\"ext4\"", "\"f2fs\""),
            no_blocks(&xfs(root / 8, root / 32)),
            btrfs(root * 512).replace("\"devid\"", "\"block_size\": 0, \"free_blocks\": 9, \"devid\""),
        ] {
            let v = D::gpt(total)
                .part(1, 2048, root, &c, "")
                .mount("vda1", 8 * GIB, GIB)
                .build();
            let why = refused(&v, (total - G) * 512, 50).is("other");
            assert!(why.contains("block"), "{c}: {why}");
        }
    }
}
