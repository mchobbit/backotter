//! LVM snapshots (docs/design/bko-backup.md, "Consistency model"): which
//! LVs a run snapshots, listed from the tree and the machine's facts before
//! anything is made.  Pure; `lvm_live.rs` makes them and watches them.
//!
//! - An LV holding the file system directly (the entry's device is the LV:
//!   not LUKS on it; not btrfs, whose copy would carry the same fsid), of a
//!   type `bko-holt ro-mount` mounts without writing (ext3, ext4, XFS:
//!   `FS_TYPES`), that the system mounts read-write.
//! - Classic (a linear, striped, mirror or RAID LV): a snapshot of
//!   `COW_PCT` of the LV's extents, when the volume group still has them
//!   free (the snapshots of one VG taken from its free extents in the
//!   tree's order); its overflow invalidates only the snapshot, which the
//!   run then fails, named (F6).
//! - Thin: when the pool's data and metadata are both under
//!   `room.thin_start_pct` (open question 17); the run watches the pool
//!   while the snapshot lasts (`lvm_live.rs`, F13).  An LV a run stopped
//!   at its pool's ceiling (state's `lvm-live`, `Facts::held`) is read
//!   live until setup is run again.
//! - Else read live, said ("LVM VG/LV (PATH): read live: WHY").

use crate::tree::Entry;
use std::collections::BTreeMap;

/// The share of an LV's extents its classic snapshot gets, and that its
/// volume group must have free.
pub const COW_PCT: u64 = 10;

/// The file systems an LV snapshot is made of: those `bko-holt ro-mount`
/// mounts read-only without writing to the snapshot (XFS with `nouuid`,
/// the origin being mounted), less btrfs.
pub const FS_TYPES: &[&str] = &["ext3", "ext4", "xfs"];

/// The most LVM snapshots a run makes (their names' numbers).
pub const SNAPSHOTS_MAX: usize = 1000;

/// How an LV is snapshotted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum How {
    /// A classic snapshot of this many extents.
    Classic { extents: u64 },
    /// A thin snapshot in the LV's pool (`VG/POOL`).
    Thin { pool: String },
}

/// One LV's snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snap {
    /// Its path in the tree.
    pub path: String,
    /// The LV's name in its volume group.
    pub lv: String,
    pub fstype: String,
    pub how: How,
}

/// One volume group's snapshots, made one after another (each atomic for
/// its LV alone).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VgPlan {
    pub vg: String,
    /// In the tree's order.
    pub snaps: Vec<Snap>,
}

impl VgPlan {
    /// The tree's paths it gives.
    pub fn paths(&self) -> Vec<String> {
        self.snaps.iter().map(|s| s.path.clone()).collect()
    }

    /// The thin pools (`VG/POOL`) its snapshots are in, each once.
    pub fn pools(&self) -> Vec<String> {
        // autoreviewed: original kept
        let mut out: Vec<String> = Vec::new();
        for s in &self.snaps {
            if let How::Thin { pool } = &s.how {
                if !out.contains(pool) {
                    out.push(pool.clone());
                }
            }
        }
        out
    }
}

/// A volume group's extents (`lvs`' `vg_extent_size`, `vg_free_count`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VgFacts {
    /// Bytes.
    pub extent: u64,
    /// Free extents.
    pub free: u64,
}

/// What `lvs` tells of one LV.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LvFacts {
    /// Bytes.
    pub size: u64,
    pub segtype: String,
    /// A thin LV's pool's name (empty otherwise).
    pub pool: String,
    pub attr: String,
    /// `data_percent` in hundredths of a percent: a thin pool's data, a
    /// thin LV's mapped share, a classic snapshot's copy-on-write store.
    pub data: Option<u32>,
    /// `metadata_percent`, a thin pool's, in hundredths.
    pub meta: Option<u32>,
    /// `lv_profile`: the configuration profile on it (a thin pool's may
    /// turn its autoextend on); empty: none.
    pub profile: String,
}

impl LvFacts {
    /// A classic snapshot that overflowed: `lv_attr`'s state (its fifth
    /// character) is `I`, invalid, or its store is full.  The type `S` (its
    /// first), a snapshot being merged, counts as overflowed too.
    pub fn overflowed(&self) -> bool {
        self.attr.starts_with('S')
            || self.attr.chars().nth(4) == Some('I')
            || self.data.is_some_and(|data| data >= 10_000)
    }

    /// An LV that is itself a classic snapshot.
    pub fn is_snapshot(&self) -> bool {
        self.attr.starts_with(['s', 'S'])
    }
}

/// The LVM facts a plan needs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    /// By VG name.
    pub vgs: BTreeMap<String, VgFacts>,
    /// By `VG/LV`.
    pub lvs: BTreeMap<String, LvFacts>,
    /// The LVs (`VG/LV`) a run stopped at their thin pool's ceiling, each
    /// with that run's stamp: read live until setup is run again (state's
    /// `lvm-live`).
    pub held: BTreeMap<String, String>,
    /// `activation/thin_pool_autoextend_threshold` (`lvmconfig --typeconfig
    /// full`): under 100, a thin pool grows into its VG's free extents;
    /// None: it couldn't be read.
    pub thin_autoextend: Option<u64>,
}

/// `VG/LV`.
pub fn key(vg: &str, lv: &str) -> String {
    format!("{vg}/{lv}")
}

/// `lvs`' fields for `parse_lvs`, in its order.
pub const LVS_FIELDS: &str = "vg_name,lv_name,lv_size,segtype,pool_lv,lv_attr,data_percent,metadata_percent,vg_extent_size,vg_free_count,lv_profile";

/// `lvs`' arguments before the VG names: sizes in bytes, one line for each
/// segment of an LV (`segtype` is a segment's).
pub const LVS_ARGS: &[&str] = &[
    "--noheadings",
    "--nosuffix",
    "--units",
    "b",
    "--separator",
    "|",
    "-o",
    LVS_FIELDS,
];

/// A percentage `lvs` gives (`8.31`, `100.00`) in hundredths; None: empty,
/// or no such number.
pub fn pct(s: &str) -> Option<u32> {
    // autorewritten
    let s = s.trim();
    let (whole, frac) = s.split_once('.').unwrap_or((s, ""));
    // `parse` alone would let a sign through.
    let digits = |part: &str| part.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || frac.len() > 2 || !digits(whole) || !digits(frac) {
        return None;
    }
    let whole: u32 = whole.parse().ok()?;
    let hundredths: u32 = format!("{frac:0<2}").parse().ok()?;
    whole.checked_mul(100)?.checked_add(hundredths)
}

/// Hundredths of a percent as `lvs` says them, and a `%` (`8.31%`).
pub fn shown_pct(h: u32) -> String {
    format!("{}.{:02}%", h / 100, h % 100)
}

/// `lvs LVS_ARGS`'s OUT: each VG's extents and each LV's facts, from the
/// last line that gives them.
pub fn parse_lvs(out: &str) -> (BTreeMap<String, VgFacts>, BTreeMap<String, LvFacts>) {
    // autorewritten
    let mut vgs = BTreeMap::new();
    let mut lvs = BTreeMap::new();
    for line in out.lines() {
        let fields: Vec<&str> = line.split('|').map(str::trim).collect();
        // `lv_profile` last (an older line without it: none).
        let (fields, profile) = match fields.as_slice() {
            [rest @ .., profile] if rest.len() == 10 => (rest, *profile),
            all => (all, ""),
        };
        let &[vg, lv, size, segtype, pool, attr, data, meta, extent, free] = fields else {
            continue;
        };
        if vg.is_empty() || lv.is_empty() {
            continue;
        }
        if let (Ok(extent), Ok(free)) = (extent.parse(), free.parse()) {
            if extent > 0 {
                vgs.insert(vg.to_string(), VgFacts { extent, free });
            }
        }
        if let Ok(size) = size.parse() {
            let facts = LvFacts {
                size,
                segtype: segtype.to_string(),
                pool: pool.to_string(),
                attr: attr.to_string(),
                data: pct(data),
                meta: pct(meta),
                profile: profile.to_string(),
            };
            lvs.insert(key(vg, lv), facts);
        }
    }
    (vgs, lvs)
}

/// `lvmconfig --typeconfig full activation/thin_pool_autoextend_threshold`'s
/// OUT (`thin_pool_autoextend_threshold=100`): the threshold.
pub fn parse_autoextend(out: &str) -> Option<u64> {
    out.lines().find_map(|line| {
        let (name, value) = line.split_once('=')?;
        if name.trim() != "thin_pool_autoextend_threshold" {
            return None;
        }
        value.trim().parse().ok()
    })
}

/// Why a thin pool of VG may grow into the free extents a classic snapshot
/// would take (autoextend: lvm.conf's threshold under 100, unknown, or a
/// profile on the pool), or None: it has none that may.
fn autoextend_blocks(vg: &str, facts: &Facts) -> Option<String> {
    // autorewritten
    let threshold = facts.thin_autoextend;
    let all_may_grow = threshold.is_none_or(|t| t < 100);
    let in_vg = format!("{vg}/");
    let (at, pool) = facts.lvs.iter().find(|(at, lv)| {
        at.starts_with(&in_vg)
            && lv.segtype == "thin-pool"
            && (all_may_grow || !lv.profile.is_empty())
    })?;
    let how = if !pool.profile.is_empty() {
        format!("its profile {} may turn its autoextend on", pool.profile)
    } else if let Some(t) = threshold {
        format!("it autoextends at {t}% (lvm.conf)")
    } else {
        "whether it autoextends couldn't be read (lvmconfig)".to_string()
    };
    Some(format!(
        "its volume group {vg} has the thin pool {at}, which grows into the free extents a snapshot would take ({how})"
    ))
}

/// A classic snapshot's extents for an LV of SIZE bytes in extents of
/// EXTENT bytes: PCT percent of its extents, rounded up, at least one.
pub fn cow_extents(size: u64, extent: u64, pct: u64) -> u64 {
    let extents = size.div_ceil(extent.max(1));
    // In u128: the product may not fit a u64.
    let cow = (u128::from(extents) * u128::from(pct)).div_ceil(100);
    u64::try_from(cow).unwrap_or(u64::MAX).max(1)
}

/// Why an LV in VG's thin pool POOL isn't snapshotted (the pool isn't under
/// `START_PCT`, or its room is unknown), or None.
fn thin_blocked(vg: &str, pool: &str, facts: &Facts, start_pct: u64) -> Option<String> {
    // autorewritten
    let at = key(vg, pool);
    let room = facts.lvs.get(&at).and_then(|lv| lv.data.zip(lv.meta));
    let Some((data, meta)) = room else {
        return Some(format!("the room of its thin pool {at} couldn't be read"));
    };
    let start = u32::try_from(start_pct.saturating_mul(100)).unwrap_or(u32::MAX);
    if data < start && meta < start {
        return None;
    }
    Some(format!(
        "its thin pool {at} is {} full (data) and {} (metadata): a thin snapshot is made only when both are under {start_pct}%",
        shown_pct(data),
        shown_pct(meta)
    ))
}

/// A tree entry on an LV: the entry, its VG and LV.
#[derive(Debug, Clone)]
pub struct Candidate<'a> {
    pub entry: &'a Entry,
    pub vg: String,
    pub lv: String,
    /// Why it is read live all the same (its mount reads differently from
    /// a snapshot's: `snap::view_differs`).
    pub live: Option<String>,
}

/// How one entry is read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// In VG group K's snapshots (K: its index in `Planned::groups`).
    Snapshot(usize),
    /// Read live, why.
    Live(String),
}

/// The LVM part of a run's plan.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Planned {
    /// The VGs that get a snapshot, in the tree's order.
    pub groups: Vec<VgPlan>,
    /// Per tree path.
    pub reads: BTreeMap<String, Decision>,
    /// Each entry read live and why, VG by VG.
    pub said: Vec<String>,
}

/// One volume group's free extents, as its classic snapshots take them.
struct FreeExtents<'a> {
    vg: &'a str,
    /// None: they couldn't be read.
    facts: Option<VgFacts>,
    /// Those of the snapshots planned so far.
    taken: u64,
    /// Why no classic snapshot may take any (`autoextend_blocks`).
    blocked: Option<String>,
}

impl<'a> FreeExtents<'a> {
    fn of(vg: &'a str, facts: &Facts) -> Self {
        FreeExtents {
            vg,
            facts: facts.vgs.get(vg).copied(),
            taken: 0,
            blocked: autoextend_blocks(vg, facts),
        }
    }

    /// Takes a classic snapshot's extents for an LV of SIZE bytes, or says
    /// why it can't.
    fn take(&mut self, size: u64) -> Result<u64, String> {
        // autorewritten
        let vg = self.vg;
        if let Some(why) = &self.blocked {
            return Err(why.clone());
        }
        let Some(VgFacts { extent, free }) = self.facts else {
            return Err(format!(
                "the room of its volume group {vg} couldn't be read"
            ));
        };
        let left = free - self.taken;
        let need = cow_extents(size, extent, COW_PCT);
        if need > left {
            return Err(format!(
                "its volume group {vg} has {left} free extent{}{}, less than the {need} ({COW_PCT}% of the LV) its snapshot needs",
                if left == 1 { "" } else { "s" },
                if self.taken == 0 { "" } else { " left" }
            ));
        }
        self.taken += need;
        Ok(need)
    }
}

/// Why C, on the LV AT (`VG/LV`), is read live whatever `lvs` tells of the
/// LV, or None.
fn kept_live(c: &Candidate<'_>, at: &str, facts: &Facts) -> Option<String> {
    // autorewritten
    let fstype = c.entry.fstype.as_str();
    if let Some(why) = &c.live {
        Some(why.clone())
    } else if let Some(run) = facts.held.get(at) {
        Some(format!(
            "a run ({run}) stopped its backup at its thin pool's ceiling: read live until `bko-backup setup` is run again"
        ))
    } else if !FS_TYPES.contains(&fstype) {
        Some(format!(
            "{fstype} on LVM isn't snapshotted (bko-holt ro-mount mounts ext3, ext4 and XFS)"
        ))
    } else {
        None
    }
}

/// How LV, in the volume group of FREE, is snapshotted (a classic
/// snapshot's extents are taken from FREE), or why it isn't.
fn how_snapshotted(
    lv: &LvFacts,
    free: &mut FreeExtents<'_>,
    facts: &Facts,
    thin_start_pct: u64,
) -> Result<How, String> {
    // autorewritten
    if lv.is_snapshot() {
        return Err("it is an LVM snapshot itself".to_string());
    }
    match lv.segtype.as_str() {
        "thin" if lv.pool.is_empty() => Err("its thin pool isn't known".to_string()),
        "thin" => match thin_blocked(free.vg, &lv.pool, facts, thin_start_pct) {
            Some(why) => Err(why),
            None => Ok(How::Thin {
                pool: key(free.vg, &lv.pool),
            }),
        },
        "" => Err("its segment type ? isn't snapshotted".to_string()),
        t if matches!(t, "linear" | "striped" | "mirror") || t.starts_with("raid") => {
            let extents = free.take(lv.size)?;
            Ok(How::Classic { extents })
        }
        t => Err(format!("its segment type {t} isn't snapshotted")),
    }
}

/// The LVM reading of CANDS (the tree's entries on an LV that the system
/// mounts read-write, in the tree's order), from FACTS and the margin.
pub fn plan(cands: &[Candidate<'_>], facts: &Facts, thin_start_pct: u64) -> Planned {
    // autorewritten
    let mut vgs: Vec<&str> = Vec::new();
    for c in cands {
        if !vgs.contains(&c.vg.as_str()) {
            vgs.push(&c.vg);
        }
    }
    let mut out = Planned::default();
    // Each LV's first path in the tree: a second one is read live.
    let mut first_paths: BTreeMap<String, &str> = BTreeMap::new();
    let mut made = 0;
    for vg in vgs {
        let mut free = FreeExtents::of(vg, facts);
        let mut snaps = Vec::new();
        for c in cands.iter().filter(|c| c.vg == vg) {
            let path = &c.entry.path;
            let at = key(vg, &c.lv);
            // The first reason that holds is the one said.
            let how = if let Some(first) = first_paths.get(&at) {
                Err(format!("its LV is in the tree at {first} too"))
            } else if let Some(why) = kept_live(c, &at, facts) {
                Err(why)
            } else if made >= SNAPSHOTS_MAX {
                Err(format!(
                    "the run makes {SNAPSHOTS_MAX} LVM snapshots at most"
                ))
            } else if let Some(lv) = facts.lvs.get(&at) {
                how_snapshotted(lv, &mut free, facts, thin_start_pct)
            } else {
                Err("its room couldn't be read".to_string())
            };
            let decision = match how {
                Ok(how) => {
                    made += 1;
                    snaps.push(Snap {
                        path: path.clone(),
                        lv: c.lv.clone(),
                        fstype: c.entry.fstype.clone(),
                        how,
                    });
                    // This VG's group, pushed below.
                    Decision::Snapshot(out.groups.len())
                }
                Err(why) => {
                    out.said
                        .push(format!("LVM {at} ({path}): read live: {why}"));
                    Decision::Live(why)
                }
            };
            out.reads.insert(path.clone(), decision);
            first_paths.entry(at).or_insert(path);
        }
        if !snaps.is_empty() {
            let vg = vg.to_string();
            out.groups.push(VgPlan { vg, snaps });
        }
    }
    out
}

/// What the run's watch and the check before the removal found
/// (`lvm_live.rs`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Faults {
    /// Thin pools at the ceiling: each LV snapshotted in one.
    pub ceiling: Vec<Ceiling>,
    /// Classic snapshots that overflowed, each said (`VG/NAME of VG/LV
    /// (PATH)`).
    pub overflowed: Vec<String>,
    /// Said besides (a watch that couldn't read the room).
    pub said: Vec<String>,
}

impl Faults {
    pub fn is_empty(&self) -> bool {
        self.ceiling.is_empty() && self.overflowed.is_empty()
    }
}

/// A thin LV whose pool reached the ceiling while its snapshot lasted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ceiling {
    /// `VG/LV`.
    pub lv: String,
    pub path: String,
    /// `VG/POOL`.
    pub pool: String,
    /// E.g. "data 91.20%".
    pub why: String,
}

/// Why a thin pool's DATA or META (hundredths) has reached `STOP_PCT`.
pub fn at_ceiling(data: Option<u32>, meta: Option<u32>, stop_pct: u64) -> Option<String> {
    let stop = u32::try_from(stop_pct.saturating_mul(100)).unwrap_or(u32::MAX);
    match (data, meta) {
        (Some(d), _) if d >= stop => Some(format!("its data is {} full", shown_pct(d))),
        (_, Some(m)) if m >= stop => Some(format!("its metadata is {} full", shown_pct(m))),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::Origin;

    fn entry(path: &str, fstype: &str) -> Entry {
        // autorewritten
        Entry {
            path: path.into(),
            fstype: fstype.into(),
            source: format!("/dev/mapper/vg-{}", path.trim_start_matches('/')),
            device: Some("dm-0".into()),
            subvol: None,
            // Not PATH: a plan names an entry by its path alone.
            origin: Origin::Live {
                from: format!("/from{path}"),
            },
        }
    }

    /// A candidate on AT (`VG/LV`).
    fn on<'a>(entry: &'a Entry, at: &str) -> Candidate<'a> {
        let (vg, lv) = at.split_once('/').unwrap();
        Candidate {
            entry,
            vg: vg.into(),
            lv: lv.into(),
            live: None,
        }
    }

    const LVS: &str = "  vg|root|10737418240|linear||-wi-ao----|||4194304|300\n\
                       \x20 vg|home|21474836480|striped||-wi-ao----|||4194304|300\n\
                       \x20 vg|pool|42949672960|thin-pool||twi-aotz--|12.50|8.00|4194304|300\n\
                       \x20 vg|srv|10737418240|thin|pool|Vwi-aotz--|20.00||4194304|300\n\
                       \x20 vg|var|1073741824|linear||-wi-ao----|||4194304|300\n\
                       \x20 vg|old|1073741824|linear||swi-a-s---|0.50||4194304|300\n\
                       \x20 vg|vdo|1073741824|vdo||vwi-a-v---|||4194304|300\n\
                       \x20 t2|data|1073741824|thin|full|Vwi-aotz--|90.00||4194304|0\n\
                       \x20 t2|full|1073741824|thin-pool||twi-aotz--|70.00|10.00|4194304|0\n\
                       garbage\n";

    /// The facts of LVS, no pool of which autoextends.
    fn facts() -> Facts {
        let (vgs, lvs) = parse_lvs(LVS);
        Facts {
            vgs,
            lvs,
            held: BTreeMap::new(),
            thin_autoextend: Some(100),
        }
    }

    /// An LV of SIZE bytes that nothing is wrong with.
    fn lv(segtype: &str, size: u64) -> LvFacts {
        // autorewritten
        LvFacts {
            size,
            segtype: segtype.into(),
            pool: String::new(),
            attr: "-wi-ao----".into(),
            data: None,
            meta: None,
            profile: String::new(),
        }
    }

    /// A thin pool so full (hundredths).
    fn pool(data: u32, meta: u32) -> LvFacts {
        LvFacts {
            data: Some(data),
            meta: Some(meta),
            ..lv("thin-pool", 1)
        }
    }

    /// Why `/`, an ext4 on AT, is read live at a margin of 70 %; None: it
    /// is snapshotted.
    fn why_live(at: &str, facts: &Facts) -> Option<String> {
        // autorewritten
        let root = entry("/", "ext4");
        let p = plan(&[on(&root, at)], facts, 70);
        match &p.reads["/"] {
            Decision::Snapshot(_) => {
                assert!(p.said.is_empty(), "{:?}", p.said);
                None
            }
            Decision::Live(why) => {
                assert!(p.groups.is_empty());
                assert_eq!(p.said, [format!("LVM {at} (/): read live: {why}")]);
                Some(why.clone())
            }
        }
    }

    #[test]
    fn a_plan_gives_its_paths_and_each_pool_once() {
        // autorewritten
        let snap = |path: &str, how: How| Snap {
            path: path.into(),
            lv: "lv".into(),
            fstype: "ext4".into(),
            how,
        };
        let thin = |pool: &str| How::Thin { pool: pool.into() };
        let vg = VgPlan {
            vg: "vg".into(),
            snaps: vec![
                snap("/z", thin("vg/p2")),
                snap("/b", How::Classic { extents: 1 }),
                snap("/a", thin("vg/p1")),
                snap("/c", thin("vg/p2")),
            ],
        };
        assert_eq!(vg.paths(), ["/z", "/b", "/a", "/c"]);
        assert_eq!(vg.pools(), ["vg/p2", "vg/p1"]);
    }

    #[test]
    fn lvs_output_is_read() {
        // autorewritten
        let f = facts();
        assert_eq!(
            f.vgs["vg"],
            VgFacts {
                extent: 4 << 20,
                free: 300
            }
        );
        assert_eq!(f.vgs["t2"].free, 0);
        assert_eq!(f.lvs.len(), 9);
        assert_eq!(
            f.lvs["vg/srv"],
            LvFacts {
                size: 10 << 30,
                segtype: "thin".into(),
                pool: "pool".into(),
                attr: "Vwi-aotz--".into(),
                data: Some(2000),
                meta: None,
                profile: String::new(),
            }
        );
        assert_eq!(f.lvs["vg/pool"].data, Some(1250));
        assert_eq!(f.lvs["vg/pool"].meta, Some(800));
        assert_eq!(f.lvs["vg/pool"].profile, "");
        assert_eq!(f.lvs["vg/root"].data, None);
        let (_, l) =
            parse_lvs("  vg|pool|1|thin-pool||twi-aotz--|1.00|1.00|4194304|3|docker-thinpool\n");
        assert_eq!(l["vg/pool"].profile, "docker-thinpool");
        // The fields asked for are those read, in bytes and without a unit.
        assert_eq!(
            LVS_ARGS.join(" "),
            "--noheadings --nosuffix --units b --separator | -o vg_name,lv_name,lv_size,segtype,pool_lv,lv_attr,data_percent,metadata_percent,vg_extent_size,vg_free_count,lv_profile"
        );
    }

    #[test]
    fn odd_lvs_lines_give_what_they_can() {
        // autorewritten
        // One line's VG (extent, free) and LV size.
        let read = |line: &str| {
            let (vgs, lvs) = parse_lvs(line);
            (
                vgs.get("v").map(|v| (v.extent, v.free)),
                lvs.get("v/a").map(|l| l.size),
            )
        };
        assert_eq!(
            read(" v | a | 5 |linear||||| 4 | 3 \r\n"),
            (Some((4, 3)), Some(5))
        );
        assert_eq!(read("v|a|5|linear|||||4|3|"), (Some((4, 3)), Some(5)));
        // Too few fields, too many.
        assert_eq!(read("v|a|5|linear|||||4"), (None, None));
        assert_eq!(read("v|a|5|linear|||||4|3|p|q"), (None, None));
        // A bad size costs the LV alone, a bad extent the VG alone.
        assert_eq!(read("v|a|5B|linear|||||4|3"), (Some((4, 3)), None));
        assert_eq!(read("v|a|5|linear|||||0|3"), (None, Some(5)));
        assert_eq!(read("v|a|5|linear|||||4|x"), (None, Some(5)));
        // Without a name: nothing of the line.
        for line in ["v||5|linear|||||4|3", "|a|5|linear|||||4|3"] {
            assert_eq!(
                parse_lvs(line),
                (BTreeMap::new(), BTreeMap::new()),
                "{line}"
            );
        }
        // The last line that can be read wins.
        assert_eq!(
            read("v|a|5|linear|||||4|3\nv|a|6|linear|||||8|2\nv|a|x|linear|||||0|1\n"),
            (Some((8, 2)), Some(6))
        );
    }

    #[test]
    fn percentages_are_hundredths() {
        // autorewritten
        for (s, h) in [
            ("100.00", 10_000),
            ("8.3", 830),
            ("8.03", 803),
            ("7", 700),
            ("7.", 700),
            (" 0.05 ", 5),
            ("42949672.95", u32::MAX),
        ] {
            assert_eq!(pct(s), Some(h), "{s:?}");
        }
        for s in [
            "",
            "x",
            "1.234",
            "-1",
            ".5",
            "+7",
            "1.+2",
            "1.2.",
            "42949672.96",
            "42949673",
            "4294967296",
        ] {
            assert_eq!(pct(s), None, "{s:?}");
        }
        assert_eq!(shown_pct(912), "9.12%");
        assert_eq!(shown_pct(5), "0.05%");
        assert_eq!(shown_pct(10_000), "100.00%");
    }

    #[test]
    fn snapshots_and_their_overflow_are_told() {
        // autorewritten
        let old = &facts().lvs["vg/old"];
        assert!(old.is_snapshot() && !old.overflowed());
        // Attributes: a snapshot, overflowed.
        for (attr, snapshot, overflowed) in [
            ("swi-a-s---", true, false),
            ("sri-Ios--k", true, true),
            ("Swi-a-s---", true, true),
            ("-wi-I-----", false, true),
            ("-wIsS-----", false, false),
            ("Vwi-aotz--", false, false),
            ("s", true, false),
            ("", false, false),
        ] {
            let l = LvFacts {
                attr: attr.into(),
                ..old.clone()
            };
            assert_eq!(l.is_snapshot(), snapshot, "{attr:?}");
            assert_eq!(l.overflowed(), overflowed, "{attr:?}");
        }
        // Its store full.
        for (data, overflowed) in [(None, false), (Some(9_999), false), (Some(10_000), true)] {
            let l = LvFacts {
                data,
                ..old.clone()
            };
            assert_eq!(l.overflowed(), overflowed, "{data:?}");
        }
    }

    #[test]
    fn the_autoextend_threshold_is_read() {
        // autorewritten
        for (out, threshold) in [
            ("thin_pool_autoextend_threshold=70\n", Some(70)),
            ("  thin_pool_autoextend_threshold = 100\n", Some(100)),
            ("thin_pool_autoextend_threshold=x\n", None),
            ("thin_pool_autoextend_threshold=70=1\n", None),
            ("thin_pool_autoextend_percent=20\n", None),
            ("", None),
            // Other lines, and one without a number, are passed over.
            (
                "activation {\nthin_pool_autoextend_percent=20\n\
                 thin_pool_autoextend_threshold=\n\
                 thin_pool_autoextend_threshold=80\n\
                 thin_pool_autoextend_threshold=90\n",
                Some(80),
            ),
        ] {
            assert_eq!(parse_autoextend(out), threshold, "{out:?}");
        }
    }

    #[test]
    fn a_classic_snapshot_gets_its_share_rounded_up() {
        // autorewritten
        const EXTENT: u64 = 4 << 20;
        assert_eq!(cow_extents(10 << 30, EXTENT, 10), 256);
        assert_eq!(cow_extents(1, EXTENT, 10), 1);
        assert_eq!(cow_extents(EXTENT * 10, EXTENT, 10), 1);
        assert_eq!(cow_extents(EXTENT * 10 + 1, EXTENT, 10), 2);
        assert_eq!(cow_extents(EXTENT * 11, EXTENT, 10), 2);
        // At least one, whatever is 0.
        assert_eq!(cow_extents(0, EXTENT, 10), 1);
        assert_eq!(cow_extents(EXTENT, EXTENT, 0), 1);
        assert_eq!(cow_extents(100, 0, 10), 10);
        // Past a u64: in between, and at the end.
        assert_eq!(cow_extents(u64::MAX, 1, 100), u64::MAX);
        assert_eq!(cow_extents(u64::MAX, 1, 200), u64::MAX);
    }

    #[test]
    fn planned() {
        // autorewritten
        let es = [
            entry("/", "ext4"),
            entry("/home", "xfs"),
            entry("/srv", "ext4"),
            entry("/var", "ext4"),
            entry("/old", "ext4"),
            entry("/vdo", "xfs"),
            entry("/data", "ext4"),
            entry("/f2", "f2fs"),
            entry("/gone", "ext4"),
        ];
        let cands = [
            on(&es[0], "vg/root"),
            on(&es[1], "vg/home"),
            on(&es[2], "vg/srv"),
            on(&es[3], "vg/var"),
            on(&es[4], "vg/old"),
            on(&es[5], "vg/vdo"),
            on(&es[6], "t2/data"),
            on(&es[7], "vg/f2"),
            on(&es[8], "vg/gone"),
        ];
        let p = plan(&cands, &facts(), 70);
        // 300 free: root takes 256, home's 512 doesn't fit in the 44
        // left, var's 26 does.
        let snap = |path: &str, lv: &str, how: How| Snap {
            path: path.into(),
            lv: lv.into(),
            fstype: "ext4".into(),
            how,
        };
        let vg = VgPlan {
            vg: "vg".into(),
            snaps: vec![
                snap("/", "root", How::Classic { extents: 256 }),
                snap(
                    "/srv",
                    "srv",
                    How::Thin {
                        pool: "vg/pool".into(),
                    },
                ),
                snap("/var", "var", How::Classic { extents: 26 }),
            ],
        };
        assert_eq!(p.groups, [vg]);
        // VG by VG: t2, begun before f2 and gone, comes after them.
        assert_eq!(
            p.said,
            [
                "LVM vg/home (/home): read live: its volume group vg has 44 free extents left, less than the 512 (10% of the LV) its snapshot needs",
                "LVM vg/old (/old): read live: it is an LVM snapshot itself",
                "LVM vg/vdo (/vdo): read live: its segment type vdo isn't snapshotted",
                "LVM vg/f2 (/f2): read live: f2fs on LVM isn't snapshotted (bko-holt ro-mount mounts ext3, ext4 and XFS)",
                "LVM vg/gone (/gone): read live: its room couldn't be read",
                "LVM t2/data (/data): read live: its thin pool t2/full is 70.00% full (data) and 10.00% (metadata): a thin snapshot is made only when both are under 70%",
            ]
        );
        assert_eq!(p.reads.len(), es.len());
        for path in ["/", "/srv", "/var"] {
            assert_eq!(p.reads[path], Decision::Snapshot(0), "{path}");
        }
        assert_eq!(
            p.reads["/old"],
            Decision::Live("it is an LVM snapshot itself".into())
        );
        assert!(matches!(p.reads["/home"], Decision::Live(_)));
        // A margin of 75% lets t2's pool through; a held LV stays live.
        let mut f = facts();
        f.held.insert("vg/srv".into(), "20261221-101500".into());
        let p = plan(&cands, &f, 75);
        assert_eq!(p.groups.len(), 2);
        assert_eq!(p.groups[0].paths(), ["/", "/var"]);
        assert_eq!(p.groups[1].paths(), ["/data"]);
        assert_eq!(p.reads["/data"], Decision::Snapshot(1));
        assert!(p.said.iter().any(|s| s
            == "LVM vg/srv (/srv): read live: a run (20261221-101500) stopped its backup at its thin pool's ceiling: read live until `bko-backup setup` is run again"));
    }

    #[test]
    fn the_first_reason_is_the_one_said() {
        // autorewritten
        // Everything is wrong with /b's LV; what is said is mended, one
        // thing after another.
        let first = entry("/a", "btrfs");
        let mut second = entry("/b", "btrfs");
        let mut f = Facts::default();
        f.held.insert("vg/x".into(), "RUN".into());
        let why = |e: &Entry, first_at: &str, live: Option<&str>, f: &Facts| {
            let cand = Candidate {
                live: live.map(Into::into),
                ..on(e, "vg/x")
            };
            let p = plan(&[on(&first, first_at), cand], f, 70);
            match &p.reads["/b"] {
                Decision::Live(why) => why.clone(),
                Decision::Snapshot(k) => format!("snapshot in group {k}"),
            }
        };
        // Its first path was read live itself: the second one is still
        // live, too.
        let idmapped = Some("its mount is idmapped");
        assert_eq!(
            why(&second, "vg/x", idmapped, &f),
            "its LV is in the tree at /a too"
        );
        assert_eq!(why(&second, "vg/y", idmapped, &f), "its mount is idmapped");
        assert!(why(&second, "vg/y", None, &f).starts_with("a run (RUN) stopped"));
        f.held.clear();
        assert!(why(&second, "vg/y", None, &f).starts_with("btrfs on LVM"));
        second.fstype = "ext3".into();
        assert_eq!(why(&second, "vg/y", None, &f), "its room couldn't be read");
        let snapshot = LvFacts {
            attr: "swi-a-s---".into(),
            ..lv("vdo", 1)
        };
        f.lvs.insert("vg/x".into(), snapshot);
        assert_eq!(
            why(&second, "vg/y", None, &f),
            "it is an LVM snapshot itself"
        );
        f.lvs.insert("vg/x".into(), lv("linear", 1));
        assert_eq!(
            why(&second, "vg/y", None, &f),
            "the room of its volume group vg couldn't be read"
        );
        // vg gives the first group, though u0 stands before it: u0 has no
        // snapshot.
        f.vgs.insert("vg".into(), VgFacts { extent: 1, free: 1 });
        assert_eq!(why(&second, "u0/x", None, &f), "snapshot in group 0");
        // The third path on an LV is told the first one too.
        let third = entry("/c", "ext4");
        let p = plan(
            &[on(&second, "vg/x"), on(&first, "vg/x"), on(&third, "vg/x")],
            &f,
            70,
        );
        assert_eq!(p.groups[0].paths(), ["/b"]);
        assert_eq!(
            p.said,
            [
                "LVM vg/x (/a): read live: its LV is in the tree at /b too",
                "LVM vg/x (/c): read live: its LV is in the tree at /b too"
            ]
        );
    }

    #[test]
    fn segment_types_are_told_apart() {
        // autorewritten
        let mut f = facts();
        for (segtype, why) in [
            ("linear", None),
            ("striped", None),
            ("mirror", None),
            ("raid1", None),
            ("raid6_zr", None),
            ("", Some("its segment type ? isn't snapshotted")),
            ("cache", Some("its segment type cache isn't snapshotted")),
            ("thin", Some("its thin pool isn't known")),
            (
                "thin-pool",
                Some("its segment type thin-pool isn't snapshotted"),
            ),
        ] {
            f.lvs.insert("vg/x".into(), lv(segtype, 1));
            assert_eq!(why_live("vg/x", &f).as_deref(), why, "{segtype:?}");
        }
    }

    #[test]
    fn a_classic_snapshot_needs_free_extents() {
        // autorewritten
        let mut f = facts();
        let why = |free: u64, f: &mut Facts| {
            f.vgs.get_mut("vg").unwrap().free = free;
            why_live("vg/root", f)
        };
        assert_eq!(why(256, &mut f), None);
        for (free, has) in [
            (255, "255 free extents"),
            (3, "3 free extents"),
            (1, "1 free extent"),
            (0, "0 free extents"),
        ] {
            assert_eq!(
                why(free, &mut f),
                Some(format!(
                    "its volume group vg has {has}, less than the 256 (10% of the LV) its snapshot needs"
                ))
            );
        }
        // Each VG has its own; what one snapshot takes the next can't.
        let es = ["/a", "/b", "/c"].map(|path| entry(path, "xfs"));
        let mut f = Facts::default();
        for at in ["v1/a", "v1/b", "v2/c"] {
            f.lvs.insert(at.into(), lv("linear", 20));
        }
        for vg in ["v1", "v2"] {
            f.vgs.insert(vg.into(), VgFacts { extent: 1, free: 3 });
        }
        f.thin_autoextend = Some(100);
        let cands = [on(&es[0], "v1/a"), on(&es[1], "v1/b"), on(&es[2], "v2/c")];
        let p = plan(&cands, &f, 70);
        assert_eq!(p.groups.len(), 2);
        assert_eq!(p.groups[1].paths(), ["/c"]);
        assert_eq!(
            p.said,
            [
                "LVM v1/b (/b): read live: its volume group v1 has 1 free extent left, less than the 2 (10% of the LV) its snapshot needs"
            ]
        );
    }

    #[test]
    fn a_pool_that_may_autoextend_keeps_classic_lvs_live() {
        // autorewritten
        let grows = |at: &str, how: &str| {
            let vg = at.split('/').next().unwrap();
            Some(format!(
                "its volume group {vg} has the thin pool {at}, which grows into the free extents a snapshot would take ({how})"
            ))
        };
        let unknown = "whether it autoextends couldn't be read (lvmconfig)";
        let profile = "its profile docker-thinpool may turn its autoextend on";
        let mut f = facts();
        f.thin_autoextend = Some(80);
        assert_eq!(
            why_live("vg/root", &f),
            grows("vg/pool", "it autoextends at 80% (lvm.conf)")
        );
        // The thin LV is snapshotted all the same.
        assert_eq!(why_live("vg/srv", &f), None);
        // In one plan too: not one of the classic LVs is.
        let es = ["/", "/home", "/srv", "/var"].map(|path| entry(path, "ext4"));
        let cands = [
            on(&es[0], "vg/root"),
            on(&es[1], "vg/home"),
            on(&es[2], "vg/srv"),
            on(&es[3], "vg/var"),
        ];
        let p = plan(&cands, &f, 70);
        assert_eq!(p.groups.len(), 1);
        assert_eq!(p.groups[0].paths(), ["/srv"], "{:?}", p.said);
        f.thin_autoextend = Some(99);
        assert_eq!(
            why_live("vg/root", &f),
            grows("vg/pool", "it autoextends at 99% (lvm.conf)")
        );
        f.thin_autoextend = None;
        assert_eq!(why_live("vg/root", &f), grows("vg/pool", unknown));
        // Said before the VG's own room being unknown.
        let mut no_vg = f.clone();
        no_vg.vgs.clear();
        assert_eq!(why_live("vg/root", &no_vg), grows("vg/pool", unknown));
        // A pool's profile is said before the threshold...
        f.lvs.get_mut("vg/pool").unwrap().profile = "docker-thinpool".into();
        assert_eq!(why_live("vg/root", &f), grows("vg/pool", profile));
        // ... but not before an earlier pool's threshold.
        f.lvs.insert("vg/a".into(), pool(0, 0));
        assert_eq!(why_live("vg/root", &f), grows("vg/a", unknown));
        f.thin_autoextend = Some(100);
        assert_eq!(why_live("vg/root", &f), grows("vg/pool", profile));
        // Only a thin pool's profile counts, and only one of the same VG
        // (vg2 isn't vg).
        let mut f = facts();
        f.lvs.get_mut("vg/home").unwrap().profile = "docker-thinpool".into();
        assert_eq!(why_live("vg/root", &f), None);
        f.lvs.insert(
            "vg2/pool".into(),
            LvFacts {
                profile: "docker-thinpool".into(),
                ..pool(0, 0)
            },
        );
        assert_eq!(why_live("vg/root", &f), None);
    }

    #[test]
    fn a_thin_pool_is_held_to_the_margin() {
        // autorewritten
        let root = entry("/", "ext4");
        // Whether a thin LV is snapshotted, its pool so full, at a margin.
        let snapshotted = |data: u32, meta: u32, start_pct: u64| {
            let mut f = facts();
            f.lvs.insert("vg/pool".into(), pool(data, meta));
            let p = plan(&[on(&root, "vg/srv")], &f, start_pct);
            p.reads["/"] == Decision::Snapshot(0)
        };
        assert!(snapshotted(6_999, 6_999, 70));
        assert!(!snapshotted(7_000, 0, 70));
        assert!(!snapshotted(0, 7_000, 70));
        assert!(!snapshotted(0, 0, 0));
        // A margin past every percentage: the highest there is, no wrap.
        for start_pct in [1 << 32, 1 << 62] {
            assert!(snapshotted(u32::MAX - 1, 0, start_pct));
            assert!(!snapshotted(u32::MAX, 0, start_pct));
        }
        // A pool whose room isn't known whole, or that `lvs` didn't list.
        let mut f = facts();
        let unread = Some("the room of its thin pool vg/pool couldn't be read".to_string());
        f.lvs.get_mut("vg/pool").unwrap().meta = None;
        assert_eq!(why_live("vg/srv", &f), unread);
        f.lvs.insert(
            "vg/pool".into(),
            LvFacts {
                data: None,
                ..pool(0, 0)
            },
        );
        assert_eq!(why_live("vg/srv", &f), unread);
        f.lvs.remove("vg/pool");
        assert_eq!(why_live("vg/srv", &f), unread);
    }

    #[test]
    fn a_run_makes_a_thousand_snapshots_at_most() {
        // autorewritten
        // Two over, in two VGs.  The first entry, read live, doesn't count;
        // the last one's file system is said before the limit.
        let es: Vec<Entry> = (0..SNAPSHOTS_MAX + 4)
            .map(|i| {
                let btrfs = i == 0 || i == SNAPSHOTS_MAX + 3;
                entry(&format!("/{i}"), if btrfs { "btrfs" } else { "ext4" })
            })
            .collect();
        let vg = |i: usize| if i < 600 { "v1" } else { "v2" };
        let cands: Vec<Candidate<'_>> = es
            .iter()
            .enumerate()
            .map(|(i, e)| on(e, &format!("{}/{i}", vg(i))))
            .collect();
        let mut f = Facts::default();
        for vg in ["v1", "v2"] {
            let room = VgFacts {
                extent: 1,
                free: 5000,
            };
            f.vgs.insert(vg.into(), room);
        }
        // 1002 isn't in the facts: the limit is said first.
        for i in 0..SNAPSHOTS_MAX + 2 {
            f.lvs.insert(key(vg(i), &i.to_string()), lv("linear", 1));
        }
        let p = plan(&cands, &f, 70);
        assert_eq!(p.groups[0].snaps.len(), 599);
        assert_eq!(p.groups[1].snaps.len(), 401);
        assert_eq!(p.reads["/1000"], Decision::Snapshot(1));
        assert_eq!(
            p.said[1..],
            [
                "LVM v2/1001 (/1001): read live: the run makes 1000 LVM snapshots at most",
                "LVM v2/1002 (/1002): read live: the run makes 1000 LVM snapshots at most",
                "LVM v2/1003 (/1003): read live: btrfs on LVM isn't snapshotted (bko-holt ro-mount mounts ext3, ext4 and XFS)"
            ]
        );
    }

    #[test]
    fn words_alone_are_no_fault() {
        // autorewritten
        let mut f = Faults::default();
        f.said.push("the room couldn't be read".into());
        assert!(f.is_empty());
        let overflowed = Faults {
            overflowed: vec!["vg/snap of vg/root (/)".into()],
            ..Faults::default()
        };
        assert!(!overflowed.is_empty());
        f.ceiling.push(Ceiling {
            lv: "vg/srv".into(),
            path: "/srv".into(),
            pool: "vg/pool".into(),
            why: "its data is 91.20% full".into(),
        });
        assert!(!f.is_empty());
    }

    #[test]
    fn a_pool_at_the_ceiling_is_told() {
        // autorewritten
        let data = |shown: &str| Some(format!("its data is {shown} full"));
        assert_eq!(at_ceiling(Some(8999), Some(100), 90), None);
        assert_eq!(at_ceiling(Some(9000), Some(100), 90), data("90.00%"));
        assert_eq!(at_ceiling(Some(9100), Some(9500), 90), data("91.00%"));
        assert_eq!(
            at_ceiling(Some(10), Some(9500), 90).as_deref(),
            Some("its metadata is 95.00% full")
        );
        assert_eq!(
            at_ceiling(None, Some(9000), 90).as_deref(),
            Some("its metadata is 90.00% full")
        );
        assert_eq!(at_ceiling(None, None, 0), None);
        assert_eq!(at_ceiling(Some(0), None, 0), data("0.00%"));
        // A ceiling past every percentage: the highest there is, no wrap.
        for stop_pct in [1 << 32, 1 << 62] {
            assert_eq!(at_ceiling(Some(u32::MAX - 1), None, stop_pct), None);
            assert_eq!(
                at_ceiling(Some(u32::MAX), None, stop_pct),
                data("42949672.95%")
            );
        }
    }
}
