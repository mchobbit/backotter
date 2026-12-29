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
        Entry {
            path: path.into(),
            fstype: fstype.into(),
            source: format!("/dev/mapper/vg-{}", path.trim_start_matches('/')),
            device: Some("dm-0".into()),
            subvol: None,
            origin: Origin::Live { from: path.into() },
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

    fn facts() -> Facts {
        let (vgs, lvs) = parse_lvs(LVS);
        Facts {
            vgs,
            lvs,
            held: BTreeMap::new(),
            thin_autoextend: Some(100),
        }
    }

    #[test]
    fn parsed() {
        let f = facts();
        assert_eq!(
            f.vgs["vg"],
            VgFacts {
                extent: 4 << 20,
                free: 300
            }
        );
        assert_eq!(f.vgs["t2"].free, 0);
        assert_eq!(f.lvs["vg/pool"].data, Some(1250));
        assert_eq!(f.lvs["vg/pool"].meta, Some(800));
        assert_eq!(f.lvs["vg/srv"].pool, "pool");
        assert_eq!(f.lvs["vg/root"].data, None);
        assert!(f.lvs["vg/old"].is_snapshot());
        assert_eq!(f.lvs.len(), 9);
        assert_eq!(f.lvs["vg/pool"].profile, "");
        let (_, l) =
            parse_lvs("  vg|pool|1|thin-pool||twi-aotz--|1.00|1.00|4194304|3|docker-thinpool\n");
        assert_eq!(l["vg/pool"].profile, "docker-thinpool");
        assert_eq!(pct("100.00"), Some(10_000));
        assert_eq!(pct("8.3"), Some(830));
        assert_eq!(pct("7"), Some(700));
        for s in ["", "x", "1.234", "-1", ".5"] {
            assert_eq!(pct(s), None, "{s:?}");
        }
        assert_eq!(shown_pct(912), "9.12%");
        let over = LvFacts {
            attr: "sri-Ios--k".into(),
            ..f.lvs["vg/old"].clone()
        };
        assert!(over.overflowed() && !f.lvs["vg/old"].overflowed());
        let full = LvFacts {
            data: Some(10_000),
            ..f.lvs["vg/old"].clone()
        };
        assert!(full.overflowed());
        assert_eq!(cow_extents(10 << 30, 4 << 20, 10), 256);
        assert_eq!(cow_extents(1, 4 << 20, 10), 1);
        assert_eq!(cow_extents((4 << 20) * 11, 4 << 20, 10), 2);
        assert_eq!(at_ceiling(Some(8999), Some(100), 90), None);
        assert_eq!(
            at_ceiling(Some(9000), Some(100), 90).as_deref(),
            Some("its data is 90.00% full")
        );
        assert_eq!(
            at_ceiling(Some(10), Some(9500), 90).as_deref(),
            Some("its metadata is 95.00% full")
        );
    }

    #[test]
    #[allow(clippy::too_many_lines, reason = "each rule in turn")]
    fn planned() {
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
        let lv = |i: usize, vg: &str, lv: &str| Candidate {
            entry: &es[i],
            vg: vg.into(),
            lv: lv.into(),
            live: None,
        };
        let cands = [
            lv(0, "vg", "root"),
            lv(1, "vg", "home"),
            lv(2, "vg", "srv"),
            lv(3, "vg", "var"),
            lv(4, "vg", "old"),
            lv(5, "vg", "vdo"),
            lv(6, "t2", "data"),
            lv(7, "vg", "f2"),
            lv(8, "vg", "gone"),
        ];
        let f = facts();
        let p = plan(&cands, &f, 70);
        assert_eq!(p.groups.len(), 1, "{:?}", p.said);
        let g = &p.groups[0];
        assert_eq!(g.vg, "vg");
        // 300 free: root takes 256, home's 512 doesn't fit in the 44
        // left, var's 26 does.
        assert_eq!(g.paths(), ["/", "/srv", "/var"]);
        assert_eq!(g.snaps[0].how, How::Classic { extents: 256 });
        assert_eq!(
            g.snaps[1].how,
            How::Thin {
                pool: "vg/pool".into()
            }
        );
        assert_eq!(g.snaps[2].how, How::Classic { extents: 26 });
        assert_eq!(g.pools(), ["vg/pool"]);
        let said = |path: &str| {
            p.said
                .iter()
                .find(|s| s.contains(&format!("({path}): read live")))
                .cloned()
                .unwrap_or_default()
        };
        assert_eq!(
            said("/home"),
            "LVM vg/home (/home): read live: its volume group vg has 44 free extents left, less than the 512 (10% of the LV) its snapshot needs"
        );
        assert!(said("/old").ends_with("it is an LVM snapshot itself"));
        assert!(said("/vdo").ends_with("its segment type vdo isn't snapshotted"));
        assert!(said("/data").contains(
            "its thin pool t2/full is 70.00% full (data) and 10.00% (metadata): a thin snapshot is made only when both are under 70%"
        ));
        assert!(said("/f2").ends_with(
            "f2fs on LVM isn't snapshotted (bko-holt ro-mount mounts ext3, ext4 and XFS)"
        ));
        assert!(said("/gone").ends_with("its room couldn't be read"));
        assert_eq!(p.reads["/"], Decision::Snapshot(0));
        assert!(matches!(p.reads["/home"], Decision::Live(_)));
        // A margin of 75% lets t2's pool through; a held LV stays live.
        let mut f2 = facts();
        f2.held.insert("vg/srv".into(), "20261221-101500".into());
        let p = plan(&cands, &f2, 75);
        assert_eq!(p.groups.len(), 2);
        assert_eq!(p.groups[1].paths(), ["/data"]);
        assert!(!p.groups[0].paths().contains(&"/srv".to_string()));
        assert!(p.said.iter().any(|s| s
            == "LVM vg/srv (/srv): read live: a run (20261221-101500) stopped its backup at its thin pool's ceiling: read live until `bko-backup setup` is run again"));
        // The VG's room unknown: its classic LVs read live.
        let mut f3 = facts();
        f3.vgs.clear();
        let p = plan(&cands[..1], &f3, 70);
        assert!(p.groups.is_empty());
        assert!(p.said[0].ends_with("the room of its volume group vg couldn't be read"));
        // The thin pool in vg may autoextend into its free extents: its
        // classic LVs read live, its thin one still snapshotted.
        let mut f5 = facts();
        f5.thin_autoextend = Some(80);
        let p = plan(&cands[..4], &f5, 70);
        assert_eq!(p.groups[0].paths(), ["/srv"], "{:?}", p.said);
        assert!(p.said.iter().any(|s| s == "LVM vg/root (/): read live: its volume group vg has the thin pool vg/pool, which grows into the free extents a snapshot would take (it autoextends at 80% (lvm.conf))"), "{:?}", p.said);
        f5.thin_autoextend = None;
        let p = plan(&cands[..1], &f5, 70);
        assert!(
            p.said[0].ends_with("(whether it autoextends couldn't be read (lvmconfig))"),
            "{:?}",
            p.said
        );
        f5.thin_autoextend = Some(100);
        f5.lvs.get_mut("vg/pool").unwrap().profile = "docker-thinpool".into();
        let p = plan(&cands[..1], &f5, 70);
        assert!(
            p.said[0].ends_with("(its profile docker-thinpool may turn its autoextend on)"),
            "{:?}",
            p.said
        );
        assert_eq!(
            parse_autoextend("thin_pool_autoextend_threshold=70\n"),
            Some(70)
        );
        assert_eq!(
            parse_autoextend("  thin_pool_autoextend_threshold = 100\n"),
            Some(100)
        );
        assert_eq!(parse_autoextend("thin_pool_autoextend_threshold=x\n"), None);
        assert_eq!(parse_autoextend(""), None);
        // A mount a snapshot's wouldn't read the same: live, said.
        let mut c = lv(0, "vg", "root");
        c.live = Some("its mount is idmapped".into());
        let p = plan(&[c], &facts(), 70);
        assert!(p.groups.is_empty());
        assert_eq!(
            p.said[0],
            "LVM vg/root (/): read live: its mount is idmapped"
        );
        // The first free count said without "left".
        let mut f4 = facts();
        f4.vgs.get_mut("vg").unwrap().free = 3;
        let p = plan(&cands[..1], &f4, 70);
        assert!(p.said[0].ends_with(
            "its volume group vg has 3 free extents, less than the 256 (10% of the LV) its snapshot needs"
        ), "{:?}", p.said);
    }
}
