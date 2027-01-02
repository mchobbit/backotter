//! Volume groups that show nothing of themselves in the dump's devices: none
//! of their volumes was active when it was made (a system without LVM's
//! tools, say), or they have none.  The dump has such a group from the
//! metadata on its physical volumes alone.
//!
//! Assemble makes one like any other, but status tells by the nodes of a
//! group's volumes whether it is there.  Without these, `--through` took the
//! stage for one with nothing to do, and close then missed the physical
//! volumes (docs/design/mx.md, "A Debian in a closed LUKS container").  So:
//!
//! - volumes that the dump has no device of are named here, as `VG/LV`
//!   (`unseen_volumes`);
//! - a group with no volume shows by its physical volumes (`BareGroup`).
//!
//! And the groups that LVM won't make or activate after the wipe are refused
//! before it (`refuse_groups`), and the dump warns of them (`dump_warnings`).

use super::codes::{Problem, ProblemCode};
use super::commands::Builder;
use super::layout::{FORMATS, Layout};
use super::leftvg::{Wont, pvs_of, wont_make};
use super::rawvol::mapper_name;
use super::{Stage, unbacked};
use crate::json::{Obj, Value};
use crate::report::human;
use crate::sys::{Sys, safe_lvm_name};
use std::collections::BTreeSet;

/// A volume group that has no volume, as assemble makes it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BareGroup {
    pub(crate) name: String,
    /// Its physical volumes: the node of each here, and its LVM ID.
    pvs: Vec<(String, String)>,
}

impl BareGroup {
    /// Whether the group is on its physical volumes: each has its label, and
    /// one of them names the group.  (A pvcreate alone writes the labels.)
    pub(crate) fn is_made(&self, sys: &Sys) -> bool {
        let plain = |id: &str| id.replace('-', "");
        let mut is_named = false;
        for (node, id) in &self.pvs {
            let found = sys.open_dev(node).map(|dev| crate::probe::probe_all(&dev));
            let mut found = found.into_iter().flatten();
            let is_it = |uuid: &String| plain(uuid) == plain(id);
            let Some(pv) =
                found.find(|c| c.kind == "LVM2_member" && c.uuid.as_ref().is_some_and(is_it))
            else {
                return false;
            };
            let details = Value::Obj(pv.details.0);
            is_named |= details.get_str("vg_name") == Some(&self.name);
        }
        is_named
    }
}

/// The volumes of the group VG that have a node of their own name once the
/// group is active: none that LVM hides, and no cache or VDO pool, which LVM
/// shows and gives no such node.
pub(crate) fn volumes_with_node(vg: &Value) -> impl Iterator<Item = &str> {
    let volumes = vg.arr_at(&["logical_volumes"]).iter();
    let shown = volumes.filter(|lv| {
        let mut status = lv.arr_at(&["status"]).iter();
        lv.get("status").is_none() || status.any(|x| x.as_str() == Some("VISIBLE"))
    });
    let is_pool = |lv: &Value| {
        let kind = lv.str_at(&["segments", "0", "type"]);
        matches!(kind, Some("cache-pool" | "vdo-pool"))
    };
    shown
        .filter(move |lv| !is_pool(lv))
        .filter_map(|lv| lv.get_str("name"))
}

impl Builder<'_> {
    /// The volumes of VG that assemble makes, each as `VG/LV` with its node,
    /// where the dump has a device of none of them; SEEN: the group's devices
    /// there.  Not a thin snapshot, which the restore stage makes.  Of a thin
    /// pool with no other thin volume the pool, which has a node then.
    ///
    /// None where the group has no volume: it is put with `bare_groups`.
    pub(crate) fn unseen_volumes(
        &mut self,
        vg: &Value,
        seen: &[(String, String)],
    ) -> Vec<(String, String)> {
        let name = vg.get_str("name").unwrap_or_default();
        // (`vg` refuses a group that has no thin pools load can make.)
        let Ok(thin) = self.thin(vg) else {
            return Vec::new();
        };
        let is_snapshot = |lv: &str| {
            let mut thins = thin.pools.iter().flat_map(|p| &p.thins);
            thins.any(|l| l.name == lv && l.origin.is_some())
        };
        let by_another_stage = |(src, _): &(String, String)| {
            let device = self.layout.device(src);
            let lv = device.and_then(|d| d.str_at(&["dm", "lv"]));
            lv.is_some_and(is_snapshot)
        };
        if !seen.iter().all(by_another_stage) {
            return Vec::new();
        }

        let is_kept = |lv: &&str| !thin.dropped.iter().any(|x| x == lv);
        let mut names: Vec<&str> = volumes_with_node(vg).filter(is_kept).collect();
        for pool in &thin.pools {
            let before = names.len();
            let own = pool.thins.iter().filter(|l| l.origin.is_none());
            names.extend(own.map(|l| l.name.as_str()));
            if names.len() == before {
                names.push(&pool.name);
            }
        }
        // (`vg` refuses a name that LVM doesn't take.)
        if !safe_lvm_name(name) || !names.iter().all(|lv| safe_lvm_name(lv)) {
            return Vec::new();
        }
        if names.is_empty() && seen.is_empty() {
            self.bare_group(vg, name);
        }
        let node = |lv: &str| format!("/dev/mapper/{}", mapper_name(name, lv));
        let names = names.into_iter();
        names.map(|lv| (format!("{name}/{lv}"), node(lv))).collect()
    }

    fn bare_group(&mut self, vg: &Value, name: &str) {
        let pvs = vg.arr_at(&["physical_volumes"]).iter();
        let pvs = pvs.map(|pv| {
            let on = pv.get_str("device").unwrap_or_default();
            let id = pv.get_str("id").unwrap_or_default();
            (self.names.node(on), id.to_string())
        });
        let pvs = pvs.collect();
        self.bare_groups.push(BareGroup {
            name: name.to_string(),
            pvs,
        });
    }
}

// The groups that LVM won't make or activate (`leftvg::wont_make`).

/// The volume groups of one name that load refuses the layout for.
pub(crate) struct Refusal<'a> {
    name: &'a str,
    /// They: one, or those of the same name.
    groups: Vec<&'a Value>,
    why: Wont,
}

/// Those of LAYOUT that LVM won't make or activate, each name once.  BYTES: the
/// size of a source device, if known.
///
/// Load refuses a layout by this, and the dump warns by it: whatever is added
/// here, both say.
pub(crate) fn refusals(layout: &Layout, bytes: impl Fn(&str) -> Option<u64>) -> Vec<Refusal<'_>> {
    let all: Vec<&Value> = layout.own_vgs().collect();
    let mut out: Vec<Refusal<'_>> = Vec::new();
    for vg in &all {
        let Some(name) = vg.get_str("name") else {
            continue;
        };
        if out.iter().any(|r| r.name == name) {
            continue;
        }
        let same = all.iter().filter(|g| g.get_str("name") == Some(name));
        let groups: Vec<&Value> = same.copied().collect();
        if let Some(why) = wont_make(vg, groups.len(), &bytes) {
            out.push(Refusal { name, groups, why });
        }
    }
    out
}

impl Refusal<'_> {
    /// What is wrong.
    fn says(&self) -> String {
        let name = self.name;
        match &self.why {
            Wont::SameName => {
                let called = self.groups.iter().map(|g| {
                    let id = g.get_str("id").unwrap_or("unknown");
                    format!("UUID {id} on {}", pvs_of(g).join(", "))
                });
                let called: Vec<String> = called.collect();
                format!(
                    "the source has {} volume groups named {name} ({}), and LVM won't make one while another of its name is active",
                    self.groups.len(),
                    called.join("; ")
                )
            }
            Wont::Exported => format!(
                "volume group {name} was exported (vgexport) when the dump was made, and LVM activates no volume of such a group"
            ),
            Wont::PastTheEnd { on, end, has } => format!(
                "volume group {name}: its physical volume on {on} takes {} ({end} bytes), and {on} has {} ({has} bytes), so LVM won't make it again",
                human(*end),
                human(*has)
            ),
        }
    }

    /// What to do about it on the source.
    fn todo(&self) -> String {
        let name = self.name;
        match &self.why {
            Wont::SameName => "on the source, rename one of them (vgrename UUID NEWNAME), not the one that the system starts from".to_string(),
            Wont::Exported => format!(
                "import it on the source (vgimport {name}, then vgchange --activate y {name})"
            ),
            Wont::PastTheEnd { on, .. } => format!(
                "on the source, make the physical volume fit (pvresize) or {on} bigger"
            ),
        }
    }

    /// Where its physical volume is bigger than the device, the targets that give it the
    /// room, as the end of a sentence: nobody needs the source for that.  None where no
    /// flag makes that device bigger.
    fn room(&self, layout: &Layout) -> Option<String> {
        let Wont::PastTheEnd { on, end, has } = &self.why else {
            return None;
        };
        let (end, size) = (*end, human(*end));
        if layout.disks.iter().any(|d| d.name == *on) {
            return Some(format!(
                "; or restore to a disk of at least {size} ({end} bytes) in place of {on}"
            ));
        }
        // (A LUKS container takes all of its partition.)
        let device = layout.device(on)?;
        let is_luks = device.str_at(&["dm", "target"]) == Some("crypt");
        let part = match layout.slaves(on).as_slice() {
            [part] if is_luks => part.clone(),
            _ => on.clone(),
        };
        let is_there = |p: &super::layout::Part| p.name == part;
        let disk = layout.disks.iter().find(|d| d.parts.iter().any(is_there))?;
        // (A table's entries begin at whole MiBs, so a little more than it takes.)
        let bytes = layout.device(&disk.name)?.get_u64("size_bytes")?;
        let bigger = bytes.checked_add(end - has)?.checked_add(16 << 20)?;
        let fitted = super::fit::verdict(&layout.v, &disk.name, "a bigger disk", bigger);
        let grown = fitted.grow.filter(|g| g.possible)?.to_bytes?;
        let grows = grown.checked_sub(fitted.old_bytes?)? >= end - has;
        let disk = &disk.name;
        (grows && fitted.partition == Some(part)).then(|| {
            format!("; or restore to a bigger disk, and give load --fit {disk}=fill, so that {on} gets at least {size} ({end} bytes)")
        })
    }

    /// Its `why` in --json (holt-json.md, "Plan problems", `unsupported`).
    fn code(&self) -> &'static str {
        match self.why {
            Wont::SameName => "same_name",
            Wont::Exported => "exported",
            Wont::PastTheEnd { .. } => "pv_too_big",
        }
    }

    /// The ways to restore LAYOUT without them, as the end of a sentence; and
    /// the option for it that bko-rescue and the stick offer, if one does.
    fn ways(&self, layout: &Layout) -> (String, Option<&'static str>) {
        let disks = without_disks(layout, &self.groups);
        let vgs = layout.ways_without_vgs(&self.groups);
        let option = match &disks {
            Some(_) => Some("--leave-out-disk"),
            None => vgs.any().then_some("--leave-out-vg"),
        };
        (disks.unwrap_or_default() + &vgs.text(), option)
    }
}

/// The dump's warning of each group that load refuses LAYOUT for, and the
/// option that answers it.
pub(crate) fn dump_warnings(layout: &Layout) -> Vec<(String, Option<&'static str>)> {
    let bytes = |on: &str| layout.device(on)?.get_u64("size_bytes");
    let all = refusals(layout, bytes).into_iter();
    all.map(|r| {
        let unless = match &r.why {
            Wont::PastTheEnd { on, .. } => {
                format!(", unless {on} gets that much room where it is restored")
            }
            Wont::SameName | Wont::Exported => String::new(),
        };
        let (ways, option) = r.ways(layout);
        let text = format!(
            "{}: bko-holt load refuses this layout{unless}; {}, then dump and back up again{ways}",
            r.says(),
            r.todo()
        );
        (text, option)
    })
    .collect()
}

/// The names of the groups that `dump_warnings` warns of, of a dump that so far
/// has STORAGE.
pub(crate) fn names_refused(storage: Value) -> BTreeSet<String> {
    // (A layout has a system; which one it is changes nothing here.)
    let os = Obj::new().set("id", "debian").set("version_id", "13");
    let v = Obj::new()
        .set("format", FORMATS[0])
        .set("schema", crate::report::SCHEMA)
        .set("os", os.build())
        .set("storage", storage)
        .build();
    let Ok(layout) = Layout::from_json(v) else {
        return BTreeSet::new();
    };
    let bytes = |on: &str| layout.device(on)?.get_u64("size_bytes");
    let all = refusals(&layout, bytes).into_iter();
    all.map(|r| r.name.to_string()).collect()
}

/// The way to restore LAYOUT without the disks of GROUPS, where there is one,
/// as the end of a sentence.  (Of a system whose backup is its own tree alone:
/// `way_without`.)
fn without_disks(layout: &Layout, groups: &[&Value]) -> Option<String> {
    let on: Vec<&str> = groups.iter().flat_map(|g| pvs_of(g)).collect();
    let is_under = |disk: &str| {
        on.iter()
            .any(|dev| layout.on_disks(dev, &[disk.to_string()], 0))
    };
    let disks = layout.disks.iter().filter(|d| is_under(&d.name));
    let mut ways = disks.filter_map(|d| unbacked::way_without(layout, &d.name)?.ok());
    let with = ways.next()?;
    let flags = with.join(" --leave-out-disk ");
    Some(format!(
        "; or give load --leave-out-disk {flags} to restore without {}",
        with.join(" and ")
    ))
}

impl Builder<'_> {
    /// The plan's problem for each volume group that LVM won't make or
    /// activate, where this run would make it: the restore would stop there
    /// with the disks wiped.
    pub(crate) fn refuse_groups(&mut self) {
        // DECISION(group-lvm-refuses): refused before anything is written.
        // Alternative: a warning, and a restore that fails.  2027-01-01.
        let makes = |s: &Stage| matches!(s, Stage::Plan | Stage::Partition | Stage::Assemble);
        if !self.opts.stages().iter().any(makes) {
            return;
        }
        let layout = self.layout;
        for r in refusals(layout, |on| self.most_bytes(on)) {
            let text = format!(
                "{}: the restore would stop there with the disks wiped; {}, then dump and back up again{}{}",
                r.says(),
                r.todo(),
                r.room(layout).unwrap_or_default(),
                r.ways(layout).0
            );
            self.refused_groups.insert(r.name.to_string());
            let p = Problem::new(ProblemCode::Unsupported, text)
                .with("vg", r.name)
                .with("why", r.code())
                .with("says", r.says());
            self.coded(layout.ways_without_vgs(&r.groups).fields(p));
        }
    }

    /// The size of the source device ON, here or on the source, whichever is
    /// more.  (Where only here it is too small for its physical volume, the
    /// target is, which is said of the disk.)
    pub(crate) fn most_bytes(&self, on: &str) -> Option<u64> {
        let source = self.layout.device(on)?.get_u64("size_bytes")?;
        Some(source.max(self.bytes_here(on, 0)?))
    }
}
