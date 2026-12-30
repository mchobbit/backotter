//! What a plan calls things: the fields of the dump's JSON, the device nodes
//! of the target's disks and what is made on them, and the source disks
//! under a device.

use super::Builder;
use super::cmd::Cmd;
use super::vdevs::vdev_words;
use crate::json::Value;
use crate::load::layout::{Disk, Layout};
use crate::load::target::Mapping;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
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
    match crate::other::Family::of_layout(&layout.v) {
        Some(fam) => crate::other::load::part_node(fam, d, t, n),
        None => part_path(t, n),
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

    pub(crate) fn dev(&self, src: &str) -> Option<String> {
        if let Some(p) = self.made.get(src) {
            return Some(p.clone());
        }
        for d in &self.layout.disks {
            let Some(t) = self.mapping.target_of(&d.name) else {
                continue;
            };
            if d.name == src {
                // illumos names a pool's whole-disk vdev by the disk; ZFS
                // is on its slice, which the restored table has.
                if crate::other::Family::of_layout(&self.layout.v)
                    == Some(crate::other::Family::Illumos)
                {
                    if let Some(p) = d.parts.iter().find(|p| {
                        p.content.get("type").and_then(Value::as_str) == Some("zfs_member")
                    }) {
                        return Some(part_node(self.layout, d, t, p.number));
                    }
                    return Some(format!("/dev/dsk/{t}"));
                }
                return Some(format!("/dev/{t}"));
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

    /// A source device by a path as the source knew it: /dev/vda3, or a
    /// /dev/disk/by-* link the dump recorded.
    pub(crate) fn src_of_path(&self, path: &str) -> Option<String> {
        let tail = path.strip_prefix("/dev/").unwrap_or(path);
        if self.layout.device(tail).is_some() {
            return Some(tail.to_string());
        }
        if let Some(n) = tail.strip_prefix("mapper/") {
            for d in self.layout.arr(&["storage", "dm_devices"]) {
                if d.at(&["dm", "dm_name"]).and_then(Value::as_str) == Some(n) {
                    return s(d, "name");
                }
            }
        }
        for sect in ["disks", "md_arrays", "dm_devices"] {
            for d in self.layout.arr(&["storage", sect]) {
                let mut all = vec![d];
                all.extend(
                    d.get("partitions")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten(),
                );
                for x in all {
                    if x.get("links")
                        .and_then(Value::as_array)
                        .is_some_and(|l| l.iter().any(|v| v.as_str() == Some(path)))
                    {
                        return s(x, "name");
                    }
                }
            }
        }
        if crate::other::Family::of_layout(&self.layout.v) == Some(crate::other::Family::FreeBsd) {
            return crate::other::freebsd::layout_dev(self.layout, tail);
        }
        None
    }
}

impl Builder<'_> {
    /// A step that names a source device with no node here (`Names::node`)
    /// must never run.  What makes one says why itself; this is for what
    /// doesn't, so only where nothing else refuses the plan.  (A name asked
    /// for before what makes it was planned, a GELI provider's, is in none
    /// of the STAGES.)  Returns those devices.
    pub(super) fn nowhere_problem(&mut self, stages: &[&Vec<Cmd>]) -> Vec<String> {
        let mut at = self.names.nowhere.take();
        at.retain(|src| {
            let named = format!("<{src}>");
            let mut all = stages.iter().flat_map(|s| s.iter());
            all.any(|c| {
                let mut words = c.argv.iter().chain(&c.stdin);
                words.any(|w| w.contains(&named))
            })
        });
        let nowhere: Vec<String> = at.iter().cloned().collect();
        if at.is_empty() || !self.problems.is_empty() {
            return nowhere;
        }
        let what = |d: &String| {
            if d.is_empty() {
                "a device the dump doesn't name".to_string()
            } else {
                d.clone()
            }
        };
        let at: Vec<String> = at.iter().map(what).collect();
        self.problems.push(format!(
            "{}: steps of this plan need it, and it has no device here (a disk that isn't mapped, or that the dump lacks), so they would fail with the disks wiped: map every disk of the layout, or dump and back up again with all of them attached",
            at.join(", ")
        ));
        nowhere
    }

    /// Beside the refusal of source device SRC, which nothing makes: why,
    /// where it's an LV whose volume group the dump lacks and LVM metadata
    /// couldn't be read.  Every such PV is named, once a plan: the group can
    /// have been on several.
    pub(super) fn unread_vg_problem(&mut self, src: &str) {
        let vgs = self.layout.arr(&["storage", "lvm", "volume_groups"]);
        let Some(vg) = self
            .layout
            .device(src)
            .filter(|d| d.str_at(&["dm", "target"]) == Some("lvm"))
            .and_then(|d| d.str_at(&["dm", "vg"]))
            .filter(|vg| !vgs.iter().any(|g| g.str_at(&["name"]) == Some(*vg)))
        else {
            return;
        };
        let pvs: Vec<String> =
            crate::probe::lvm::unread_pvs(crate::load::layout::all_devices(&self.layout.v), vgs)
                .into_iter()
                .map(|(d, why)| {
                    let n = d.str_at(&["name"]).unwrap_or_default();
                    format!("{} ({why})", crate::load::unrecognised::called(d, n))
                })
                .collect();
        if pvs.is_empty() {
            return;
        }
        let p = format!(
            "volume group {vg} isn't in this layout: the dump couldn't read the LVM metadata on {}; if the source still runs, dump it and back up again with this version of bko-holt; if not, make the group by hand (its description may be in the backup's /etc/lvm/backup) and restore the files into it",
            pvs.join(", ")
        );
        self.problem_once(p);
    }

    /// The source disks source device SRC sits on: the disk itself, the
    /// disk of one of its partitions (a BSD label's too), what assemble
    /// made it on (under), else its slaves' (md members, device-mapper).
    /// Exact names, never a prefix.
    pub(crate) fn disks_under(&self, src: &str) -> Vec<String> {
        fn walk(b: &Builder<'_>, src: &str, depth: usize, out: &mut Vec<String>) {
            let mut add = |d: &str| {
                if !out.iter().any(|x| x == d) {
                    out.push(d.to_string());
                }
            };
            if let Some(ds) = b.under.get(src) {
                ds.iter().for_each(|d| add(d));
                return;
            }
            if let Some(d) = b.layout.disks.iter().find(|d| {
                d.name == src
                    || d.parts.iter().any(|p| p.name == src)
                    || crate::other::load::label_node(b.layout, d, "", src).is_some()
            }) {
                add(&d.name);
                return;
            }
            if depth < 8 {
                for s in b.layout.slaves(src) {
                    walk(b, &s, depth + 1, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(self, src, 0, &mut out);
        out
    }

    /// The source disks the vdevs of the layout's pool POOL sit on.
    pub(crate) fn pool_disks(&self, pool: &str) -> Vec<String> {
        let pools = self
            .layout
            .arr(&["storage", "zfs", "tools", "imported_pools"]);
        let Some(p) = pools.iter().find(|p| s(p, "name").as_deref() == Some(pool)) else {
            return Vec::new();
        };
        let (mut words, mut leaves, mut probs) = (vec![], vec![], vec![]);
        vdev_words(
            &self.names,
            p.at(&["vdevs", "vdevs"])
                .and_then(|v| v.as_object())
                .and_then(|o| o.first())
                .and_then(|(_, root)| root.get("vdevs"))
                .unwrap_or(&Value::Null),
            "",
            &mut words,
            &mut leaves,
            &mut probs,
            &mut vec![],
        );
        let mut out: Vec<String> = Vec::new();
        for l in leaves {
            for d in self.disks_under(&l) {
                if !out.contains(&d) {
                    out.push(d);
                }
            }
        }
        out
    }
}
