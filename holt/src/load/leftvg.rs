//! `--leave-out-vg VG` (the user, 2027-01-01): a volume group that LVM can't
//! make or activate is left out, and everything else restored.
//!
//! Load refuses such a group before anything is written (load/unseen.rs
//! `refuse_groups`), and every other way on needs the source machine.  For
//! whoever no longer has that, this leaves the group out of the layout
//! (`Layout::leave_out_vgs`), in `target::prepare`.  Every stage and `status`
//! build from that one layout, so each treats the group alike: nothing of it
//! is made, and what it was on is made and left blank.
//!
//! What the group held that the system looks for when it starts is not taken
//! out of the restored files: the boot stage gives those lines of /etc/fstab
//! and /etc/crypttab `nofail` (`bko-holt rewrite LAYOUT TARGET --nofail`).  For a
//! disk given to `--leave-out-disk` load only says that the user is to do that.
//! Here it would mean a system that stops at its first start.
//!
//! What is left out is in the new layout's `storage.lvm.left_out`, an object
//! for each group (`of`), for the plan, for close and for the boot stage.

use super::codes::{Note, NoteCode, Problem, ProblemCode};
use super::commands::{Builder, Cmd, own_exe};
use super::layout::Layout;
use super::rawvol::mapper_name;
use super::unbacked::{self, OnTarget};
use super::{Options, unmakeable};
use crate::json::{Obj, Value};
use crate::mounts;
use crate::other::Family;
use crate::report::human;
use std::collections::BTreeSet;

/// Why LVM won't make a volume group again, or activate it.
//
// Tried with LVM 2.03.31, 2027-01-01, by assemble's own commands:
// - a group whose metadata says EXPORTED: vgcfgrestore makes it, and
//   `vgchange --activate y` ends with 5;
// - one with the name of another that has an active volume: vgcfgrestore asks,
//   and with no terminal writes nothing and ends with 5;
// - one with a physical volume whose extents go past the end of its device:
//   `pvcreate --restorefile` ends with 5.  LVM activates the same group on
//   the source, as long as no volume lies there.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Wont {
    SameName,
    Exported,
    /// The physical volume on the device ON takes END bytes, and that HAS
    /// fewer.
    PastTheEnd {
        on: String,
        end: u64,
        has: u64,
    },
}

/// Why LVM won't make the group VG, where SAME groups of its name are to be
/// made, itself among them.  BYTES: the size of a device, if known.
pub(crate) fn wont_make(
    vg: &Value,
    same: usize,
    bytes: impl Fn(&str) -> Option<u64>,
) -> Option<Wont> {
    let mut status = vg.arr_at(&["status"]).iter();
    if same > 1 {
        return Some(Wont::SameName);
    }
    if status.any(|x| x.as_str() == Some("EXPORTED")) {
        return Some(Wont::Exported);
    }
    let extent = vg.get_u64("extent_size_bytes")?;
    vg.arr_at(&["physical_volumes"]).iter().find_map(|pv| {
        let on = pv.get_str("device")?;
        let extents = pv.get_u64("pe_count")?.checked_mul(extent)?;
        let end = extents.checked_add(pv.get_u64("pe_start_bytes")?)?;
        let has = bytes(on)?;
        (end > has).then(|| Wont::PastTheEnd {
            on: on.to_string(),
            end,
            has,
        })
    })
}

/// The devices of the group VG's physical volumes.
pub(crate) fn pvs_of(vg: &Value) -> Vec<&str> {
    let pvs = vg.arr_at(&["physical_volumes"]).iter();
    pvs.filter_map(|pv| pv.get_str("device")).collect()
}

/// What --leave-out-vg left out of LAYOUT, an object for each group:
///
/// - `name`, `id`; `pvs`: the devices that it was on;
/// - `lost`: its volumes (`VG/LV`) that the backup has nothing of, but for swap;
/// - `images`: those that the backup should have an image of, each with its
///   path there;
/// - `gone`: what isn't there after the restore, for close to say;
/// - `lines`: those of the restored system that get `nofail` (`Line`);
/// - `physical_volumes`, `extent_size_bytes`: the dump's, of a group left out
///   as a physical volume is bigger than its device (`left_out_fits`).
pub(crate) fn of(layout: &Layout) -> &[Value] {
    layout.arr(&["storage", "lvm", "left_out"])
}

/// The groups of `of` that are on source device DEV.
pub(crate) fn on_device<'a>(layout: &'a Layout, dev: &str) -> Option<&'a Value> {
    let on = |g: &&Value| strings(g, "pvs").any(|pv| pv == dev);
    of(layout).iter().find(on)
}

/// What close says is missing of each group of `of`.
pub(crate) fn gone(layout: &Layout) -> impl Iterator<Item = String> {
    let all = of(layout).iter();
    all.filter_map(|g| g.get_str("gone").map(str::to_string))
}

/// The texts in V's list KEY.
fn strings<'a>(v: &'a Value, key: &str) -> impl Iterator<Item = &'a str> {
    v.arr_at(&[key]).iter().filter_map(Value::as_str)
}

/// A line of fstab or crypttab that gets `nofail`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Line {
    /// fstab's, by its device and mount point as `mounts::parse_fstab` has
    /// them.
    Fstab { spec: String, file: String },
    /// crypttab's, by its name and device.
    Crypttab { name: String, device: String },
}

impl Line {
    /// Its words after `bko-holt rewrite`'s --nofail.
    fn words(&self) -> [&str; 3] {
        match self {
            Self::Fstab { spec, file } => ["fstab", spec, file],
            Self::Crypttab { name, device } => ["crypttab", name, device],
        }
    }

    /// The line of `words`.
    pub(crate) fn of_words(words: [&str; 3]) -> Option<Self> {
        let [table, first, second] = words;
        let (first, second) = (first.to_string(), second.to_string());
        match table {
            "fstab" => Some(Self::Fstab {
                spec: first,
                file: second,
            }),
            "crypttab" => Some(Self::Crypttab {
                name: first,
                device: second,
            }),
            _ => None,
        }
    }
}

/// What `--leave-out-vg` makes of a layout.
pub(crate) struct LeftOut {
    /// The layout without the groups.
    pub layout: Layout,
    pub notes: Vec<Note>,
    pub problems: Vec<Problem>,
}

/// The groups to leave out, in a layout that still has them.
struct Groups<'a> {
    layout: &'a Layout,
    groups: Vec<&'a Value>,
    /// What they are on.
    pvs: Vec<String>,
}

impl<'a> Groups<'a> {
    fn new(layout: &'a Layout, groups: Vec<&'a Value>) -> Self {
        let pvs = groups.iter().flat_map(|g| pvs_of(g));
        let pvs = pvs.map(str::to_string).collect();
        Self {
            layout,
            groups,
            pvs,
        }
    }

    /// Whether the dump's device DEV is on them: a volume, or what is on one.
    fn has(&self, dev: &str) -> bool {
        if self.pvs.iter().any(|pv| pv == dev) {
            return false;
        }
        // (A volume that the dump has under no device: by its own UUID.)
        let uuid = self.layout.device(dev);
        let uuid = uuid.and_then(|d| d.str_at(&["dm", "dm_uuid"]));
        let is_lv_of = |g: &&Value| {
            let id = g.get_str("id").unwrap_or_default().replace('-', "");
            let of = uuid.and_then(|u| u.strip_prefix("LVM-"));
            !id.is_empty() && of.is_some_and(|u| u.starts_with(&id))
        };
        self.layout.on_disks(dev, &self.pvs, 0) || self.groups.iter().any(is_lv_of)
    }

    /// How many of DEVS are on them: none, some or all.
    fn share<'d>(&self, devs: impl Iterator<Item = &'d str>) -> Share {
        let (mut on, mut off) = (false, false);
        for dev in devs {
            if self.has(dev) {
                on = true;
            } else {
                off = true;
            }
        }
        match (on, off) {
            (false, _) => Share::None,
            (true, true) => Share::Some,
            (true, false) => Share::All,
        }
    }

    /// The volumes with a name of their own, each with its group; no thin
    /// pool, whose volumes are there.
    fn volumes(&self) -> impl Iterator<Item = (&'a Value, &'a str)> {
        let all = self.groups.iter().copied();
        all.flat_map(|g| super::unseen::volumes_with_node(g).map(move |lv| (g, lv)))
            .filter(|(g, lv)| !is_thin_pool(g, lv))
    }

    /// Whether the dump has a device of the volume LV of the group G.
    fn is_seen(&self, g: &Value, lv: &str) -> bool {
        self.device_of(g, lv).is_some()
    }

    fn device_of(&self, g: &Value, lv: &str) -> Option<&'a str> {
        let mut dms = self.layout.arr(&["storage", "dm_devices"]).iter();
        let dm = dms.find(|d| {
            d.str_at(&["dm", "vg"]) == g.get_str("name")
                && d.str_at(&["dm", "lv"]) == Some(lv)
                && d.at(&["dm", "lv_layer"]).is_none_or(Value::is_null)
                && d.get_str("name").is_some_and(|n| self.has(n))
        })?;
        dm.get_str("name")
    }

    /// Whether SPEC (fstab's, crypttab's or the kernel's) names one of their
    /// volumes: and no group that is made has one of that name.
    fn names_volume(&self, spec: &str) -> bool {
        let is = |g: &Value, lv: &str| is_node_of(g, lv, spec);
        let out = |g: &&Value| self.groups.iter().any(|x| std::ptr::eq(*x, *g));
        let mut kept = self.layout.own_vgs().filter(|g| !out(g));
        self.volumes().any(|(g, lv)| is(g, lv))
            && !kept.any(|g| super::unseen::volumes_with_node(g).any(|lv| is(g, lv)))
    }

    /// Whether E, a line of fstab or crypttab, or an entry of another list, is
    /// on them: by the dump's device (DEV), else by its own name for it
    /// (SPEC).
    fn names(&self, e: &Value, dev: &str, spec: &str) -> bool {
        match e.get_str(dev) {
            Some(dev) => self.has(dev),
            None => e.get_str(spec).is_some_and(|s| self.names_volume(s)),
        }
    }

    /// Whether E, a line of fstab or crypttab that the dump has no device for,
    /// may be on them: it has an identifier that no device of the dump has,
    /// and the dump couldn't look into all their volumes.
    fn may_name(&self, e: &Value, spec: &str) -> bool {
        let spec = e.get_str(spec).unwrap_or_default();
        let is_id = ["UUID=", "LABEL=", "/dev/disk/by-"]
            .iter()
            .any(|p| spec.starts_with(p));
        is_id
            && e.get_str("resolves_to").is_none()
            && self.volumes().any(|(g, lv)| !self.is_seen(g, lv))
    }
}

/// Whether the volume LV of the group G is a thin pool.
fn is_thin_pool(g: &Value, lv: &str) -> bool {
    let mut all = g.arr_at(&["logical_volumes"]).iter();
    let its = all.find(|l| l.get_str("name") == Some(lv));
    its.is_some_and(|l| l.str_at(&["segments", "0", "type"]) == Some("thin-pool"))
}

/// See `Groups::share`.
#[derive(Clone, Copy, PartialEq)]
enum Share {
    None,
    Some,
    All,
}

/// Whether NODE is the volume LV's of the group G.
fn is_node_of(g: &Value, lv: &str, node: &str) -> bool {
    let vg = g.get_str("name").unwrap_or_default();
    node == format!("/dev/{vg}/{lv}") || node == format!("/dev/mapper/{}", mapper_name(vg, lv))
}

/// Whether an fstab line with OPTIONS lets a system start without it.
fn can_do_without(options: &str) -> bool {
    let mut all = options.split(',');
    all.any(|o| matches!(o, "nofail" | "noauto" | "x-systemd.automount"))
}

/// What fstab's line E is for, in words.
fn line_for(e: &Value) -> String {
    if e.get_str("type") == Some("swap") {
        return "swap".to_string();
    }
    e.get_str("file").unwrap_or_default().to_string()
}

/// "a", "a and b", "a, b and c".
fn and(all: &[String]) -> String {
    match all {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// ALL with each text once, in its order.
fn once(all: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for x in all {
        if !out.contains(&x) {
            out.push(x);
        }
    }
    out
}

/// The path of an entry of fstab, the mounts or the backup's sources.
fn path_at<'a>(e: &'a Value, key: &str) -> Option<&'a str> {
    e.get_str(key).filter(|p| p.starts_with('/'))
}

/// A text about the group, for a person who knows it by name: with its UUID.
fn called(g: &Value) -> String {
    format!(
        "volume group {} (UUID {}, on {})",
        g.get_str("name").unwrap_or_default(),
        g.get_str("id").unwrap_or("unknown"),
        pvs_of(g).join(", ")
    )
}

impl Groups<'_> {
    fn list(&self, name: &str) -> &[Value] {
        self.layout.arr(&["storage", name])
    }

    /// Where something of them was mounted, or is by fstab, each path once.
    fn paths(&self) -> Vec<String> {
        let of = |list: &str, [dev, spec, at]: [&str; 3]| -> Vec<String> {
            let on = self.list(list).iter().filter(|e| self.names(e, dev, spec));
            on.filter_map(|e| Some(path_at(e, at)?.to_string()))
                .collect()
        };
        let all = unmakeable::MOUNTS
            .into_iter()
            .map(|(list, fields)| of(list, fields));
        once(all.flatten())
    }

    /// Why the system can't do without them, or can't be restored without
    /// them.
    fn needed(&self) -> Option<String> {
        self.half_on_them()
            .or_else(|| self.holds_the_system())
            .or_else(|| self.on_the_command_line())
            .or_else(|| self.lines_that_stay())
    }

    /// Something that is restored, and that is on them in part.  (What is on
    /// them alone goes with them.)
    fn half_on_them(&self) -> Option<String> {
        let spans = |what: &str, name: &str| {
            format!("{what} {name}, which is restored, is partly on a volume of it")
        };
        for (list, what, name, at, key) in [
            (
                "md_arrays",
                "the md array",
                "name",
                &["md", "members"][..],
                Some("device"),
            ),
            ("dm_devices", "the volume", "name", &["slaves"], None),
            ("btrfs", "the btrfs filesystem", "uuid", &["devices"], None),
        ] {
            for x in self.list(list) {
                let devs = x.arr_at(at).iter();
                let devs = devs.filter_map(|d| key.map_or(d.as_str(), |k| d.get_str(k)));
                if self.share(devs) == Share::Some {
                    return Some(spans(what, x.get_str(name).unwrap_or_default()));
                }
            }
        }
        for g in self.layout.arr(&["storage", "lvm", "volume_groups"]) {
            if self.share(pvs_of(g).into_iter()) == Share::Some {
                return Some(spans(
                    "the volume group",
                    g.get_str("name").unwrap_or_default(),
                ));
            }
        }
        let pools = self
            .layout
            .arr(&["storage", "zfs", "tools", "imported_pools"]);
        for p in pools {
            let (on, _) = super::commands::pool_devices(self.layout, p);
            if on.iter().any(|d| self.has(d)) {
                let name = p.get_str("name").unwrap_or_default();
                return Some(format!("the ZFS pool {name} is on a volume of it"));
            }
        }
        for p in self.layout.arr(&["storage", "zfs", "pools_from_labels"]) {
            if self.share(strings(p, "member_devices")) == Share::Some {
                return Some(spans("the ZFS pool", p.get_str("name").unwrap_or_default()));
            }
        }
        let on = |x: &Value, k: &str| x.get_str(k).is_some_and(|d| self.has(d));
        let mut logs = self.list("xfs_external_logs").iter();
        logs.any(|x| on(x, "log_device") && !on(x, "device"))
            .then(|| "the log of another filesystem is on a volume of it".to_string())
    }

    /// A path of the system's own that is on them, or may be.
    fn holds_the_system(&self) -> Option<String> {
        if let Some(p) = self.paths().iter().find(|p| unmakeable::is_systems(p)) {
            return Some(format!("the system's {p} is on it"));
        }
        for e in self.list("fstab") {
            let path = path_at(e, "file").unwrap_or_default();
            let in_initrd = super::rewrite::in_initrd(e.get_str("options").unwrap_or_default());
            if in_initrd && self.names(e, "resolves_to", "spec") {
                return Some(format!("{path} is on it, which the initramfs mounts"));
            }
            if self.may_name(e, "spec") && unmakeable::is_systems(path) {
                let spec = e.get_str("spec").unwrap_or_default();
                return Some(format!(
                    "the system's {path} may be on it ({spec}, which the dump has on no device)"
                ));
            }
        }
        None
    }

    /// The word of the kernel's command line that has the initramfs wait for
    /// something of them, but for `resume=` (`resumes`).
    fn on_the_command_line(&self) -> Option<String> {
        let word = self.words().into_iter().find(|w| !is_resume(w))?;
        Some(format!(
            "the kernel's command line names it ({word}), so the system would stop at each start, waiting for it"
        ))
    }

    /// Those of the kernel's words that name something of them.
    fn words(&self) -> Vec<&str> {
        let words = self.layout.arr(&["boot", "cmdline", "words"]).iter();
        let words = words.filter_map(|w| w.as_str().map(str::trim));
        // The IDs of what is on them.
        let lists = ["md_arrays", "dm_devices"].into_iter();
        let devs = lists.flat_map(|l| self.list(l));
        let on = devs.filter(|d| d.get_str("name").is_some_and(|n| self.has(n)));
        let ids = on.filter_map(|d| d.str_at(&["content", "uuid"]));
        let ids: Vec<String> = ids
            .filter(|id| id.len() >= 8)
            .map(str::to_ascii_lowercase)
            .collect();
        let has_id = |v: &str| {
            let v = v.to_ascii_lowercase();
            ids.iter().any(|id| v.contains(id.as_str()))
        };
        let out = |g: &&Value| self.groups.iter().any(|x| std::ptr::eq(*x, *g));
        let all = self.layout.own_vgs();
        let kept: Vec<&str> = all
            .filter(|g| !out(g))
            .filter_map(|g| g.get_str("name"))
            .collect();
        let is_group = |v: &str| {
            let mut all = self.groups.iter().filter_map(|g| g.get_str("name"));
            all.any(|n| n == v) && !kept.contains(&v)
        };
        let names = |w: &&str| {
            let Some((key, v)) = w.split_once('=') else {
                return false;
            };
            match key {
                "rd.lvm.vg" => is_group(v),
                "rd.lvm.lv" => self.names_volume(&format!("/dev/{v}")),
                _ => {
                    let parts = v.split([':', ',']);
                    has_id(v) || parts.into_iter().any(|p| self.names_volume(p))
                }
            }
        };
        words.filter(names).collect()
    }

    /// fstab's and crypttab's lines that want `nofail`, each with what it is
    /// for and whether it is only perhaps theirs.
    fn lines(&self) -> Vec<(Line, String, bool)> {
        let mut out = Vec::new();
        let paths = self.paths();
        let text = |e: &Value, k: &str| e.get_str(k).unwrap_or_default().to_string();
        for e in self.list("fstab") {
            if can_do_without(e.get_str("options").unwrap_or_default()) {
                continue;
            }
            // (A bind mount of something there, a swap file, an image file.)
            let spec = mounts::unescape(e.get_str("spec").unwrap_or_default());
            let inside = paths.iter().any(|p| mounts::below(p, &spec));
            let theirs = inside || self.names(e, "resolves_to", "spec");
            if theirs || self.may_name(e, "spec") {
                let line = Line::Fstab {
                    spec: text(e, "spec"),
                    file: text(e, "file"),
                };
                out.push((line, line_for(e), !theirs));
            }
        }
        for e in self.list("crypttab") {
            let mut options = strings(e, "options");
            if options.any(|o| matches!(o, "nofail" | "noauto")) {
                continue;
            }
            let theirs = self.names(e, "resolves_to", "device");
            if theirs || self.may_name(e, "device") {
                let (name, device) = (text(e, "name"), text(e, "device"));
                let what = format!("{name} (crypttab)");
                out.push((Line::Crypttab { name, device }, what, !theirs));
            }
        }
        out
    }

    /// Lines that the system waits for, where load can't change them.
    fn lines_that_stay(&self) -> Option<String> {
        let lines = self.lines();
        if lines.is_empty() || edits_lines(self.layout) {
            return None;
        }
        let what = once(lines.into_iter().map(|(_, what, _)| what));
        let os = self.layout.str_at(&["os", "id"]).unwrap_or("this system");
        Some(format!(
            "{os} would wait for {} at each start, and load can't change that in its /etc",
            and(&what)
        ))
    }
}

/// Whether the word W of the kernel's command line is where the saved state of
/// a hibernated system is.
fn is_resume(w: &str) -> bool {
    w.starts_with("resume=")
}

/// Whether the boot stage can change the restored /etc/fstab of LAYOUT's
/// system: a file there, which the system reads when it starts.
fn edits_lines(layout: &Layout) -> bool {
    Family::of_layout(&layout.v).is_none()
        && crate::store::system(layout.str_at(&["os", "id"])).is_none()
        && !super::commands::has_own_boot(&layout.v)
}

impl Groups<'_> {
    /// What of the layout V (`layout`'s JSON) is on them, taken out.  Gives
    /// what else went, in words.
    fn take_out(&self, v: &mut Value) -> Vec<String> {
        let mut with = Vec::new();
        let on = |x: &Value, k: &str| x.get_str(k).is_some_and(|d| self.has(d));
        let all = |x: &Value, at: &[&str], key: Option<&str>| {
            let devs = x.arr_at(at).iter();
            let devs = devs.filter_map(|d| key.map_or(d.as_str(), |k| d.get_str(k)));
            self.share(devs) == Share::All
        };
        let named = |x: &Value, k: &str| x.get_str(k).unwrap_or_default().to_string();
        let mut drop = |path: &[&str], goes: &mut dyn FnMut(&Value) -> bool| {
            if let Some(Value::Arr(a)) = v.at_mut(path) {
                a.retain(|x| !goes(x));
            }
        };
        drop(&["storage", "lvm", "volume_groups"], &mut |g| {
            let out = self.groups.contains(&g);
            let inside = all(g, &["physical_volumes"], Some("device"));
            if inside && !out {
                with.push(format!("the volume group {}", named(g, "name")));
            }
            out || inside
        });
        drop(&["storage", "md_arrays"], &mut |m| {
            let goes = on(m, "name");
            if goes {
                with.push(format!("the md array {}", named(m, "name")));
            }
            goes
        });
        drop(&["storage", "dm_devices"], &mut |d| on(d, "name"));
        drop(&["storage", "btrfs"], &mut |fs| all(fs, &["devices"], None));
        drop(&["storage", "xfs_external_logs"], &mut |l| on(l, "device"));
        drop(&["storage", "luks_headers"], &mut |h| on(h, "device"));
        drop(&["storage", "zfs", "pools_from_labels"], &mut |p| {
            let goes = all(p, &["member_devices"], None);
            if goes {
                with.push(format!("the ZFS pool {}", named(p, "name")));
            }
            goes
        });
        with
    }

    /// The names of the volumes, as `VG/LV`.
    fn named_volumes(&self) -> Vec<String> {
        let all = self.volumes();
        all.map(|(g, lv)| format!("{}/{lv}", g.get_str("name").unwrap_or_default()))
            .collect()
    }

    /// Those of them that the backup has nothing of.  Not swap, which holds
    /// nothing to keep.
    fn lost(&self) -> Vec<String> {
        let sources = self.list("backup_sources");
        // (An older dump has no list: what was mounted was backed up.)
        let list = if sources.is_empty() {
            self.list("mounts")
        } else {
            sources
        };
        let images: Vec<String> = self.images().into_iter().map(|(lv, _)| lv).collect();
        let read: Vec<&str> = list.iter().filter_map(|e| e.get_str("device")).collect();
        let is_read = |lv: &str| {
            let on_it = |d: &&str| *d == lv || self.layout.on_disks(d, &[lv.to_string()], 0);
            read.iter().any(on_it)
        };
        let is_swap = |g: &Value, lv: &str, dev: Option<&str>| {
            let content = dev.and_then(|d| self.layout.content(d));
            let mut lines = self.list("fstab").iter();
            content.is_some_and(|c| c.get_str("type") == Some("swap"))
                || lines.any(|e| {
                    e.get_str("type") == Some("swap")
                        && e.get_str("resolves_to").is_none()
                        && e.get_str("spec")
                            .is_some_and(|s| self.names_volume(s) && is_node_of(g, lv, s))
                })
        };
        let lost = self.volumes().filter(|(g, lv)| {
            let dev = self.device_of(g, lv);
            !dev.is_some_and(is_read) && !is_swap(g, lv, dev)
        });
        lost.map(|(g, lv)| format!("{}/{lv}", g.get_str("name").unwrap_or_default()))
            .filter(|lv| !images.contains(lv))
            .collect()
    }

    /// The backup's images of their volumes: each as `VG/LV`, and its path.
    fn images(&self) -> Vec<(String, String)> {
        let raw = self.layout.raw_dms();
        let on = raw
            .iter()
            .filter(|d| d.get_str("name").is_some_and(|n| self.has(n)));
        on.filter_map(|d| {
            let image = d.str_at(&["raw_volume", "image"])?;
            Some((super::rawvol::raw_lv(d)?, image.to_string()))
        })
        .collect()
    }

    /// What the backup has of their files, each as a clause.  PATHS: where they
    /// were mounted.
    fn files(&self, paths: &[String]) -> Vec<String> {
        let sources = self.list("backup_sources");
        let is_source = |p: &&String| {
            sources.is_empty() || sources.iter().any(|s| s.get_str("path") == Some(p))
        };
        let (has, lacks): (Vec<&String>, Vec<&String>) = paths.iter().partition(is_source);
        let words = |l: &[&String]| and(&l.iter().map(|p| (*p).clone()).collect::<Vec<_>>());
        let mut out = Vec::new();
        if !has.is_empty() {
            let its = if sources.is_empty() {
                format!("what the backup has under {} is", words(&has))
            } else {
                format!("the backup has files of {}: they are", words(&has))
            };
            let used = self.list("mounts").iter().filter(|m| {
                let at = m.get_str("target");
                at.is_some_and(|at| has.iter().any(|p| *p == at))
            });
            let used: u64 = used.filter_map(|m| m.get_u64("used_bytes")).sum();
            let used = match used {
                0 => String::new(),
                used => format!(" ({} on the source)", human(used)),
            };
            out.push(format!(
                "{its} restored into the filesystem above, which needs the room for it{used}"
            ));
        }
        if !lacks.is_empty() {
            out.push(format!("the backup has no files of {}", words(&lacks)));
        }
        let images: Vec<String> = self.images().into_iter().map(|(lv, _)| lv).collect();
        if !images.is_empty() {
            out.push(format!(
                "the backup's image of {} isn't written, and stays in the backup",
                and(&images)
            ));
        }
        let lost = self.lost();
        if !lost.is_empty() {
            out.push(format!("the backup has nothing of {}", and(&lost)));
        }
        out
    }

    /// What the plan says of how the system starts without them, each as a
    /// clause.
    fn start(&self, paths: &[String]) -> Vec<String> {
        let mut out = Vec::new();
        for perhaps in [false, true] {
            let lines = self.lines().into_iter().filter(|(.., p)| *p == perhaps);
            let what = once(lines.map(|(_, what, _)| what));
            if what.is_empty() {
                continue;
            }
            let may = if perhaps {
                ", which may be on it too,"
            } else {
                ""
            };
            out.push(format!(
                "the restored system's line{} for {}{may} get{} nofail, so that it starts without {}",
                if what.len() == 1 { "" } else { "s" },
                and(&what),
                if what.len() == 1 { "s" } else { "" },
                if what.len() == 1 { "it" } else { "them" },
            ));
        }
        let in_fstab = |p: &&String| {
            let mut lines = self.list("fstab").iter();
            lines.any(|e| e.get_str("file") == Some(p))
        };
        let other: Vec<String> = paths.iter().filter(|p| !in_fstab(p)).cloned().collect();
        if !other.is_empty() {
            out.push(format!(
                "something other than /etc/fstab mounted {}: load leaves that as it is, and it may fail at each start",
                and(&other)
            ));
        }
        if let Some(word) = self.words().into_iter().find(|w| is_resume(w)) {
            out.push(format!(
                "the kernel's command line has {word}, which is on it: each start may wait for that, a minute and a half as a rule, and then goes on, until you take the word out"
            ));
        }
        out
    }
}

impl Layout {
    /// Its volume groups but for those in raw volumes (a virtual machine's own), which
    /// come back with the volumes' images: no option and no refusal is about one.
    pub(crate) fn own_vgs(&self) -> impl Iterator<Item = &Value> {
        let all = self.arr(&["storage", "lvm", "volume_groups"]).iter();
        all.filter(|g| !self.in_raw_volumes(g))
    }

    /// The layout without the volume groups NAMES (`--leave-out-vg`), each by
    /// its name or its UUID: only one that LVM can't make or activate again
    /// (`wont_make`), and that the system can do without.
    pub(crate) fn leave_out_vgs(&self, names: &[String]) -> LeftOut {
        let mut problems = Vec::new();
        let mut chosen: Vec<(&String, &Value)> = Vec::new();
        for n in names {
            match self.named_vg(n) {
                Ok(g) if !chosen.iter().any(|(_, x)| std::ptr::eq(*x, g)) => chosen.push((n, g)),
                Ok(_) => {}
                Err(why) => problems.push(refused(n, &why)),
            }
        }
        let is_out = |g: &Value| chosen.iter().any(|(_, x)| std::ptr::eq(*x, g));
        let same_name = |g: &Value| {
            let others = self.own_vgs().filter(|x| !is_out(x));
            let same = others.filter(|x| x.get_str("name") == g.get_str("name"));
            1 + same.count()
        };
        let bytes = |dev: &str| self.device(dev)?.get_u64("size_bytes");
        // (A group that isn't left out after all stays in the layout.)
        let mut out: Vec<(&Value, Wont)> = Vec::new();
        for (n, g) in &chosen {
            let Some(why) = wont_make(g, same_name(g), bytes) else {
                problems.push(refused(n, CAN_MAKE));
                continue;
            };
            if let Some(need) = Groups::new(self, vec![g]).needed() {
                problems.push(refused(n, &format!("{need}, so it can't be left out")));
                continue;
            }
            out.push((g, why));
        }
        let mut v = self.v.clone();
        let (mut notes, mut list) = (Vec::new(), Vec::new());
        for (g, why) in &out {
            let one = Groups::new(self, vec![g]);
            let with = one.take_out(&mut v);
            let (said, entry) = one.said(g, &with, why);
            notes.push(said);
            list.push(entry);
        }
        if let (false, Some(lvm)) = (list.is_empty(), v.at_mut(&["storage", "lvm"])) {
            lvm.put("left_out", Value::Arr(list));
        }
        let layout = match Self::from_json(v) {
            Ok(l) => l,
            Err(e) => {
                problems.push(Problem::new(
                    ProblemCode::Other,
                    format!("--leave-out-vg: the layout without what it leaves out isn't one load can read back ({e})"),
                ));
                self.clone()
            }
        };
        LeftOut {
            layout,
            notes,
            problems,
        }
    }

    /// The volume group called N, or whose UUID it is; or why there is none.
    fn named_vg(&self, n: &str) -> Result<&Value, String> {
        if let Some(g) = self.own_vgs().find(|g| g.get_str("id") == Some(n)) {
            return Ok(g);
        }
        let is_it = |g: &&Value| [g.get_str("name"), g.get_str("id")].contains(&Some(n));
        let same: Vec<&Value> = self.own_vgs().filter(is_it).collect();
        match same.as_slice() {
            [g] => Ok(g),
            [] if self
                .arr(&["storage", "lvm", "volume_groups"])
                .iter()
                .any(|g| is_it(&g)) =>
            {
                Err("that group is inside a raw volume (a virtual machine's own, say), and comes back with the volume's image: there is nothing to leave out".to_string())
            }
            [] => {
                let names = self.own_vgs().filter_map(|g| g.get_str("name"));
                let names = once(names.map(str::to_string));
                let has = if names.is_empty() {
                    "none".to_string()
                } else {
                    names.join(", ")
                };
                Err(format!(
                    "the layout has no volume group of that name or UUID (it has {has})"
                ))
            }
            several => {
                let each = several.iter().map(|g| {
                    let id = g.get_str("id").unwrap_or("unknown");
                    format!("{id} on {}", pvs_of(g).join(", "))
                });
                Err(format!(
                    "the source has {} volume groups of that name: give the UUID of the one to leave out ({})",
                    several.len(),
                    each.collect::<Vec<_>>().join("; ")
                ))
            }
        }
    }

    /// The ways to restore everything but groups of SAME, which the plan
    /// refuses and which are all of one name.
    pub(crate) fn ways_without_vgs<'a>(&'a self, same: &[&'a Value]) -> Ways<'a> {
        let bytes = |dev: &str| self.device(dev)?.get_u64("size_bytes");
        // All but one that LVM makes then; else all of them.
        let mut all: Vec<Vec<&Value>> = Vec::new();
        for (i, kept) in same.iter().enumerate() {
            if same.len() > 1 && wont_make(kept, 1, bytes).is_none() {
                let rest = same.iter().enumerate().filter(|(j, _)| *j != i);
                all.push(rest.map(|(_, g)| *g).collect());
            }
        }
        let leaves_all = all.is_empty();
        if leaves_all {
            all.push(same.to_vec());
        }
        let (mut can, mut needed) = (Vec::new(), Vec::new());
        for groups in all {
            let mut needs = groups
                .iter()
                .filter_map(|g| Some((*g, Groups::new(self, vec![g]).needed()?)));
            match needs.next() {
                None => can.push(groups),
                Some(need) => needed.push(need),
            }
        }
        Ways {
            layout: self,
            several: same.len() > 1,
            leaves_all,
            can,
            needed,
        }
    }
}

/// The ways to restore everything but one or more volume groups, all of one
/// name, that LVM can't make or activate.
pub(crate) struct Ways<'a> {
    layout: &'a Layout,
    /// Whether the source has more than one group of that name.
    several: bool,
    /// Whether a way leaves all of them out.
    leaves_all: bool,
    /// Each way: the groups that it leaves out, as few as it takes.
    can: Vec<Vec<&'a Value>>,
    /// The groups that can't be left out, each with the reason.
    needed: Vec<(&'a Value, String)>,
}

impl Ways<'_> {
    /// Whether there is one.
    pub(crate) fn any(&self) -> bool {
        !self.can.is_empty()
    }

    /// What --leave-out-vg takes for the group G.
    fn word<'v>(&self, g: &'v Value) -> &'v str {
        let key = if self.several { "id" } else { "name" };
        g.get_str(key).unwrap_or_default()
    }

    /// They, as the end of a sentence; or why there is none.
    pub(crate) fn text(&self) -> String {
        if self.any() {
            let flags = self.can.iter().map(|groups| {
                let words: Vec<&str> = groups.iter().map(|g| self.word(g)).collect();
                let on: Vec<&str> = groups.iter().flat_map(|g| pvs_of(g)).collect();
                let on = if self.several {
                    format!(" (the one on {})", on.join(", "))
                } else {
                    String::new()
                };
                format!("--leave-out-vg {}{on}", words.join(" --leave-out-vg "))
            });
            let flags: Vec<String> = flags.collect();
            let what = if self.several && self.leaves_all {
                "those groups"
            } else {
                "that group"
            };
            return format!(
                "; or, if the source is gone, give load {} to restore everything but {what}",
                flags.join(" or ")
            );
        }
        let needed = self.needed.iter();
        if !self.several {
            return needed
                .map(|(_, need)| format!("; the group can't be left out, as {need}"))
                .collect();
        }
        let needed = needed.map(|(g, need)| {
            format!(
                "the one on {} can't be left out, as {need}",
                pvs_of(g).join(", ")
            )
        });
        format!("; {}", needed.collect::<Vec<_>>().join("; "))
    }

    /// P with these, for a menu that offers them (holt-json.md, "Plan
    /// problems", `unsupported`): `leave_out_vg`, what each way leaves out, and
    /// `needed`, what can't be.
    pub(crate) fn fields(&self, p: Problem) -> Problem {
        let way = |groups: &Vec<&Value>| {
            let vgs: Vec<&str> = groups.iter().map(|g| self.word(g)).collect();
            let its: Vec<Value> = groups.iter().map(|g| identity(g).build()).collect();
            // (Each as `leave_out_vgs` takes it out.)
            let mut v = self.layout.v.clone();
            let mut missing = Missing::default();
            for g in groups {
                let one = Groups::new(self.layout, vec![g]);
                let with = one.take_out(&mut v);
                missing.add(one.missing(g, &with));
            }
            missing
                .fields(Obj::new().set("vgs", vgs).set("groups", its))
                .build()
        };
        let needed = self
            .needed
            .iter()
            .map(|(g, need)| identity(g).set("why", need.as_str()).build());
        p.with("leave_out_vg", self.can.iter().map(way).collect::<Vec<_>>())
            .with("needed", needed.collect::<Vec<_>>())
    }
}

/// Which group G is: its name, its UUID and what it is on.
fn identity(g: &Value) -> Obj {
    Obj::new()
        .set("name", g.get_str("name"))
        .set("uuid", g.get_str("id"))
        .set("on", pvs_of(g))
}

/// What is missing without a group.
#[derive(Default)]
struct Missing {
    /// Its volumes, as `VG/LV`.
    volumes: Vec<String>,
    /// Where something of it was mounted, or is by fstab.
    mounts: Vec<String>,
    /// All of it in words, each text a clause.
    says: Vec<String>,
}

impl Missing {
    fn add(&mut self, other: Self) {
        self.volumes.extend(other.volumes);
        self.mounts.extend(other.mounts);
        self.says.extend(other.says);
    }

    fn fields(self, o: Obj) -> Obj {
        o.set("volumes", self.volumes)
            .set("mounts", self.mounts)
            .set("missing", self.says)
    }
}

/// Why a healthy group isn't left out.
const CAN_MAKE: &str = "load can make that group again, so leave this option out: it is only for a group that LVM can't make or activate (an exported one, one of two with the same name, or one with a physical volume bigger than its device)";

/// The problem of the group given as N, for WHY.
fn refused(n: &str, why: &str) -> Problem {
    let text = format!("--leave-out-vg {n}: {why}");
    Problem::new(ProblemCode::Other, text).with("vg", n)
}

impl Groups<'_> {
    /// What isn't there without the group G, the only one of these: the group
    /// as a sentence's subject, and what goes with it.  WITH: what else went.
    fn gone(&self, with: &[String], paths: &[String]) -> String {
        let volumes = self.named_volumes();
        let mut parts = Vec::new();
        if !volumes.is_empty() {
            let s = if volumes.len() == 1 { "" } else { "s" };
            parts.push(format!("its volume{s} {}", and(&volumes)));
        }
        parts.extend(once(with.iter().cloned()).into_iter().map(|w| w + " on it"));
        if !paths.is_empty() {
            parts.push(format!("what was mounted at {}", and(paths)));
        }
        if parts.is_empty() {
            String::new()
        } else {
            format!(", so these are missing: {}", parts.join(", "))
        }
    }

    /// What the plan says is missing without the group G, the only one of
    /// these.  WITH: what else went.
    fn missing(&self, g: &Value, with: &[String]) -> Missing {
        let paths = self.paths();
        let pvs: Vec<String> = pvs_of(g).into_iter().map(str::to_string).collect();
        let are = if pvs.len() == 1 { "is" } else { "are" };
        let mut says = vec![
            format!("{} isn't made{}", called(g), self.gone(with, &paths)),
            format!("{} {are} made and left blank", and(&pvs)),
        ];
        says.extend(self.files(&paths));
        says.extend(self.start(&paths));
        Missing {
            volumes: self.named_volumes(),
            mounts: paths,
            says,
        }
    }

    /// The plan's note of the group G, the only one of these, which LVM won't
    /// make for WHY; and its object for `of`.  WITH: what else went.
    fn said(&self, g: &Value, with: &[String], why: &Wont) -> (Note, Value) {
        let missing = self.missing(g, with);
        let text = format!("--leave-out-vg: WARNING: {}", missing.says.join("; "));
        let mut note = Note::new(NoteCode::VgLeftOut, text);
        for (key, v) in missing.fields(identity(g)).0 {
            note = note.with(&key, v);
        }

        let paths = self.paths();
        let mut gone = vec![format!(
            "{} was left out, as --leave-out-vg asked{}",
            called(g),
            self.gone(with, &paths)
        )];
        gone.extend(self.files(&paths));
        let pairs =
            |all: Vec<Vec<String>>| -> Vec<Value> { all.into_iter().map(Value::from).collect() };
        let images = self.images().into_iter().map(|(lv, at)| vec![lv, at]);
        let images = pairs(images.collect());
        let lines = self.lines().into_iter().map(|(line, ..)| {
            let words = line.words();
            words.map(str::to_string).to_vec()
        });
        let lines = pairs(lines.collect());
        let entry = Obj::new()
            .set("name", g.get_str("name"))
            .set("id", g.get_str("id"))
            .set("pvs", pvs_of(g))
            .set("lost", self.lost())
            .set("gone", gone.join("; "))
            .set("images", images)
            .set("lines", lines);
        let entry = if matches!(why, Wont::PastTheEnd { .. }) {
            let extent = g.get("extent_size_bytes").cloned();
            let pvs = g.arr_at(&["physical_volumes"]).to_vec();
            entry
                .set("physical_volumes", pvs)
                .set_some("extent_size_bytes", extent)
        } else {
            entry
        };
        (note, entry.build())
    }
}

/// The problems of OPTS beside --leave-out-vg that are about a group of LEFT.
pub(crate) fn option_problems(given: &Layout, left: &LeftOut, opts: &Options) -> Vec<Problem> {
    let ids: BTreeSet<&str> = of(&left.layout)
        .iter()
        .filter_map(|g| g.get_str("id"))
        .collect();
    let all = given.arr(&["storage", "lvm", "volume_groups"]).iter();
    let out = all.filter(|g| g.get_str("id").is_some_and(|i| ids.contains(i)));
    let paths = Groups::new(given, out.collect()).paths();
    let mut problems = Vec::new();
    for (mount, ty) in &opts.reformats {
        if paths.contains(mount) {
            problems.push(Problem::new(
                ProblemCode::Other,
                format!("--reformat {mount}={ty}: --leave-out-vg leaves out the volume group that {mount} is on, so no filesystem is made for it: leave --reformat {mount}={ty} out"),
            ));
        }
    }
    problems
}

impl Builder<'_> {
    /// The problem of a group left out as a physical volume is bigger than its
    /// device, where the devices here are big enough for LVM to make it.
    pub(crate) fn left_out_fits(&mut self) {
        for g in of(self.layout) {
            if g.get("physical_volumes").is_none() {
                continue;
            }
            let bytes = |on: &str| self.bytes_here(on, 0);
            let known = pvs_of(g).iter().all(|on| bytes(on).is_some());
            if known && wont_make(g, 1, bytes).is_none() {
                let name = g.get_str("name").unwrap_or_default();
                // (The option may have had its UUID.)
                self.coded(refused(name, CAN_MAKE).with("uuid", g.get_str("id")));
            }
        }
    }

    /// What assemble makes that a group left out was on (an md array, a LUKS
    /// container, a volume), to take the old label off: the partition stage
    /// clears the disks and partitions alone, and an array made again in place
    /// has what was in it.
    pub(crate) fn left_out_labels(&self) -> Vec<Cmd> {
        let pvs = of(self.layout).iter().flat_map(|g| strings(g, "pvs"));
        let nodes = pvs.filter_map(|pv| self.names.made.get(pv));
        let cmd = |node| {
            Cmd::new(&["wipefs", "--all", "--types", "LVM2_member", node])
                .why("--leave-out-vg: no physical volume of the group left out")
        };
        nodes.map(|node| cmd(node.as_str())).collect()
    }

    /// The names that --accept-empty takes for the groups left out: what they
    /// were on (`only_copy`).
    pub(crate) fn accepts_left_out_vg(&self, name: &str) -> bool {
        on_device(self.layout, name).is_some_and(|g| !lost_here(g, self.opts).is_empty())
    }

    /// `bko-holt rewrite` for --leave-out-vg (rewrite.rs): `nofail` for the
    /// lines of the restored system that the groups' volumes are in.
    pub(crate) fn left_out_lines_cmd(&self) -> Option<Cmd> {
        let lines = of(self.layout).iter().flat_map(|g| g.arr_at(&["lines"]));
        let lines: Vec<&Value> = lines.collect();
        if lines.is_empty() {
            return None;
        }
        let opts = self.opts;
        let mut argv = vec![
            own_exe(),
            "rewrite".into(),
            opts.layout.clone(),
            opts.target.clone(),
        ];
        for line in lines {
            argv.push("--nofail".into());
            let words = line.as_array().into_iter().flatten();
            argv.extend(words.filter_map(|w| w.as_str().map(str::to_string)));
        }
        Some(Cmd::new(&argv).why(
            "--leave-out-vg: nofail in fstab and crypttab, so that the system starts without the volume group",
        ))
    }
}

/// TEXT, fstab's lines or crypttab's (TABLE), with `nofail` in the options of
/// each that is one of LINES.  Every other line, and the rest of these, stays
/// byte for byte.  One that has it stays as it is, as after a boot stage that
/// was stopped.  `AS_DUMPED`: how the dump has a line's text.
pub(crate) fn with_nofail(
    text: &str,
    table: &str,
    lines: &[Line],
    as_dumped: impl Fn(&str) -> String,
) -> String {
    let is_crypttab = table == "crypttab";
    let mut out = String::new();
    for line in text.split_inclusive('\n') {
        let dumped = as_dumped(line);
        let found = if is_crypttab {
            let e = mounts::parse_crypttab(&dumped).into_iter().next();
            e.map(|e| {
                let has = e
                    .options
                    .split(',')
                    .any(|o| matches!(o, "nofail" | "noauto"));
                let (name, device) = (e.name, e.device);
                (Line::Crypttab { name, device }, has)
            })
        } else {
            let e = mounts::parse_fstab(&dumped).into_iter().next();
            e.map(|e| {
                let has = can_do_without(&e.options);
                let (spec, file) = (e.spec, e.file);
                (Line::Fstab { spec, file }, has)
            })
        };
        if found.is_some_and(|(is, has)| !has && lines.contains(&is)) {
            out += &nofail(line, is_crypttab);
        } else {
            out += line;
        }
    }
    out
}

/// LINE with `nofail` at the end of its options, the fourth field; those that
/// a short line lacks before it are added.
fn nofail(line: &str, is_crypttab: bool) -> String {
    let body = line.trim_end_matches(['\n', '\r']);
    let end = &line[body.len()..];
    let mut fields = 0;
    let mut in_field = false;
    for (i, c) in body.char_indices() {
        let space = c.is_ascii_whitespace();
        if in_field && space && fields == 4 {
            return format!("{},nofail{}{end}", &body[..i], &body[i..]);
        }
        if !space && !in_field {
            fields += 1;
        }
        in_field = !space;
    }
    if fields == 4 {
        return format!("{},nofail{end}", body.trim_ascii_end());
    }
    // (crypttab's key file may lack; fstab's spec, file and type are there.)
    let before = match (is_crypttab, fields) {
        (true, 2) => " none ",
        (true, _) => " ",
        (false, _) => " defaults,",
    };
    format!("{}{before}nofail{end}", body.trim_ascii_end())
}

/// The volumes of the group left out G that the backup has nothing of: with
/// those whose image isn't in it, where this run listed it.
fn lost_here(g: &Value, opts: &Options) -> Vec<String> {
    let mut lost: Vec<String> = strings(g, "lost").map(str::to_string).collect();
    for image in g.arr_at(&["images"]) {
        let (Some(lv), Some(at)) = (image.str_at(&["0"]), image.str_at(&["1"])) else {
            continue;
        };
        if opts.raw_images.as_ref().is_some_and(|l| !l.holds(at)) {
            lost.push(lv.to_string());
        }
    }
    lost
}

/// The plan's problem for each group left out whose physical volume a target
/// that this run wipes holds right now, with volumes that the backup has
/// nothing of (docs/design/only-copy-rule.md).
pub(crate) fn only_copies(
    layout: &Layout,
    opts: &Options,
    find: impl Fn(&str) -> Option<OnTarget>,
) -> Vec<Problem> {
    let mut out = Vec::new();
    for g in of(layout) {
        let lost = lost_here(g, opts);
        let accepted = strings(g, "pvs").any(|pv| opts.accept_empty.iter().any(|a| a == pv));
        if lost.is_empty() || accepted {
            continue;
        }
        let Some((pv, at)) = strings(g, "pvs").find_map(|pv| Some((pv, find(pv)?))) else {
            continue;
        };
        let name = g.get_str("name").unwrap_or_default();
        let is = match &at.unread {
            None => format!("its physical volume is on {} right now", at.at),
            Some(why) => format!(
                "{why}, so it isn't known whether its physical volume is still on {}",
                at.at
            ),
        };
        let text = format!(
            "{pv}: --leave-out-vg leaves out volume group {name}, and {is}; the backup has nothing of {}: this may be the only copy, and the restore would erase it; copy off what you still need of it, or restore onto another disk, or give --accept-empty {pv} to restore with it erased",
            and(&lost)
        );
        let p = Problem::new(ProblemCode::OnlyCopy, text)
            .with("dev", pv)
            .with("target", at.target)
            .with("type", "LVM2_member")
            .with("mount", "")
            .with("container", "LVM2_member")
            .with("vg", name)
            .with("volumes", lost);
        out.push(match at.unread {
            None => p.with("container_at", unbacked::at_name(&at.at)),
            Some(why) => p.with("unread", why),
        });
    }
    out
}
