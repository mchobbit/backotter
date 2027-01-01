//! What a plan calls things: the fields of the dump's JSON, the device nodes
//! of the target's disks and what is made on them, and the source disks
//! under a device.

use super::Builder;
use super::cmd::Cmd;
use super::vdevs::vdev_words;
use crate::json::Value;
use crate::load::layout::{Disk, Layout};
use crate::load::target::Mapping;
use crate::other::Family;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

/// The text at K in V.
pub(super) fn s(v: &Value, k: &str) -> Option<String> {
    v.get_str(k).map(str::to_string)
}

/// K's number in V as load reads a dump's numbers: `Value::get_u64_lenient`
/// (a number, decimal text as LUKS2 keeps its offsets and sizes, or "0x"
/// and hex digits; `RustAudit1` H7-09).
pub(in crate::load) fn num(v: &Value, k: &str) -> Option<u64> {
    v.get_u64_lenient(k)
}

/// The device node of partition `n` of disk `disk` (a kernel name).
pub fn part_path(disk: &str, n: u32) -> String {
    if disk.ends_with(|c: char| c.is_ascii_digit()) {
        format!("/dev/{disk}p{n}")
    } else {
        format!("/dev/{disk}{n}")
    }
}

/// The node of partition `n` of target disk `t`, for source disk `d`: the
/// Linux kernel's name, or on another system its own (`crate::other`).
pub fn part_node(layout: &Layout, d: &Disk, t: &str, n: u32) -> String {
    match Family::of_layout(&layout.v) {
        Some(fam) => crate::other::load::part_node(fam, d, t, n),
        None => part_path(t, n),
    }
}

/// Adds DISK to DISKS, unless it's there.
fn add_new(disks: &mut Vec<String>, disk: &str) {
    if !disks.iter().any(|d| d == disk) {
        disks.push(disk.to_string());
    }
}

/// Source device names to the device nodes they'll have here.
pub(crate) struct Names<'a> {
    pub(crate) layout: &'a Layout,
    pub(crate) mapping: &'a Mapping,
    pub(crate) made: BTreeMap<String, String>,
    /// The source devices `node` had none for.
    pub(crate) nowhere: RefCell<BTreeSet<String>>,
}

impl Names<'_> {
    /// SRC's device node here, for a command to name.  Where it has none,
    /// `<SRC>`, and the plan is refused (`Builder::nowhere_problem`): such a
    /// command fails, or names something else, once the disks are wiped.
    pub(crate) fn node(&self, src: &str) -> String {
        self.dev(src).unwrap_or_else(|| {
            self.nowhere.borrow_mut().insert(src.to_string());
            format!("<{src}>")
        })
    }

    /// SRC's device node here, if it has one.
    pub(crate) fn dev(&self, src: &str) -> Option<String> {
        // autorewritten
        if let Some(p) = self.made.get(src) {
            return Some(p.clone());
        }
        let targets = self
            .layout
            .disks
            .iter()
            .filter_map(|d| Some((d, self.mapping.target_of(&d.name)?)));
        for (d, t) in targets {
            if d.name == src {
                return Some(self.whole_disk(d, t));
            }
            if let Some(n) = crate::other::load::label_node(self.layout, d, t, src) {
                return Some(n);
            }
            if let Some(p) = d.parts.iter().find(|p| p.name == src) {
                return Some(part_node(self.layout, d, t, p.number));
            }
        }
        None
    }

    /// The node of target disk T, for the whole of source disk D.  illumos
    /// names a pool's whole-disk vdev by the disk; ZFS is on its slice, which
    /// the restored table has.
    fn whole_disk(&self, d: &Disk, t: &str) -> String {
        // autorewritten
        if Family::of_layout(&self.layout.v) != Some(Family::Illumos) {
            return format!("/dev/{t}");
        }
        let zfs = d
            .parts
            .iter()
            .find(|p| p.content.get_str("type") == Some("zfs_member"));
        match zfs {
            Some(p) => part_node(self.layout, d, t, p.number),
            None => format!("/dev/dsk/{t}"),
        }
    }

    /// A source device by a path as the source knew it: /dev/vda3, or a
    /// /dev/disk/by-* link the dump recorded.
    pub(crate) fn src_of_path(&self, path: &str) -> Option<String> {
        // autorewritten
        let tail = path.strip_prefix("/dev/").unwrap_or(path);
        if self.layout.device(tail).is_some() {
            return Some(tail.to_string());
        }
        if let Some(d) = self.mapped(tail).or_else(|| self.linked(path)) {
            return s(d, "name");
        }
        if Family::of_layout(&self.layout.v) == Some(Family::FreeBsd) {
            return crate::other::freebsd::layout_dev(self.layout, tail);
        }
        None
    }

    /// The device-mapper device that TAIL, mapper/NAME, names.
    fn mapped(&self, tail: &str) -> Option<&Value> {
        let name = tail.strip_prefix("mapper/")?;
        self.layout
            .arr(&["storage", "dm_devices"])
            .iter()
            .find(|d| d.str_at(&["dm", "dm_name"]) == Some(name))
    }

    /// The device, or partition of one, with the udev link PATH.
    fn linked(&self, path: &str) -> Option<&Value> {
        // autorewritten
        let links_to = |d: &&Value| {
            d.get_arr("links")
                .is_some_and(|l| l.iter().any(|v| v.as_str() == Some(path)))
        };
        ["disks", "md_arrays", "dm_devices"]
            .into_iter()
            .flat_map(|section| self.layout.arr(&["storage", section]))
            .flat_map(|d| std::iter::once(d).chain(d.get_arr("partitions").into_iter().flatten()))
            .find(links_to)
    }
}

impl Builder<'_> {
    /// A step that names a source device with no node here (`Names::node`)
    /// must never run.  What makes one says why itself; this is for what
    /// doesn't, so only where nothing else refuses the plan.  Returns those
    /// devices.
    pub(super) fn nowhere_problem(&mut self, stages: &[&Vec<Cmd>]) -> Vec<String> {
        // autorewritten
        // A name asked for before what makes it was planned, a GELI
        // provider's, is in none of the STAGES.
        let in_a_step = |src: &String| {
            let named = format!("<{src}>");
            stages
                .iter()
                .flat_map(|s| s.iter())
                .flat_map(|c| c.argv.iter().chain(&c.stdin))
                .any(|w| w.contains(&named))
        };
        let nowhere: Vec<String> = self
            .names
            .nowhere
            .take()
            .into_iter()
            .filter(in_a_step)
            .collect();
        if nowhere.is_empty() || !self.problems.is_empty() {
            return nowhere;
        }
        let called: Vec<&str> = nowhere
            .iter()
            .map(|d| match d.as_str() {
                "" => "a device the dump doesn't name",
                d => d,
            })
            .collect();
        self.problems.push(format!(
            "{}: steps of this plan need it, and it has no device here (a disk that isn't mapped, or that the dump lacks), so they would fail with the disks wiped: map every disk of the layout, or dump and back up again with all of them attached",
            called.join(", ")
        ));
        nowhere
    }

    /// Beside the refusal of source device SRC, which nothing makes: why,
    /// where it's an LV whose volume group the dump lacks and LVM metadata
    /// couldn't be read.  Every such PV is named, once a plan: the group can
    /// have been on several.
    pub(super) fn unread_vg_problem(&mut self, src: &str) {
        // autorewritten
        let Some(vg) = self.vg_not_dumped(src) else {
            return;
        };
        let pvs = self.unread_pvs();
        if pvs.is_empty() {
            return;
        }
        let p = format!(
            "volume group {vg} isn't in this layout: the dump couldn't read the LVM metadata on {}; if the source still runs, dump it and back up again with this version of bko-holt; if not, make the group by hand (its description may be in the backup's /etc/lvm/backup) and restore the files into it",
            pvs.join(", ")
        );
        self.problem_once(p);
    }

    /// The volume group of source device SRC, an LV, where the dump lacks it.
    fn vg_not_dumped(&self, src: &str) -> Option<&str> {
        let lv = self
            .layout
            .device(src)
            .filter(|d| d.str_at(&["dm", "target"]) == Some("lvm"))?;
        let vg = lv.str_at(&["dm", "vg"])?;
        let dumped = |g: &Value| g.get_str("name") == Some(vg);
        (!self.volume_groups().iter().any(dumped)).then_some(vg)
    }

    /// The PVs whose LVM metadata the dump couldn't read, each with why.
    fn unread_pvs(&self) -> Vec<String> {
        let devices = crate::load::layout::all_devices(&self.layout.v);
        crate::probe::lvm::unread_pvs(devices, self.volume_groups())
            .into_iter()
            .map(|(d, why)| {
                let name = d.get_str("name").unwrap_or_default();
                format!("{} ({why})", crate::load::unrecognised::called(d, name))
            })
            .collect()
    }

    fn volume_groups(&self) -> &[Value] {
        self.layout.arr(&["storage", "lvm", "volume_groups"])
    }

    /// The source disks source device SRC sits on: the disk itself, the
    /// disk of one of its partitions (a BSD label's too), what assemble
    /// made it on (under), else its slaves' (md members, device-mapper).
    /// Exact names, never a prefix.
    pub(crate) fn disks_under(&self, src: &str) -> Vec<String> {
        let mut out = Vec::new();
        self.walk_down(src, 0, &mut out);
        out
    }

    /// Adds the disks under SRC, DEPTH devices down already, to OUT.
    fn walk_down(&self, src: &str, depth: usize, out: &mut Vec<String>) {
        // autorewritten
        if let Some(disks) = self.under.get(src) {
            for disk in disks {
                add_new(out, disk);
            }
        } else if let Some(d) = self.layout.disks.iter().find(|d| {
            d.name == src
                || d.parts.iter().any(|p| p.name == src)
                || crate::other::load::label_node(self.layout, d, "", src).is_some()
        }) {
            add_new(out, &d.name);
        } else if depth < 8 {
            for s in self.layout.slaves(src) {
                self.walk_down(&s, depth + 1, out);
            }
        }
    }

    /// The source disks the vdevs of the layout's pool POOL sit on.
    pub(crate) fn pool_disks(&self, pool: &str) -> Vec<String> {
        // autorewritten
        let pools = self
            .layout
            .arr(&["storage", "zfs", "tools", "imported_pools"]);
        let Some(p) = pools.iter().find(|p| p.get_str("name") == Some(pool)) else {
            return Vec::new();
        };
        let vdevs = p
            .at(&["vdevs", "vdevs"])
            .and_then(Value::as_object)
            .and_then(|o| o.first())
            .and_then(|(_, root)| root.get("vdevs"))
            .unwrap_or(&Value::Null);
        let mut leaves = vec![];
        // Only the leaves count here: what is said of the vdevs is said
        // where the pool is made.
        let (words, problems, aside) = (&mut vec![], &mut vec![], &mut vec![]);
        vdev_words(&self.names, vdevs, "", words, &mut leaves, problems, aside);
        let mut out = Vec::new();
        for disk in leaves.iter().flat_map(|l| self.disks_under(l)) {
            add_new(&mut out, &disk);
        }
        out
    }
}
