//! A volume group's metadata as LVM's own text, for `vgcfgrestore`, its thin
//! pools' among it.

use super::names::{num, s};
use crate::json::{Obj, Value};
use std::collections::BTreeSet;

/// An LVM metadata value in its text format.
fn lvm_text(v: &Value, indent: usize, out: &mut String) {
    // autoreviewed: original kept
    let pad = "\t".repeat(indent);
    if let Value::Obj(kv) = v {
        for (k, x) in kv {
            match x {
                Value::Obj(_) => {
                    *out += &format!("{pad}{k} {{\n");
                    lvm_text(x, indent + 1, out);
                    *out += &format!("{pad}}}\n");
                }
                Value::Null => {}
                _ => *out += &format!("{pad}{k} = {}\n", lvm_scalar(x)),
            }
        }
    }
}

fn lvm_scalar(v: &Value) -> String {
    // autoreviewed: original kept
    match v {
        Value::Str(s) => format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")),
        Value::Arr(a) => format!(
            "[{}]",
            a.iter().map(lvm_scalar).collect::<Vec<_>>().join(", ")
        ),
        Value::UInt(n) => n.to_string(),
        Value::Int(n) => n.to_string(),
        Value::Bool(b) => u8::from(*b).to_string(),
        Value::Float(f) => f.to_string(),
        _ => "\"\"".into(),
    }
}

/// A thin pool of a volume group's, as load makes it again with lvcreate
/// once vgcfgrestore has restored the rest of the group
/// (docs/design/vanillaos.md, "Thin pools in `load`").
#[derive(Debug, Clone, PartialEq)]
pub struct ThinPool {
    pub name: String,
    /// The pool's data and metadata LVs (`POOL_tdata`, `POOL_tmeta`), in bytes.
    pub data_bytes: u64,
    pub meta_bytes: u64,
    /// The data LV's stripes (count, stripe size in bytes) when it is
    /// striped across more than one PV.
    pub data_stripes: Option<(u64, u64)>,
    /// The segment's `chunk_size` and discards, where the dump has them;
    /// `zero_new_blocks`, which lvm2 writes only when it is on; the pool LV's
    /// `ERROR_WHEN_FULL` flag.
    pub chunk_bytes: Option<u64>,
    pub discards: Option<String>,
    pub zero: bool,
    pub error_when_full: bool,
    pub attrs: LvAttrs,
    /// Its thin LVs: those without an origin in the source's `device_id`
    /// order, then the snapshots, each after its origin.
    pub thins: Vec<ThinLv>,
    /// How much of its data and metadata the source had in use (the dump's
    /// `data_used_bytes` and `metadata_used_bytes`, from the pool's
    /// `dmsetup status`), where the dump has them.
    pub data_used: Option<u64>,
    pub meta_used: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ThinLv {
    pub name: String,
    /// Its virtual size.
    pub bytes: u64,
    pub device_id: u64,
    pub attrs: LvAttrs,
    /// The thin LV it is a snapshot of, in the same pool (docs/design/qubes.md,
    /// Gate 2): made by `lvcreate -s` in the restore stage, once its origin's
    /// content is there (load/rawvol.rs).
    pub origin: Option<String>,
}

/// What of an LV's own lvcreate doesn't set from its sizes: its tags, its
/// `ACTIVATION_SKIP` flag and read-only permission (no WRITE in its status).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LvAttrs {
    pub tags: Vec<String>,
    pub activation_skip: bool,
    pub read_only: bool,
}

/// Whether LV has FLAG, which the metadata text has under `status` or `flags`.
fn has_flag(lv: &Value, flag: &str) -> bool {
    ["status", "flags"].iter().any(|k| lists(lv, k, flag))
}

/// Whether the list K of V has WORD.
fn lists(v: &Value, k: &str, word: &str) -> bool {
    let list = v.arr_at(&[k]);
    list.iter().any(|x| x.as_str() == Some(word))
}

impl LvAttrs {
    pub(super) fn of(lv: &Value) -> Self {
        let tags = lv.arr_at(&["tags"]).iter();
        Self {
            tags: tags.filter_map(Value::as_str).map(str::to_string).collect(),
            activation_skip: has_flag(lv, "ACTIVATION_SKIP"),
            read_only: lv.get("status").is_some() && !has_flag(lv, "WRITE"),
        }
    }
}

/// A volume group's thin provisioning: its pools, whether lvcreate makes a
/// pool metadata spare (as the source had an `lvolN_pmspare`), why not when
/// the source's was too small to make again, and every LV `vg_metadata`
/// leaves out (the pools, their data and metadata LVs, their thin LVs and
/// the spare).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Thin {
    pub pools: Vec<ThinPool>,
    pub spare: bool,
    pub spare_note: Option<String>,
    pub dropped: Vec<String>,
    /// The pools and thin LVs with no autoactivation (their
    /// `NOAUTOACTIVATE` flag: `--setautoactivation n`, Proxmox's guests').
    pub no_autoactivation: BTreeSet<String>,
}

impl Thin {
    /// The pool or thin LV LV's autoactivation.
    fn autoactivation(&mut self, lv: &Value) {
        if has_flag(lv, "NOAUTOACTIVATE") {
            self.no_autoactivation.extend(s(lv, "name"));
        }
    }
}

fn lv_segments(lv: &Value) -> &[Value] {
    lv.arr_at(&["segments"])
}

fn segment_type(seg: &Value) -> &str {
    seg.get_str("type").unwrap_or("?")
}

/// Whether LV has a segment of type TY.
fn has_segment(lv: &Value, ty: &str) -> bool {
    lv_segments(lv).iter().any(|seg| segment_type(seg) == ty)
}

/// The volume group's thin pools and thin LVs.  Refused: a thin LV with an
/// external origin, a thin snapshot whose origin isn't a thin LV of the same
/// pool in the dump, a pool whose data
/// or metadata LV isn't linear or striped (RAID, cache), a striped metadata
/// LV, data stripes that differ between segments, a pool LV on a PV that
/// isn't allocatable, a pool or thin LV that isn't one segment, and a thin
/// LV whose pool isn't in the group.  And a group whose sizes can't be
/// counted (sizes.rs `vg_impossible`).
pub fn thin_of(vg: &Value) -> Result<Thin, String> {
    // autorewritten
    // No sum or product of the group's sizes below is past a u64 then.
    if let Some(why) = crate::load::sizes::vg_impossible(vg) {
        return Err(why);
    }
    let group = Group {
        name: s(vg, "name").unwrap_or_default(),
        extent: num(vg, "extent_size_bytes").unwrap_or(0),
        lvs: vg.arr_at(&["logical_volumes"]),
        pvs: vg.arr_at(&["physical_volumes"]),
    };
    let mut thin = Thin::default();
    for lv in group.lvs.iter().filter(|lv| has_segment(lv, "thin-pool")) {
        group.add_pool(lv, &mut thin)?;
    }
    for lv in group.lvs.iter().filter(|lv| has_segment(lv, "thin")) {
        group.add_thin_lv(lv, &mut thin)?;
    }
    for p in &mut thin.pools {
        p.thins = thin_forest(&group.name, &p.name, std::mem::take(&mut p.thins))?;
    }
    if !thin.pools.is_empty() {
        group.add_spare(&mut thin)?;
    }
    Ok(thin)
}

/// The volume group `thin_of` reads.
struct Group<'a> {
    name: String,
    /// Its extents' size, in bytes.
    extent: u64,
    lvs: &'a [Value],
    pvs: &'a [Value],
}

/// A thin pool's data or metadata LV: its size in bytes, and its stripes
/// (count, stripe size in bytes) where it has more than one.
struct SubLv {
    name: String,
    bytes: u64,
    stripes: Option<(u64, u64)>,
}

impl Group<'_> {
    /// Adds the thin pool LV to THIN.
    fn add_pool(&self, lv: &Value, thin: &mut Thin) -> Result<(), String> {
        // autorewritten
        let ln = s(lv, "name").unwrap_or_default();
        let pool = format!("thin pool {}/{ln}", self.name);
        let [seg] = lv_segments(lv) else {
            return Err(format!(
                "{pool} has {} segments; version 1 makes a pool of one",
                lv_segments(lv).len()
            ));
        };
        let data = self.sub_lv(&pool, seg, "pool", "data")?;
        let meta = self.sub_lv(&pool, seg, "metadata", "metadata")?;
        if let Some((n, _)) = meta.stripes {
            return Err(format!(
                "{pool}'s metadata LV is striped across {n} PVs; version 1 makes a pool's metadata LV linear only"
            ));
        }
        thin.dropped.extend([data.name, meta.name, ln.clone()]);
        thin.pools.push(ThinPool {
            name: ln,
            data_bytes: data.bytes,
            meta_bytes: meta.bytes,
            data_stripes: data.stripes,
            chunk_bytes: num(seg, "chunk_size").map(|sectors| sectors * 512),
            discards: s(seg, "discards"),
            zero: num(seg, "zero_new_blocks").is_some_and(|z| z != 0),
            error_when_full: has_flag(lv, "ERROR_WHEN_FULL"),
            attrs: LvAttrs::of(lv),
            thins: vec![],
            data_used: num(lv, "data_used_bytes"),
            meta_used: num(lv, "metadata_used_bytes"),
        });
        thin.autoactivation(lv);
        Ok(())
    }

    /// The WHAT LV of POOL ("thin pool VG/LV"), which the pool's segment SEG
    /// names under KEY.
    fn sub_lv(&self, pool: &str, seg: &Value, key: &str, what: &str) -> Result<SubLv, String> {
        // autorewritten
        let name = s(seg, key).ok_or_else(|| format!("{pool} doesn't name its {what} LV"))?;
        let lv = self
            .lvs
            .iter()
            .find(|l| l.get_str("name") == Some(name.as_str()));
        let lv = lv.ok_or_else(|| format!("{pool}'s {what} LV {name} isn't in the group"))?;
        let mut extents = 0;
        let mut stripes: Vec<(u64, u64)> = vec![];
        for g in lv_segments(lv) {
            let ty = segment_type(g);
            if ty != "striped" {
                return Err(format!(
                    "{pool}'s {what} LV {name} has a {ty} segment; version 1 makes thin pools on linear and striped LVs only (not RAID or cache)"
                ));
            }
            self.check_allocatable(g, || format!("{pool}'s {what} LV {name}"))?;
            extents += num(g, "extent_count").unwrap_or(0);
            stripes.push((
                num(g, "stripe_count").unwrap_or(1).max(1),
                num(g, "stripe_size").unwrap_or(0) * 512,
            ));
        }
        stripes.dedup();
        let stripes = match stripes.as_slice() {
            [] | [(1, _)] => None,
            [one] => Some(*one),
            _ => {
                return Err(format!(
                    "{pool}'s {what} LV {name} has segments of different stripes; version 1 makes a pool's data LV with one stripe count and size"
                ));
            }
        };
        Ok(SubLv {
            name,
            bytes: extents * self.extent,
            stripes,
        })
    }

    /// Refuses the striped segment SEG of the LV that WHOSE says where it is
    /// on a PV that lvcreate can't allocate on.
    fn check_allocatable(&self, seg: &Value, whose: impl Fn() -> String) -> Result<(), String> {
        // autorewritten
        // (`stripes`: each PV's name, then its first extent there.)
        let on = seg.arr_at(&["stripes"]).iter().step_by(2);
        let is_allocatable = |pv: &str| {
            let mut pvs = self.pvs.iter();
            pvs.any(|p| p.get_str("name") == Some(pv) && lists(p, "status", "ALLOCATABLE"))
        };
        match on.filter_map(Value::as_str).find(|pv| !is_allocatable(pv)) {
            Some(pv) => Err(format!(
                "{} is on {pv}, which isn't allocatable (pvchange -x n): lvcreate can't make it there again",
                whose()
            )),
            None => Ok(()),
        }
    }

    /// Adds the thin LV LV to its pool in THIN.
    fn add_thin_lv(&self, lv: &Value, thin: &mut Thin) -> Result<(), String> {
        // autorewritten
        let ln = s(lv, "name").unwrap_or_default();
        let called = format!("thin LV {}/{ln}", self.name);
        let [seg] = lv_segments(lv) else {
            return Err(format!(
                "{called} has {} segments; version 1 makes a thin LV of one",
                lv_segments(lv).len()
            ));
        };
        if let Some(o) = seg.get_str("external_origin") {
            return Err(format!(
                "{called} has the external origin {o}; version 1 doesn't make thin LVs with one"
            ));
        }
        let pool = seg.get_str("thin_pool").unwrap_or_default();
        let Some(p) = thin.pools.iter_mut().find(|p| p.name == pool) else {
            return Err(format!(
                "{called}'s pool {pool} isn't a thin pool in the group"
            ));
        };
        p.thins.push(ThinLv {
            name: ln.clone(),
            bytes: num(seg, "extent_count").unwrap_or(0) * self.extent,
            device_id: num(seg, "device_id").unwrap_or(0),
            attrs: LvAttrs::of(lv),
            origin: s(seg, "origin"),
        });
        thin.autoactivation(lv);
        thin.dropped.push(ln);
        Ok(())
    }

    /// Whether THIN gets a pool metadata spare.  lvcreate makes its own for a
    /// pool (with --poolmetadataspare y), sized for the largest pool's
    /// metadata.  One the source had smaller than that (the metadata grown
    /// since) gave back fewer extents than the new one takes: it is made only
    /// where the group's free extents cover the difference.
    fn add_spare(&self, thin: &mut Thin) -> Result<(), String> {
        // autorewritten
        let mut spare = 0;
        for lv in self.lvs {
            let ln = s(lv, "name").unwrap_or_default();
            if !ln.ends_with("_pmspare") || lists(lv, "status", "VISIBLE") {
                continue;
            }
            for g in lv_segments(lv) {
                self.check_allocatable(g, || {
                    format!("the pool metadata spare {}/{ln}", self.name)
                })?;
                spare += num(g, "extent_count").unwrap_or(0) * self.extent;
            }
            thin.spare = true;
            thin.dropped.push(ln);
        }
        let meta = thin.pools.iter().map(|p| p.meta_bytes).max().unwrap_or(0);
        if !thin.spare || spare >= meta {
            return Ok(());
        }
        let free = self.free_bytes();
        if free < meta - spare {
            let human = crate::report::human;
            thin.spare = false;
            thin.spare_note = Some(format!(
                "volume group {}: its pool metadata spare ({}) is smaller than the largest pool's metadata ({}), and the group's {} free can't make up the {} a new one takes: the pools are made without a spare (--poolmetadataspare n); `lvconvert --repair` needs one, which `lvconvert --poolmetadataspare y` makes once there is room",
                self.name,
                human(spare),
                human(meta),
                human(free),
                human(meta - spare),
            ));
        }
        Ok(())
    }

    /// The bytes of the group that no LV has.
    fn free_bytes(&self) -> u64 {
        let total: u64 = self.pvs.iter().filter_map(|p| num(p, "pe_count")).sum();
        let segments = self.lvs.iter().flat_map(lv_segments);
        let used: u64 = segments
            .filter(|g| segment_type(g) == "striped")
            .filter_map(|g| num(g, "extent_count"))
            .sum();
        (total * self.extent).saturating_sub(used * self.extent)
    }
}

/// A pool's thin LVs in the order load makes them: a forest from their
/// origin links, the roots (no origin) in `device_id` order, then each
/// snapshot after its origin, breadth first (a chain of revisions oldest
/// first), siblings in `device_id` order.  A snapshot whose origin isn't a
/// thin LV of this pool, or a loop of origins, is refused.
pub fn thin_forest(vg: &str, pool: &str, mut thins: Vec<ThinLv>) -> Result<Vec<ThinLv>, String> {
    // autorewritten
    thins.sort_by_key(|l| l.device_id);
    let is_in = |name: &String, thins: &[ThinLv]| thins.iter().any(|l| l.name == *name);
    for l in &thins {
        if let Some(o) = l.origin.as_ref().filter(|o| !is_in(o, &thins)) {
            return Err(format!(
                "thin LV {vg}/{} is a thin snapshot of {o}, which isn't a thin LV of pool {pool} in the dump: bko-holt load can't make it without its origin",
                l.name
            ));
        }
    }
    let mut out: Vec<ThinLv> = Vec::new();
    let mut left = thins;
    while !left.is_empty() {
        let has_origin = |l: &ThinLv| l.origin.as_ref().is_none_or(|o| is_in(o, &out));
        let (mut ready, waiting): (Vec<_>, Vec<_>) = left.into_iter().partition(has_origin);
        if ready.is_empty() {
            let names: Vec<&str> = waiting.iter().map(|l| l.name.as_str()).collect();
            return Err(format!(
                "thin LVs {} in {vg}/{pool} are snapshots of each other in a loop",
                names.join(", ")
            ));
        }
        // (Of two with one device_id, which LVM never makes, the last first.)
        ready.reverse();
        ready.sort_by_key(|l| l.device_id);
        out.extend(ready);
        left = waiting;
    }
    Ok(out)
}

/// The tags of a group or an LV in the dump (`tags`, there only where it
/// has some), as the metadata text has them: None where it has none.
fn tags_of(v: &Value) -> Option<Value> {
    v.get("tags")
        .filter(|t| t.as_array().is_some_and(|a| !a.is_empty()))
        .cloned()
}

/// The volume group as `vgcfgrestore` reads it, from the dump's view of it:
/// without its thin pools and thin LVs (`thin_of`'s `dropped`), which
/// lvcreate makes after it.  The group's and its LVs' tags are in it, so
/// vgcfgrestore puts them back.  Err when the group's, a PV's or an LV's name
/// isn't one LVM would make (`sys::safe_lvm_name`): the group's names a
/// file under `RUN_DIR/lvm`, and all of them are LVM's argv (ext-audit 001).
/// Err too when an ID in it isn't one LVM reads (`sys::safe_lvm_id`):
/// pvcreate and vgcfgrestore would refuse it, after the wipe.
/// At the dump's seqno; load writes `vg_metadata_at` (`restore_seqno`).
pub fn vg_metadata(vg: &Value) -> Result<String, String> {
    vg_metadata_at(vg, num(vg, "seqno").unwrap_or(1))
}

/// `vg_metadata` with SEQNO for the group's seqno.
pub(crate) fn vg_metadata_at(vg: &Value, seqno: u64) -> Result<String, String> {
    // autorewritten
    let name = s(vg, "name").ok_or("a volume group without a name")?;
    let name = lvm_name("the name", name)?;
    let extent_bytes = num(vg, "extent_size_bytes").ok_or("no extent size")?;
    let thin = thin_of(vg)?;
    let mut pvs = Obj::new();
    for pv in vg.arr_at(&["physical_volumes"]) {
        let pn = lvm_name("PV", s(pv, "name").ok_or("a PV without a name")?)?;
        pvs.put(&pn, pv_metadata(&pn, pv)?);
    }
    let mut lvs = Obj::new();
    for lv in vg.arr_at(&["logical_volumes"]) {
        let ln = lvm_name("LV", s(lv, "name").ok_or("an LV without a name")?)?;
        if !thin.dropped.contains(&ln) {
            lvs.put(&ln, lv_metadata(&name, &ln, lv)?);
        }
    }
    let group = Obj::new()
        .set("id", lvm_id("its", vg)?)
        .set("seqno", seqno)
        .set("format", s(vg, "format").unwrap_or("lvm2".into()))
        .set("status", or_empty(vg, "status"))
        .set("flags", or_empty(vg, "flags"))
        .set_some("tags", tags_of(vg))
        .set("extent_size", extent_bytes / 512)
        .set("max_lv", num(vg, "max_lv").unwrap_or(0))
        .set("max_pv", num(vg, "max_pv").unwrap_or(0))
        .set("metadata_copies", num(vg, "metadata_copies").unwrap_or(0))
        .set("physical_volumes", pvs)
        .set("logical_volumes", lvs);
    let doc = Obj::new()
        .set(&name, group)
        .set("contents", "Text Format Volume Group")
        .set("version", 1u64)
        .set("description", "made by bko-holt load from a bko-holt dump")
        .set("creation_host", or_null(vg, "creation_host"))
        .set("creation_time", or_null(vg, "creation_time"))
        .build();
    let mut out = String::new();
    lvm_text(&doc, 0, &mut out);
    Ok(out)
}

/// The physical volume PV, named PN, as the metadata text has it.
fn pv_metadata(pn: &str, pv: &Value) -> Result<Value, String> {
    // autorewritten
    // vgcfgrestore takes a PV without a size, never one without this.
    let Some(pe_start) = num(pv, "pe_start_bytes") else {
        return Err(format!(
            "the dump doesn't give where {pn}'s extents start (pe_start_bytes)"
        ));
    };
    Ok(Obj::new()
        .set("id", lvm_id(&format!("PV {pn}'s"), pv)?)
        .set("device", or_null(pv, "device_hint"))
        .set("status", or_empty(pv, "status"))
        .set("flags", Value::Arr(vec![]))
        .set("dev_size", num(pv, "dev_size_bytes").map(|b| b / 512))
        .set("pe_start", pe_start / 512)
        .set("pe_count", num(pv, "pe_count"))
        .build())
}

/// The logical volume LV, LN of group VG, as the metadata text has it:
/// writable and activated, whatever it was (close sets its `ACTIVATION_SKIP`
/// and read-only flags back, `Builder::vg`).
fn lv_metadata(vg: &str, ln: &str, lv: &Value) -> Result<Value, String> {
    // autorewritten
    let segs = lv_segments(lv);
    if let Some(ty) = segs.iter().map(segment_type).find(|ty| *ty != "striped") {
        return Err(format!(
            "LV {vg}/{ln} has a {ty} segment; version 1 makes linear and striped LVs only"
        ));
    }
    let without_skip = |k: &str| -> Vec<Value> {
        let list = lv.arr_at(&[k]).iter();
        list.filter(|x| x.as_str() != Some("ACTIVATION_SKIP"))
            .cloned()
            .collect()
    };
    let mut status = without_skip("status");
    if lv.get("status").is_some() && !lists(lv, "status", "WRITE") {
        let read = status.iter().position(|x| x.as_str() == Some("READ"));
        status.insert(read.map_or(0, |i| i + 1), "WRITE".into());
    }
    let mut o = Obj::new()
        .set("id", lvm_id(&format!("LV {ln}'s"), lv)?)
        .set("status", Value::Arr(status))
        .set("flags", Value::Arr(without_skip("flags")))
        .set_some("tags", tags_of(lv))
        .set("creation_host", or_null(lv, "creation_host"))
        .set("creation_time", or_null(lv, "creation_time"))
        .set("segment_count", segs.len() as u64);
    for (i, seg) in segs.iter().enumerate() {
        o.put(&format!("segment{}", i + 1), seg.clone());
    }
    Ok(o.build())
}

/// N, the name of WHAT, where LVM would make it.
fn lvm_name(what: &str, n: String) -> Result<String, String> {
    if crate::sys::safe_lvm_name(&n) {
        return Ok(n);
    }
    Err(format!(
        "{what} {n:?} isn't a name LVM makes (1 to 127 of A-Z a-z 0-9 + _ . -, not . or .., no leading -)"
    ))
}

/// V's ID, where LVM reads it; WHAT: whose it is.
fn lvm_id(what: &str, v: &Value) -> Result<Value, String> {
    match v.get_str("id") {
        Some(id) if !crate::sys::safe_lvm_id(id) => Err(format!(
            "{what} ID {id:?} isn't one LVM takes (32 of A-Z a-z 0-9 ! #, hyphens not counted): pvcreate or vgcfgrestore would refuse it, after the disk is wiped; check the source and dump it again"
        )),
        _ => Ok(or_null(v, "id")),
    }
}

/// V's K as it is, or else null (which the text leaves out).
fn or_null(v: &Value, k: &str) -> Value {
    v.get(k).cloned().unwrap_or(Value::Null)
}

/// V's K as it is, or else an empty list.
fn or_empty(v: &Value, k: &str) -> Value {
    v.get(k).cloned().unwrap_or(Value::Arr(vec![]))
}
