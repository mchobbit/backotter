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
//! before it (`refuse_groups`).

use super::codes::{Problem, ProblemCode};
use super::commands::Builder;
use super::rawvol::mapper_name;
use super::{Stage, unbacked};
use crate::json::Value;
use crate::report::human;
use crate::sys::{Sys, safe_lvm_name};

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
fn volumes_with_node(vg: &Value) -> impl Iterator<Item = &str> {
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

// The groups that LVM won't make or activate.
//
// Tried with LVM 2.03.31, 2027-01-01, by assemble's own commands:
// - a group whose metadata says EXPORTED: vgcfgrestore makes it, and
//   `vgchange --activate y` ends with 5;
// - one with the name of another that has an active volume: vgcfgrestore asks,
//   and with no terminal writes nothing and ends with 5;
// - one with a physical volume whose extents go past the end of its device:
//   `pvcreate --restorefile` ends with 5.  LVM activates the same group on
//   the source, as long as no volume lies there.

/// Whether the group VG is exported.
fn is_exported(vg: &Value) -> bool {
    let mut status = vg.arr_at(&["status"]).iter();
    status.any(|x| x.as_str() == Some("EXPORTED"))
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
        let groups = self.layout.arr(&["storage", "lvm", "volume_groups"]).iter();
        let groups: Vec<&Value> = groups.filter(|g| !self.in_raw_volumes(g)).collect();
        for vg in &groups {
            let Some(name) = vg.get_str("name") else {
                continue;
            };
            let same = groups.iter().filter(|g| g.get_str("name") == Some(name));
            let same: Vec<&Value> = same.copied().collect();
            let why = if same.len() > 1 {
                if self.refused_groups.contains(name) {
                    continue;
                }
                Some(namesakes(name, &same))
            } else if is_exported(vg) {
                Some(format!(
                    "volume group {name} was exported (vgexport) when the dump was made, and LVM activates no volume of such a group: the restore would stop there with the disks wiped; import it on the source (vgimport {name}, then vgchange --activate y {name}), then dump and back up again"
                ))
            } else {
                self.past_the_end(vg, name)
            };
            let Some(why) = why else { continue };
            let without = self.without_groups(&same);
            self.refused_groups.insert(name.to_string());
            self.coded(
                Problem::new(ProblemCode::Unsupported, format!("{why}{without}")).with("vg", name),
            );
        }
    }

    /// Why pvcreate would refuse a physical volume of VG, NAME: its extents
    /// go past the end of its device, here and on the source.  (Only here:
    /// the target is too small, which is said of the disk.)
    fn past_the_end(&self, vg: &Value, name: &str) -> Option<String> {
        let extent = vg.get_u64("extent_size_bytes")?;
        vg.arr_at(&["physical_volumes"]).iter().find_map(|pv| {
            let on = pv.get_str("device")?;
            let extents = pv.get_u64("pe_count")?.checked_mul(extent)?;
            let end = extents.checked_add(pv.get_u64("pe_start_bytes")?)?;
            let source = self.layout.device(on)?.get_u64("size_bytes")?;
            let has = source.max(self.bytes_here(on, 0)?);
            (end > has).then(|| {
                format!(
                    "volume group {name}: its physical volume on {on} takes {} ({end} bytes), and {on} has {} ({has} bytes), so LVM won't make it again: the restore would stop there with the disks wiped; on the source, make the physical volume fit (pvresize) or {on} bigger, then dump and back up again",
                    human(end),
                    human(has)
                )
            })
        })
    }

    /// The other way, where there is one: to restore without the disks of
    /// GROUPS, within a sentence.  (Of a system whose backup is its own tree
    /// alone: `way_without`.)
    fn without_groups(&self, groups: &[&Value]) -> String {
        let pvs = groups.iter().flat_map(|g| g.arr_at(&["physical_volumes"]));
        let on = pvs.filter_map(|pv| pv.get_str("device"));
        for disk in on.flat_map(|dev| self.disks_under(dev)) {
            if let Some(Ok(with)) = unbacked::way_without(self.layout, &disk) {
                let flags = with.join(" --leave-out-disk ");
                return format!(
                    "; or give load --leave-out-disk {flags} to restore without {}",
                    with.join(" and ")
                );
            }
        }
        String::new()
    }
}

/// Why LVM won't make both of SAME, the groups of the name NAME.
fn namesakes(name: &str, same: &[&Value]) -> String {
    let called = same.iter().map(|g| {
        let pvs = g.arr_at(&["physical_volumes"]).iter();
        let on: Vec<&str> = pvs.filter_map(|pv| pv.get_str("device")).collect();
        let id = g.get_str("id").unwrap_or("unknown");
        format!("UUID {id} on {}", on.join(", "))
    });
    let called: Vec<String> = called.collect();
    format!(
        "the source has {} volume groups named {name} ({}), and LVM won't make one while another of its name is active: the restore would stop there with the disks wiped; on the source, give the one that the system doesn't start from another name (vgrename UUID NEWNAME), then dump and back up again",
        same.len(),
        called.join("; ")
    )
}
