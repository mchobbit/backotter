//! A volume group's metadata as LVM's own text, for `vgcfgrestore`, its thin
//! pools' among it.

use super::names::{num, s};
use crate::json::Value;
use std::collections::BTreeSet;

/// An LVM metadata value in its text format.
fn lvm_text(v: &Value, indent: usize, out: &mut String) {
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

impl LvAttrs {
    pub(super) fn of(lv: &Value) -> Self {
        let list = |k: &str| {
            lv.get(k)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        let has = |f: &str| {
            list("status")
                .iter()
                .chain(list("flags").iter())
                .any(|x| x.as_str() == Some(f))
        };
        Self {
            tags: list("tags")
                .iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect(),
            activation_skip: has("ACTIVATION_SKIP"),
            read_only: lv.get("status").is_some() && !has("WRITE"),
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
        let off = [lv.get("status"), lv.get("flags")]
            .into_iter()
            .flatten()
            .filter_map(Value::as_array)
            .flatten()
            .any(|x| x.as_str() == Some("NOAUTOACTIVATE"));
        if let Some(n) = s(lv, "name").filter(|_| off) {
            self.no_autoactivation.insert(n);
        }
    }
}

fn lv_segments(lv: &Value) -> Vec<Value> {
    lv.get("segments")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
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
    let name = s(vg, "name").unwrap_or_default();
    // No sum or product of the group's sizes below is past a u64 then.
    if let Some(why) = crate::load::sizes::vg_impossible(vg) {
        return Err(why);
    }
    let ext = num(vg, "extent_size_bytes").unwrap_or(0);
    let lvs = vg
        .get("logical_volumes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let pvs = vg
        .get("physical_volumes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let by_name = |n: &str| lvs.iter().find(|l| s(l, "name").as_deref() == Some(n));
    let ty_of = |seg: &Value| {
        seg.get("type")
            .and_then(Value::as_str)
            .unwrap_or("?")
            .to_string()
    };
    // The PVs a striped segment sits on that lvcreate can't allocate on.
    let unallocatable = |seg: &Value| -> Vec<String> {
        let on = seg
            .get("stripes")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        on.iter()
            .step_by(2)
            .filter_map(|x| x.as_str())
            .filter(|pv| {
                !pvs.iter().any(|p| {
                    s(p, "name").as_deref() == Some(pv)
                        && p.get("status")
                            .and_then(Value::as_array)
                            .is_some_and(|a| a.iter().any(|x| x.as_str() == Some("ALLOCATABLE")))
                })
            })
            .map(str::to_string)
            .collect()
    };
    let mut t = Thin::default();
    for lv in &lvs {
        let ln = s(lv, "name").unwrap_or_default();
        let segs = lv_segments(lv);
        if !segs.iter().any(|g| ty_of(g) == "thin-pool") {
            continue;
        }
        if segs.len() != 1 {
            return Err(format!(
                "thin pool {name}/{ln} has {} segments; version 1 makes a pool of one",
                segs.len()
            ));
        }
        let seg = &segs[0];
        // A sub-LV's size, and its stripes (count, stripe size) when more
        // than one.
        let mut size = |key: &str, what: &str| -> Result<(u64, Option<(u64, u64)>), String> {
            let sub = s(seg, key)
                .ok_or_else(|| format!("thin pool {name}/{ln} doesn't name its {what} LV"))?;
            let l = by_name(&sub).ok_or_else(|| {
                format!("thin pool {name}/{ln}'s {what} LV {sub} isn't in the group")
            })?;
            let mut extents = 0;
            let mut stripes: Vec<(u64, u64)> = vec![];
            for g in lv_segments(l) {
                let ty = ty_of(&g);
                if ty != "striped" {
                    return Err(format!(
                        "thin pool {name}/{ln}'s {what} LV {sub} has a {ty} segment; version 1 makes thin pools on linear and striped LVs only (not RAID or cache)"
                    ));
                }
                if let Some(pv) = unallocatable(&g).first() {
                    return Err(format!(
                        "thin pool {name}/{ln}'s {what} LV {sub} is on {pv}, which isn't allocatable (pvchange -x n): lvcreate can't make it there again"
                    ));
                }
                extents += num(&g, "extent_count").unwrap_or(0);
                stripes.push((
                    num(&g, "stripe_count").unwrap_or(1).max(1),
                    num(&g, "stripe_size").unwrap_or(0) * 512,
                ));
            }
            stripes.dedup();
            let striped = match stripes.as_slice() {
                [] | [(1, _)] => None,
                [one] => Some(*one),
                _ => {
                    return Err(format!(
                        "thin pool {name}/{ln}'s {what} LV {sub} has segments of different stripes; version 1 makes a pool's data LV with one stripe count and size"
                    ));
                }
            };
            t.dropped.push(sub);
            Ok((extents * ext, striped))
        };
        let (data_bytes, data_stripes) = size("pool", "data")?;
        let (meta_bytes, meta_stripes) = size("metadata", "metadata")?;
        if let Some((n, _)) = meta_stripes {
            return Err(format!(
                "thin pool {name}/{ln}'s metadata LV is striped across {n} PVs; version 1 makes a pool's metadata LV linear only"
            ));
        }
        t.dropped.push(ln.clone());
        t.pools.push(ThinPool {
            name: ln,
            data_bytes,
            meta_bytes,
            data_stripes,
            chunk_bytes: num(seg, "chunk_size").map(|c| c * 512),
            discards: s(seg, "discards"),
            zero: num(seg, "zero_new_blocks").is_some_and(|z| z != 0),
            error_when_full: [lv.get("status"), lv.get("flags")]
                .into_iter()
                .flatten()
                .filter_map(Value::as_array)
                .flatten()
                .any(|x| x.as_str() == Some("ERROR_WHEN_FULL")),
            attrs: LvAttrs::of(lv),
            thins: vec![],
            data_used: num(lv, "data_used_bytes"),
            meta_used: num(lv, "metadata_used_bytes"),
        });
        t.autoactivation(lv);
    }
    for lv in &lvs {
        let ln = s(lv, "name").unwrap_or_default();
        let segs = lv_segments(lv);
        if !segs.iter().any(|g| ty_of(g) == "thin") {
            continue;
        }
        if segs.len() != 1 {
            return Err(format!(
                "thin LV {name}/{ln} has {} segments; version 1 makes a thin LV of one",
                segs.len()
            ));
        }
        let seg = &segs[0];
        if let Some(o) = s(seg, "external_origin") {
            return Err(format!(
                "thin LV {name}/{ln} has the external origin {o}; version 1 doesn't make thin LVs with one"
            ));
        }
        let pool = s(seg, "thin_pool").unwrap_or_default();
        let Some(p) = t.pools.iter_mut().find(|p| p.name == pool) else {
            return Err(format!(
                "thin LV {name}/{ln}'s pool {pool} isn't a thin pool in the group"
            ));
        };
        p.thins.push(ThinLv {
            name: ln.clone(),
            bytes: num(seg, "extent_count").unwrap_or(0) * ext,
            device_id: num(seg, "device_id").unwrap_or(0),
            attrs: LvAttrs::of(lv),
            origin: s(seg, "origin"),
        });
        t.autoactivation(lv);
        t.dropped.push(ln);
    }
    for p in &mut t.pools {
        p.thins = thin_forest(&name, &p.name, std::mem::take(&mut p.thins))?;
    }
    // The spare: lvcreate makes its own for a pool (with
    // --poolmetadataspare y), sized for the largest pool's metadata.  One
    // the source had smaller than that (the metadata grown since) gave
    // back fewer extents than the new one takes: it is made only where the
    // group's free extents cover the difference.
    if !t.pools.is_empty() {
        let mut spare_bytes = 0;
        for lv in &lvs {
            let ln = s(lv, "name").unwrap_or_default();
            let visible = lv
                .get("status")
                .and_then(Value::as_array)
                .is_some_and(|a| a.iter().any(|x| x.as_str() == Some("VISIBLE")));
            if ln.ends_with("_pmspare") && !visible {
                for g in lv_segments(lv) {
                    if let Some(pv) = unallocatable(&g).first() {
                        return Err(format!(
                            "the pool metadata spare {name}/{ln} is on {pv}, which isn't allocatable (pvchange -x n): lvcreate can't make it there again"
                        ));
                    }
                    spare_bytes += num(&g, "extent_count").unwrap_or(0) * ext;
                }
                t.spare = true;
                t.dropped.push(ln);
            }
        }
        let meta = t.pools.iter().map(|p| p.meta_bytes).max().unwrap_or(0);
        if t.spare && spare_bytes < meta {
            let total: u64 = pvs.iter().filter_map(|p| num(p, "pe_count")).sum::<u64>() * ext;
            let used: u64 = lvs
                .iter()
                .flat_map(lv_segments)
                .filter(|g| ty_of(g) == "striped")
                .filter_map(|g| num(&g, "extent_count"))
                .sum::<u64>()
                * ext;
            let free = total.saturating_sub(used);
            if free < meta - spare_bytes {
                t.spare = false;
                t.spare_note = Some(format!(
                    "volume group {name}: its pool metadata spare ({}) is smaller than the largest pool's metadata ({}), and the group's {} free can't make up the {} a new one takes: the pools are made without a spare (--poolmetadataspare n); `lvconvert --repair` needs one, which `lvconvert --poolmetadataspare y` makes once there is room",
                    crate::report::human(spare_bytes),
                    crate::report::human(meta),
                    crate::report::human(free),
                    crate::report::human(meta - spare_bytes),
                ));
            }
        }
    }
    Ok(t)
}

/// A pool's thin LVs in the order load makes them: a forest from their
/// origin links, the roots (no origin) in `device_id` order, then each
/// snapshot after its origin, breadth first (a chain of revisions oldest
/// first), siblings in `device_id` order.  A snapshot whose origin isn't a
/// thin LV of this pool, or a loop of origins, is refused.
pub fn thin_forest(vg: &str, pool: &str, mut thins: Vec<ThinLv>) -> Result<Vec<ThinLv>, String> {
    thins.sort_by_key(|l| l.device_id);
    for l in &thins {
        if let Some(o) = &l.origin {
            if !thins.iter().any(|x| &x.name == o) {
                return Err(format!(
                    "thin LV {vg}/{} is a thin snapshot of {o}, which isn't a thin LV of pool {pool} in the dump: bko-holt load can't make it without its origin",
                    l.name
                ));
            }
        }
    }
    let mut out: Vec<ThinLv> = Vec::new();
    let mut left = thins;
    loop {
        let before = out.len();
        let ready: Vec<usize> = (0..left.len())
            .filter(|&i| {
                left[i]
                    .origin
                    .as_ref()
                    .is_none_or(|o| out.iter().any(|x| &x.name == o))
            })
            .collect();
        for i in ready.into_iter().rev() {
            out.push(left.remove(i));
        }
        // (Each round's newly ready ones, in device_id order.)
        out[before..].sort_by_key(|l| l.device_id);
        if left.is_empty() {
            return Ok(out);
        }
        if out.len() == before {
            return Err(format!(
                "thin LVs {} in {vg}/{pool} are snapshots of each other in a loop",
                left.iter()
                    .map(|l| l.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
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
    use crate::json::Obj;
    let lvm_name = |what: &str, n: String| {
        if crate::sys::safe_lvm_name(&n) {
            Ok(n)
        } else {
            Err(format!(
                "{what} {n:?} isn't a name LVM makes (1 to 127 of A-Z a-z 0-9 + _ . -, not . or .., no leading -)"
            ))
        }
    };
    let lvm_id = |what: &str, v: &Value| match s(v, "id") {
        Some(id) if !crate::sys::safe_lvm_id(&id) => Err(format!(
            "{what} ID {id:?} isn't one LVM takes (32 of A-Z a-z 0-9 ! #, hyphens not counted): pvcreate or vgcfgrestore would refuse it, after the disk is wiped; check the source and dump it again"
        )),
        _ => Ok(v.get("id").cloned().unwrap_or(Value::Null)),
    };
    let name = lvm_name(
        "the name",
        s(vg, "name").ok_or("a volume group without a name")?,
    )?;
    let ext = num(vg, "extent_size_bytes").ok_or("no extent size")? / 512;
    let thin = thin_of(vg)?;
    let mut pvs = Obj::new();
    for pv in vg
        .get("physical_volumes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let pn = lvm_name("PV", s(pv, "name").ok_or("a PV without a name")?)?;
        // vgcfgrestore takes a PV without a size, never one without this.
        if num(pv, "pe_start_bytes").is_none() {
            return Err(format!(
                "the dump doesn't give where {pn}'s extents start (pe_start_bytes)"
            ));
        }
        pvs.put(
            &pn,
            Obj::new()
                .set("id", lvm_id(&format!("PV {pn}'s"), pv)?)
                .set(
                    "device",
                    pv.get("device_hint").cloned().unwrap_or(Value::Null),
                )
                .set(
                    "status",
                    pv.get("status").cloned().unwrap_or(Value::Arr(vec![])),
                )
                .set("flags", Value::Arr(vec![]))
                .set("dev_size", num(pv, "dev_size_bytes").map(|b| b / 512))
                .set("pe_start", num(pv, "pe_start_bytes").map(|b| b / 512))
                .set("pe_count", num(pv, "pe_count"))
                .build(),
        );
    }
    let mut lvs = Obj::new();
    for lv in vg
        .get("logical_volumes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let ln = lvm_name("LV", s(lv, "name").ok_or("an LV without a name")?)?;
        if thin.dropped.contains(&ln) {
            continue;
        }
        let segs = lv
            .get("segments")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for seg in &segs {
            let ty = seg.get("type").and_then(Value::as_str).unwrap_or("?");
            if ty != "striped" {
                return Err(format!(
                    "LV {name}/{ln} has a {ty} segment; version 1 makes linear and striped LVs only"
                ));
            }
        }
        let mut status: Vec<Value> = lv
            .get("status")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|x| x.as_str() != Some("ACTIVATION_SKIP"))
            .collect();
        if lv.get("status").is_some() && !status.iter().any(|x| x.as_str() == Some("WRITE")) {
            let idx = status
                .iter()
                .position(|x| x.as_str() == Some("READ"))
                .map_or(0, |i| i + 1);
            status.insert(idx, Value::Str("WRITE".into()));
        }
        let flags: Vec<Value> = lv
            .get("flags")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|x| x.as_str() != Some("ACTIVATION_SKIP"))
            .collect();
        let mut o = Obj::new()
            .set("id", lvm_id(&format!("LV {ln}'s"), lv)?)
            .set("status", Value::Arr(status))
            .set("flags", Value::Arr(flags))
            .set_some("tags", tags_of(lv))
            .set(
                "creation_host",
                lv.get("creation_host").cloned().unwrap_or(Value::Null),
            )
            .set(
                "creation_time",
                lv.get("creation_time").cloned().unwrap_or(Value::Null),
            )
            .set("segment_count", segs.len() as u64);
        for (i, seg) in segs.into_iter().enumerate() {
            o.put(&format!("segment{}", i + 1), seg);
        }
        lvs.put(&ln, o.build());
    }
    let body = Obj::new()
        .set("id", lvm_id("its", vg)?)
        .set("seqno", seqno)
        .set("format", s(vg, "format").unwrap_or("lvm2".into()))
        .set(
            "status",
            vg.get("status").cloned().unwrap_or(Value::Arr(vec![])),
        )
        .set(
            "flags",
            vg.get("flags").cloned().unwrap_or(Value::Arr(vec![])),
        )
        .set_some("tags", tags_of(vg))
        .set("extent_size", ext)
        .set("max_lv", num(vg, "max_lv").unwrap_or(0))
        .set("max_pv", num(vg, "max_pv").unwrap_or(0))
        .set("metadata_copies", num(vg, "metadata_copies").unwrap_or(0))
        .set("physical_volumes", pvs)
        .set("logical_volumes", lvs);
    let doc = Obj::new()
        .set(&name, body)
        .set("contents", "Text Format Volume Group")
        .set("version", 1u64)
        .set("description", "made by bko-holt load from a bko-holt dump")
        .set(
            "creation_host",
            vg.get("creation_host").cloned().unwrap_or(Value::Null),
        )
        .set(
            "creation_time",
            vg.get("creation_time").cloned().unwrap_or(Value::Null),
        )
        .build();
    let mut out = String::new();
    lvm_text(&doc, 0, &mut out);
    Ok(out)
}
