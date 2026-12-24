//! What a restore would erase that no backup has, where bko-backup left
//! something out: its setup did as it was told, or has no question for it,
//! and the layout in its system.json marks it (`left_out`;
//! docs/design/bko-backup.md, "system.json"; no dump does).
//!
//! The rule begins with what the restore would erase.  A target that is one
//! of the source's disks on which something was left out, or that holds
//! anything such a thing was in or on, may hold more that no backup has:
//! that thing, wherever it is by now, or something made since.  So each
//! thing on it is either accounted for or asked about, by a plan problem,
//! `only_copy`, which `--accept-empty` answers.  Accounted for are a file
//! system the backup has (same UUID, and its type or one that --reformat
//! makes), a container, group, pool or array of the source in which nothing
//! was left out, swap, zeros, a FAT with no file on it, what this session's
//! load made, and a `BitLocker` volume or a closed LUKS container that is
//! the same one as at the backup, which the notes name.  So is what a probe
//! doesn't recognise on a partition of a type with nothing to back up (swap,
//! a boot loader's, a reserved one), in front of the partitions, in
//! something else that is there, and where the backup has the bytes (an
//! ESP's image, a raw partition), something was mounted, or swap had a
//! random key and the bytes are random.  What can't be told is asked about.
//! For any other target `--erase` is the consent.

use super::codes::{Problem, ProblemCode};
use super::commands::{Builder, ZERO_HEAD, guid_text, imported_guid, part_node};
use super::layout::{self, Disk, Layout};
use super::reformat::TYPES;
use super::target::{self, System, TargetDisk};
use super::unbacked::cant_make;
use super::unrecognised::called;
use super::{Options, shell_quote};
use crate::blockdev::BlockDev;
use crate::bootcode::grub_core_present;
use crate::bytes::{ByteSource, FileSource, OffsetSource, is_zero};
use crate::json::Value;
use crate::parttable::{MbrPart, NOTHING_TO_BACK_UP, Table};
use crate::probe::Content;
use crate::report::human;
use crate::sys::Sys;
use std::collections::BTreeSet;

/// What D held when it was left out; None for what wasn't.  Its mark is
/// `true`, or, where the layout has no `content` for it (one that load
/// would refuse, or take for something to make again), that content.
pub(super) fn held(d: &Value) -> Option<&Value> {
    match d.get("left_out")? {
        Value::Bool(true) => Some(d.get("content").unwrap_or(&Value::Null)),
        c @ Value::Obj(_) => Some(c),
        _ => None,
    }
}

/// What D held at the backup, left out or not.
fn content(d: &Value) -> &Value {
    held(d).or_else(|| d.get("content")).unwrap_or(&Value::Null)
}

fn ty(content: &Value) -> &str {
    content.get_str("type").unwrap_or_default()
}

/// Whether D has anything at one of KEYS.
fn has(d: &Value, keys: &[&str]) -> bool {
    let some = |v: &Value| !v.is_null() && v.as_array().is_none_or(|a| !a.is_empty());
    keys.iter().any(|k| d.get(k).is_some_and(some))
}

/// Whether a partition of D was in use, or held what the backup has: what D
/// held as a whole beside that was only an old signature.  (Setup doesn't ask
/// about swap, nor about a FAT without files.)
fn parts_used(d: &Value) -> bool {
    let used = |p: &Value| {
        let holds = !matches!(ty(content(p)), "" | "swap" | "vfat");
        let used = ["mounted_at", "holders", "raw_partition", "esp_image"];
        held(p).is_none() && (holds || has(p, &used))
    };
    d.arr_at(&["partitions"]).iter().any(used)
}

/// Whether contents A, the layout's, and B, a probe's, are one thing, or
/// members of one.
fn same(a: &Value, b: &Value) -> bool {
    let one = |k: &str| {
        let ids = a.get_str(k).zip(b.get_str(k));
        ids.is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
    };
    // (--reformat makes another type, with the same UUID, in this run, whose
    // layout has that, or in an earlier one.)
    let made = a.get_str("usage") == Some("filesystem") && TYPES.contains(&ty(b));
    let was = made || a.get_str("reformatted_from") == Some(ty(b));
    // (A physical volume keeps its own UUID in another group.)
    let id = match ty(a) {
        "LVM2_member" if has(b, &["vg_uuid"]) => "vg_uuid",
        _ => "uuid",
    };
    (was || ty(a) == ty(b)) && one(id)
}

/// The array, pool, group or file system of several devices that one with
/// content C is a member of.
fn member_of(c: &Value) -> Option<(&str, &str)> {
    let several = |k: &str| c.get_u64(k) > Some(1);
    let id = match ty(c) {
        "linux_raid_member" | "zfs_member" => "uuid",
        "LVM2_member" => "vg_uuid",
        "btrfs" if several("num_devices") => "uuid",
        "bcachefs" if several("nr_devices") => "uuid",
        _ => return None,
    };
    Some((ty(c), c.get_str(id)?))
}

/// The ZFS volume D is, by its link (a `+` for a space).
fn zfs_volume(d: &Value) -> Option<String> {
    link(d, "/dev/zvol/").map(|v| v.replace('+', " "))
}

/// D's link in DIR.
fn link<'a>(d: &'a Value, dir: &str) -> Option<&'a str> {
    let links = d.arr_at(&["links"]).iter().filter_map(Value::as_str);
    links.filter_map(|l| l.strip_prefix(dir)).next()
}

/// The name of dataset DS's pool.
fn pool(ds: &str) -> &str {
    ds.split('/').next().unwrap_or(ds)
}

/// D, a disk, an array or a mapping of the layout (WHOLE), or a partition of
/// one.
#[derive(Clone, Copy)]
struct Dev<'a> {
    name: &'a str,
    d: &'a Value,
    whole: &'a Value,
    list: &'static str,
}

impl<'a> Dev<'a> {
    fn is_partition(&self) -> bool {
        !std::ptr::eq(self.d, self.whole)
    }

    /// What it held, if that was left out.
    fn left_out(&self) -> Option<&'a Value> {
        // (A disk's old signature is no thing of its own beside partitions in
        // use.)
        held(self.d).filter(|_| !parts_used(self.d))
    }

    /// What a person calls it: a volume by its group or pool, a mapping or
    /// an array by its own name.
    fn called(&self) -> String {
        let name = called(self.d, self.name);
        if name != self.name {
            return name;
        }
        if let Some(volume) = zfs_volume(self.d) {
            return volume;
        }
        if let Some(mapping) = self.d.str_at(&["dm", "dm_name"]) {
            return format!("mapper/{mapping}");
        }
        // (md0 is also md/0.)
        let array = link(self.d, "/dev/md/").filter(|a| self.name.strip_prefix("md") != Some(a));
        array.map_or(name, |a| format!("md/{a}"))
    }
}

/// Something left out.
struct Thing<'a> {
    /// What it held: null for what nothing recognised, and for a dataset.
    held: &'a Value,
    /// Its devices; a dataset has none.
    devs: Vec<&'a str>,
    /// What comes back empty, as `--accept-empty` calls it: each device, or
    /// each of a pool's datasets.
    all: Vec<String>,
    /// All that it was in or on, its devices too.
    on: BTreeSet<&'a str>,
}

/// The machine that was backed up.
struct Source<'a> {
    layout: &'a Layout,
    devs: Vec<Dev<'a>>,
    things: Vec<Thing<'a>>,
}

impl<'a> Source<'a> {
    /// None when nothing was left out.
    fn of(layout: &'a Layout) -> Option<Self> {
        let mut devs = Vec::new();
        for list in ["disks", "md_arrays", "dm_devices", "other_devices"] {
            for whole in layout.arr(&["storage", list]) {
                let all = std::iter::once(whole).chain(whole.arr_at(&["partitions"]));
                devs.extend(all.filter_map(|d| {
                    let name = d.get_str("name")?;
                    Some(Dev {
                        name,
                        d,
                        whole,
                        list,
                    })
                }));
            }
        }
        let mut source = Self {
            layout,
            devs,
            things: Vec::new(),
        };
        source.things = source.things();
        Some(source).filter(|s| !s.things.is_empty())
    }

    fn dev(&self, name: &str) -> Option<&Dev<'a>> {
        self.devs.iter().find(|d| d.name == name)
    }

    /// Everything the layout marks as left out.
    fn things(&self) -> Vec<Thing<'a>> {
        let mut out: Vec<Thing<'a>> = Vec::new();
        let datasets: Vec<&str> = self
            .layout
            .arr(&["storage", "zfs", "tools", "datasets"])
            .iter()
            .filter(|d| held(d).is_some())
            .filter_map(|d| d.get_str("name"))
            .collect();
        // (It goes with the dataset it is under.)
        let under = |x: &str| {
            let on = |ds: &&str| x.strip_prefix(ds).is_some_and(|r| r.starts_with('/'));
            datasets.iter().any(on)
        };
        let mut pools: Vec<&str> = Vec::new();
        for ds in datasets.iter().filter(|ds| !under(ds)) {
            let name = self.unlike_others(ds.to_string(), None);
            let on = self.beneath(self.pool(pool(ds)));
            match pools.iter().position(|p| *p == pool(ds)) {
                Some(n) => out[n].all.push(name),
                None => {
                    pools.push(pool(ds));
                    out.push(Thing {
                        held: &Value::Null,
                        devs: Vec::new(),
                        all: vec![name],
                        on,
                    });
                }
            }
        }
        for d in &self.devs {
            let Some(held) = d.left_out() else {
                continue;
            };
            if zfs_volume(d.whole).is_some_and(|v| under(&v)) {
                continue;
            }
            let name = self.unlike_others(d.called(), Some(d));
            let on = self.beneath(vec![d.name]);
            let one = member_of(held);
            match out
                .iter_mut()
                .find(|t| one.is_some() && member_of(t.held) == one)
            {
                Some(t) => {
                    t.devs.push(d.name);
                    t.all.push(name);
                    t.on.extend(on);
                }
                None => out.push(Thing {
                    held,
                    devs: vec![d.name],
                    all: vec![name],
                    on,
                }),
            }
        }
        out
    }

    /// NAME, device D's or a dataset's, or, where something else has it too
    /// (a volume `tank/vm` of LVM and one of ZFS), another.
    fn unlike_others(&self, name: String, d: Option<&Dev<'_>>) -> String {
        let other = |o: &Dev<'_>| {
            let has = o.name == name || o.called() == name;
            has && d.is_none_or(|d| d.name != o.name)
        };
        let volume = d.is_some_and(|d| d.d.str_at(&["dm", "vg"]).is_some());
        let closed = !volume && self.volumes(|_| true).any(|v| v == name);
        match d.filter(|d| zfs_volume(d.whole).is_none()) {
            _ if !closed && !self.devs.iter().any(other) => name,
            Some(d) => d.name.to_string(),
            None => format!("zfs:{name}"),
        }
    }

    /// The volumes of the groups that are OF, open or not, as `lv_unread`
    /// names them.
    fn volumes(&self, of: impl Fn(&Value) -> bool) -> impl Iterator<Item = String> {
        let groups = self.layout.arr(&["storage", "lvm", "volume_groups"]);
        groups.iter().filter(move |g| of(g)).flat_map(|g| {
            let vg = g.get_str("name").unwrap_or_default();
            let volumes = g.arr_at(&["logical_volumes"]).iter();
            volumes.filter_map(move |v| Some(format!("{vg}/{}", v.get_str("name")?)))
        })
    }

    /// DEVS, and all that they are in or on.
    fn beneath(&self, mut devs: Vec<&'a str>) -> BTreeSet<&'a str> {
        let mut out = BTreeSet::new();
        while let Some(dev) = devs.pop() {
            if out.insert(dev) {
                devs.extend(self.dev(dev).map(|d| self.under(d)).unwrap_or_default());
            }
        }
        out
    }

    /// What D is on: a ZFS volume or a partition of one, its pool's devices;
    /// a partition of an array or a mapping, that; else its slaves, a volume
    /// all those of its group.
    fn under(&self, d: &Dev<'a>) -> Vec<&'a str> {
        if let Some(v) = zfs_volume(d.whole) {
            return self.pool(pool(&v));
        }
        if d.is_partition() {
            let whole = d.whole.get_str("name").filter(|_| d.list != "disks");
            return whole.into_iter().collect();
        }
        let group = d.d.str_at(&["dm", "vg"]);
        let groups = self.layout.arr(&["storage", "lvm", "volume_groups"]);
        let group = groups
            .iter()
            .filter(|g| group.is_some() && g.get_str("name") == group)
            .flat_map(|g| g.arr_at(&["physical_volumes"]));
        let slaves = d.d.arr_at(&["slaves"]).iter().filter_map(Value::as_str);
        group
            .filter_map(|p| p.get_str("device"))
            .chain(slaves)
            .collect()
    }

    /// The devices of the imported pool NAME, whatever their labels call it.
    fn pool(&self, name: &str) -> Vec<&'a str> {
        let named = |p: &&Value| p.get_str("name") == Some(name);
        let zfs = |k: &[&str]| self.layout.arr(&[&["storage", "zfs"], k].concat());
        let imported = zfs(&["tools", "imported_pools"]).iter().find(named);
        let guid = imported.and_then(imported_guid);
        let labels = zfs(&["pools_from_labels"]).iter().filter(|p| match &guid {
            Some(_) => guid_text(p.get("pool_guid")) == guid,
            None => named(p),
        });
        // (An md member whose superblock is at its end has the label of the
        // pool on the array, too, also one that the array runs without.)
        let of_an_array = |dev: &&str| {
            let d = self.dev(dev);
            d.is_some_and(|d| ty(content(d.d)) == "linux_raid_member")
        };
        labels
            .flat_map(|p| p.arr_at(&["member_devices"]))
            .filter_map(Value::as_str)
            .filter(|dev| !of_an_array(dev))
            .collect()
    }

    /// Whether NAME answers the question about T: its own name, that of any
    /// device of it, or, as `lv_unread` asks about each, of a volume of the
    /// group it is.
    fn named(&self, t: &Thing<'_>, name: &str) -> bool {
        let on = |p: &Value| p.get_str("device").is_some_and(|d| t.devs.contains(&d));
        let mut volumes = self.volumes(|g| g.arr_at(&["physical_volumes"]).iter().any(on));
        let own = match t.devs.is_empty() {
            true => t.all[0] == name,
            false => t.devs.contains(&name) || t.all.iter().any(|x| x == name),
        };
        own || volumes.any(|v| v == name)
    }

    /// Whether anything was left out in or on disk D.
    fn left_out_on(&self, d: &Disk) -> bool {
        self.things.iter().any(|t| on_disk(d, &t.on))
    }

    /// The disks of the source that T, the target of OWN, is, which holds
    /// HERE: those with its serial number or WWID; else with its table's
    /// identifier; else with something on it that the layout has; else OWN,
    /// when neither says anything and the size is the same.  And whether
    /// something was left out on any that one of these tells.
    fn disks(
        &self,
        sys: &Sys,
        own: &'a Disk,
        t: &TargetDisk,
        here: &[Place<'_>],
    ) -> (Vec<&'a Disk>, bool) {
        let holds = |d: &&Disk| {
            let known = |x: &Value| {
                let its = self.devs.iter().filter(|dev| same(content(dev.d), x));
                its.into_iter()
                    .any(|dev| on_disk(d, &self.beneath(vec![dev.name])))
            };
            // (Without its table it is where it was.)
            let gone = || {
                let it = [*d];
                lost(sys, t, here, &it).iter().any(|p| {
                    let there = self.there(p, &it);
                    let its = |x: &Value| there.iter().any(|dev| same(content(dev.d), x));
                    p.holds.iter().any(its)
                })
            };
            here.iter().flat_map(|p| &p.holds).any(known) || gone()
        };
        let told = target::same_serial(own, &t.b).or_else(|| self.same_table(own, t));
        let blind = told.is_none() && own.size_bytes == t.b.size_bytes;
        let all = || self.layout.disks.iter();
        let ways: [Vec<&Disk>; 4] = [
            all()
                .filter(|d| target::same_serial(d, &t.b) == Some(true))
                .collect(),
            all()
                .filter(|d| self.same_table(d, t) == Some(true))
                .collect(),
            all().filter(holds).collect(),
            blind.then_some(own).into_iter().collect(),
        ];
        let left_out = ways.iter().flatten().any(|d| self.left_out_on(d));
        let first = ways.into_iter().find(|w| !w.is_empty());
        (first.unwrap_or_default(), left_out)
    }

    /// D's partition table, or the one it had that load is not to make.
    fn table(&self, d: &Disk) -> Option<layout::Table> {
        let old = || layout::table(self.dev(&d.name)?.d.get("left_out_table")?);
        d.table.clone().or_else(old)
    }

    /// Whether D's partition table and T's have one identifier; None when
    /// either has none.
    fn same_table(&self, d: &Disk, t: &TargetDisk) -> Option<bool> {
        // (An MBR's signature of 0 is none, and a file system's boot sector
        // has something else there.)
        let id = |id: &String| id != "0x00000000";
        let was = self.table(d)?.id.filter(id)?;
        let is = t.table.as_ref().map(target::table_id).filter(id)?;
        let same = is.eq_ignore_ascii_case(&was);
        (same || !entries(t).is_empty()).then_some(same)
    }

    /// What of DISKS was in the place P.
    fn there(&self, p: &Place<'_>, disks: &[&Disk]) -> Vec<&Dev<'a>> {
        let names = disks.iter().flat_map(|d| -> Vec<&str> {
            let Some(start) = p.start else {
                return vec![&d.name];
            };
            let at = |x: u64| x.checked_mul(d.sector_size) == Some(start);
            let its = d.parts.iter().filter(|x| at(x.start_lba));
            its.map(|x| x.name.as_str()).collect()
        });
        names.filter_map(|d| self.dev(d)).collect()
    }

    /// The devices whose content X is, or is a member of the same as: those
    /// that were THERE, if any, else all.
    fn known<'s>(&'s self, x: &Value, there: &[&'s Dev<'a>]) -> Vec<&'s Dev<'a>> {
        // (What has no UUID is known by its place.)
        let nameless = |c: &Value| {
            let none = |c: &Value| c.get_str("uuid").is_none();
            ty(c) == ty(x) && none(c) && none(x)
        };
        let is = |d: &&&Dev<'_>| same(content(d.d), x) || nameless(content(d.d));
        let its: Vec<&Dev<'_>> = there.iter().filter(is).copied().collect();
        if !its.is_empty() {
            return its;
        }
        let members = self.members(x);
        let is = |d: &&Dev<'_>| same(content(d.d), x) || members.contains(&d.name);
        self.devs.iter().filter(is).collect()
    }

    /// The members of the array that X is one of.  (A dump has no content for
    /// one that is a disk with a GPT.)
    fn members(&self, x: &Value) -> Vec<&str> {
        let id = x.get_str("mdadm_uuid");
        let arrays = self.layout.arr(&["storage", "md_arrays"]).iter();
        arrays
            .filter(|a| id.is_some() && a.str_at(&["md", "uuid"]) == id)
            .flat_map(|a| a.arr_at(&["slaves"]))
            .filter_map(Value::as_str)
            .collect()
    }

    /// What was left out in or on D that isn't there any more once D is
    /// erased, but for what the notes alone say.
    fn things_on(&self, d: &Dev<'_>) -> Vec<usize> {
        let noted = |t: &Thing<'_>| matches!(ty(t.held), "crypto_LUKS" | "BitLocker" | "swap");
        let on = |t: &Thing<'_>| t.on.contains(d.name) && !noted(t);
        (0..self.things.len())
            .filter(|&n| on(&self.things[n]))
            .collect()
    }

    /// All on T, the target of OWN, that has to be asked about.
    fn found<'t>(&self, sys: &Sys, own: &'a Disk, t: &'t TargetDisk) -> Vec<Found<'a, 't>> {
        let mut here = partitions(self.layout, sys, own, t);
        here.insert(0, Place::whole(sys, t).probed());
        let (disks, left_out) = self.disks(sys, own, t, &here);
        if !left_out {
            return Vec::new();
        }
        let mut gone = lost(sys, t, &here, &disks);
        gone.insert(0, here.remove(0));
        // (A table that it has now is nothing that was there.)
        let tables = tables(t);
        // (What a disk had as a whole beside its partitions was an old
        // signature: they are no part of that.)
        let old = |p: &Place<'_>| {
            let first = |c: &Value| p.holds.first().is_some_and(|x| same(c, x));
            let its = |d: &&Dev<'_>| has(d.d, &["partitions"]) && first(content(d.d));
            // (What a partition at the disk's end has at its own end is at the
            // disk's, too.)
            let again = here.iter().flat_map(|p| &p.holds).any(first);
            again || self.there(p, &disks).iter().any(its)
        };
        // (Nor are they part of what is on a partition.)
        let parts = here
            .iter()
            .map(|p| (p.start.unwrap_or_default(), p.len, false));
        let places: Vec<_> = gone
            .iter()
            .map(|p| (p.from, p.len, p.has_something() && !old(p)))
            .chain(parts)
            .collect();
        for p in &mut gone {
            let after = places.iter().filter(|(at, ..)| *at > p.from);
            let tables = tables.iter().filter(|at| **at >= p.from);
            p.others = after
                .map(|(at, len, _)| (at - p.from, *len))
                .chain(tables.map(|at| (at - p.from, unit(t))))
                .collect();
            p.within = places
                .iter()
                .any(|(at, len, has)| *has && *at < p.from && p.from - at < *len);
            if p.start.is_none() {
                let first = p.others.iter().map(|(at, _)| *at).min();
                p.others.push((0, p.table(first)));
            }
        }
        // (What isn't recognised in front of partitions is a boot loader, but
        // not where the first copy of a GPT was.)
        let loader = match &t.table {
            Some(Table::Gpt { gpt, .. }) => gpt.primary_ok,
            _ => true,
        };
        let bare = here.is_empty() || !loader;
        here.iter()
            .chain(&gone)
            .filter(|p| p.start.is_some() || bare || !p.holds.is_empty())
            .flat_map(|p| self.judge(p, &disks))
            .collect()
    }

    /// What there is to ask about P, on a target that is DISKS.
    fn judge<'t>(&self, p: &Place<'t>, disks: &[&Disk]) -> Vec<Found<'a, 't>> {
        let there = self.there(p, disks);
        let all = match p.holds.is_empty() {
            true => self.unrecognised(p, &there),
            false => self.recognised(p, &there),
        };
        let made = |is: &Is<'_>| {
            let its = there.iter().filter(|d| self.makes(d));
            its.into_iter().any(|d| match is {
                Is::It(_, dev) => *dev == d.name,
                Is::On(_, x) => same(content(d.d), x),
                Is::New(_) => false,
            })
        };
        let found = |is| Found {
            t: p.t,
            name: p.name.clone(),
            at: p.at.clone(),
            made: made(&is),
            is,
        };
        all.into_iter().map(found).collect()
    }

    /// Whether load makes what D held anew, in the same place and with the
    /// same UUID.  (A FAT without files, as it makes one, isn't asked about.)
    fn makes(&self, d: &Dev<'_>) -> bool {
        let its = d.d.get("content").filter(|c| !matches!(ty(c), "" | "vfat"));
        its.is_some_and(|c| !cant_make(c)) && !not_made(self.layout, d.name)
    }

    /// What of P's content no backup has, where THERE was.
    fn recognised(&self, p: &Place<'_>, there: &[&Dev<'a>]) -> Vec<Is<'a>> {
        let known: Vec<_> = p.holds.iter().map(|x| self.known(x, there)).collect();
        // (The dump has only the types of what is behind the first.)
        let old = |x: &Value| {
            known[0].iter().any(|d| {
                let others = content(d.d).arr_at(&["other_signatures"]);
                others.iter().any(|o| o.as_str() == Some(ty(x)))
            })
        };
        let (mut out, mut new) = (Vec::new(), None);
        for (x, its) in p.holds.iter().zip(&known) {
            if p.is_empty(x) {
                continue;
            }
            for d in its {
                for n in self.things_on(d) {
                    let itself = self.things[n].devs.contains(&d.name);
                    out.push(if itself {
                        Is::It(n, d.name)
                    } else {
                        Is::On(n, x.clone())
                    });
                }
            }
            if its.is_empty() && !old(x) {
                new.get_or_insert_with(|| x.clone());
            }
        }
        out.extend(new.map(|x| Is::New(Some(x))));
        out
    }

    /// The same where a probe finds nothing on P.
    fn unrecognised(&self, p: &Place<'_>, there: &[&Dev<'a>]) -> Vec<Is<'a>> {
        if p.is_blank() || p.is_as_it_should_be() {
            return Vec::new();
        }
        let head = p.head();
        // Nor did one at the backup on these.
        let its = there.iter().filter(|d| content(d.d).is_null());
        let things: BTreeSet<usize> = its.clone().flat_map(|d| self.things_on(d)).collect();
        if !things.is_empty() {
            return things.into_iter().map(|n| Is::On(n, Value::Null)).collect();
        }
        // The backup has its bytes, or what was over it: a file system, or
        // swap with a random key, which is no more than random bytes.
        let random = || {
            let start = &head[..head.len().min(4096)];
            !start.is_empty() && !start.windows(8).any(is_zero)
        };
        let kept = |d: &&Dev<'_>| {
            has(d.d, &["esp_image", "raw_partition", "mounted_at"])
                || has(d.d, &["holders"]) && random()
        };
        if p.within || its.clone().any(kept) {
            return Vec::new();
        }
        vec![Is::New((!head.is_empty()).then_some(Value::Null))]
    }

    /// The question about T, which is, or what it was on is, at each of FOUND.
    fn question(&self, t: &Thing<'_>, found: &[&Found<'_, '_>]) -> Problem {
        let dataset = t.devs.is_empty();
        // (That of a pool's or an array's devices which is there.)
        let name = found.iter().find_map(|f| {
            let Is::It(_, dev) = f.is else { return None };
            let nth = t.devs.iter().position(|d| *d == dev)?;
            t.all.get(nth)
        });
        let name = name.unwrap_or(&t.all[0]);
        let fstab = self.layout.arr(&["storage", "fstab"]).iter().find(|e| {
            let of = if dataset { "spec" } else { "resolves_to" };
            e.get_str(of) == Some(t.devs.first().map_or(&*t.all[0], |d| d))
        });
        let file = fstab.and_then(|e| e.get_str("file"));
        let line = file.map_or(String::new(), |f| format!(" ({f} in fstab)"));
        let datasets = self.layout.arr(&["storage", "zfs", "tools", "datasets"]);
        let set = |name: &str| {
            let mut its = datasets.iter().filter(|_| dataset);
            its.find(|d| d.get_str("name") == Some(name))
        };
        let at = set(&t.all[0]).and_then(|d| d.get_str("mountpoint"));
        // (An old boot environment's `/` isn't the restored system's.)
        let mount = file.or(at.filter(|at| at.starts_with('/') && at.len() > 1));
        let its = what(t.held);
        let places = list(found.iter().map(|f| f.at.clone()));
        let is = match &found[0].is {
            Is::On(_, x) if x.is_null() => format!(
                "something bko-holt doesn't recognise{line} is {places} right now, where it was"
            ),
            Is::On(_, x) => {
                let its = match (its.is_empty(), dataset) {
                    (true, true) => line,
                    (true, false) => {
                        format!(", with something in it that bko-holt doesn't recognise{line}")
                    }
                    _ => format!(", with its {its}{line} in it"),
                };
                let on = words(ty(x)).trim_end_matches(" member");
                format!("the {on} it was on is {places} right now{its}")
            }
            _ => format!("its {its}{line} is {places} right now"),
        };
        // (How much one with no file in it references depends on its pool.)
        let sized = |name: &String| {
            let n = set(name)?.get_u64("referenced")?;
            let maybe = if n > 1 << 20 { "" } else { ": maybe empty" };
            Some(format!("{name} ({}{maybe})", human(n)))
        };
        let first = t.all.iter().take(NAMED);
        let mut all = list(first.map(|x| sized(x).unwrap_or_else(|| x.clone())));
        if t.all.len() > NAMED {
            all = format!("{all} and {} more", t.all.len() - NAMED);
        }
        let them = if t.all.len() > 1 { "them" } else { "it" };
        let or = match found.iter().all(|f| f.made) {
            true => ", or the empty one that an earlier restore made there",
            false => "",
        };
        let text = format!(
            "{name}: {is}, and bko-backup left it out, so no backup has it: this may be its only copy{or}, and the restore would erase it and bring {all} back EMPTY; copy off what it holds before restoring onto {}, or give --accept-empty {} to restore without {them}",
            list(found.iter().map(|f| f.t.path())),
            shell_quote(name)
        );
        let p = Problem::new(ProblemCode::OnlyCopy, text)
            .with("dev", name.as_str())
            .with("target", found[0].t.b.name.as_str())
            .with("type", if dataset { "zfs" } else { ty(t.held) })
            .with("mount", mount.unwrap_or_default())
            .with("by", "setup");
        match t.all.len() - 1 {
            more if dataset && more > 0 => p.with("more", more),
            _ => p,
        }
    }
}

/// Whether DEVS has disk D or a partition of it.
fn on_disk(d: &Disk, devs: &BTreeSet<&str>) -> bool {
    devs.contains(&*d.name) || d.parts.iter().any(|p| devs.contains(&*p.name))
}

/// Something on target T that has to be asked about: AT, in a sentence, and
/// NAME, what `--accept-empty` calls what no backup knows there.
struct Found<'a, 't> {
    t: &'t TargetDisk,
    name: String,
    at: String,
    is: Is<'a>,
    /// An earlier restore may have made it.
    made: bool,
}

enum Is<'a> {
    /// One of the things left out, by the device that this is.
    It(usize, &'a str),
    /// What one was in or on, which holds this, or null, as then, where
    /// nothing is recognised.
    On(usize, Value),
    /// Something else, the same; none where it can't be read.
    New(Option<Value>),
}

/// A part of target T, or, with no START, all of it.
struct Place<'t> {
    t: &'t TargetDisk,
    name: String,
    at: String,
    /// The byte of T it begins at.
    start: Option<u64>,
    len: u64,
    /// Its type, of a partition.
    ptype: Option<String>,
    /// It is at FROM in F; None can't be read.
    f: Option<FileSource>,
    from: u64,
    /// What a probe finds on it.
    holds: Vec<Value>,
    /// It is in something that begins before it, of which what isn't
    /// recognised here may be a part.
    within: bool,
    /// What of it isn't its own but a place's in it, or a table, each from a
    /// byte of it on, and how many.
    others: Vec<(u64, u64)>,
}

impl<'t> Place<'t> {
    /// All of T.
    fn whole(sys: &Sys, t: &'t TargetDisk) -> Self {
        Self {
            t,
            name: t.path(),
            at: format!("on {}", t.path()),
            start: None,
            len: t.b.size_bytes,
            ptype: None,
            f: sys.open_dev(&t.path()),
            from: 0,
            holds: Vec::new(),
            within: false,
            others: Vec::new(),
        }
    }

    fn probed(mut self) -> Self {
        let found = |f: OffsetSource<'_>| -> Vec<Value> {
            let all = crate::probe::probe_all(&f);
            // (No dump has that.)
            let more = crate::probe::bitlocker(&f).filter(|_| all.is_empty());
            all.iter().map(Content::to_json).chain(more).collect()
        };
        self.holds = self.bytes().map(found).unwrap_or_default();
        self
    }

    fn bytes(&self) -> Option<OffsetSource<'_>> {
        Some(OffsetSource {
            inner: self.f.as_ref()?,
            start: self.from,
            len: self.len,
        })
    }

    /// How many of a disk's first bytes are its table's, also when only the
    /// signatures of that were wiped, and, behind an MBR, GRUB's, which go on
    /// to the partition at FIRST.
    fn table(&self, first: Option<u64>) -> u64 {
        let Some(f) = self.bytes() else {
            return 0;
        };
        // (A GPT's revision, and the size of its header, which is in the
        // second sector: here they may have another size.)
        let gpt = |unit: &u64| f.read_at(unit + 8, 8) == [0, 0, 1, 0, 92, 0, 0, 0];
        if let Some(unit) = [512, 4096].into_iter().find(gpt) {
            return 2 * unit + 128 * 128;
        }
        let grub = grub_core_present(&f, 1, unit(self.t));
        first.filter(|_| grub).unwrap_or(512)
    }

    /// Its first bytes, as many as load wipes; none if they can't be read.
    fn head(&self) -> Vec<u8> {
        let Some(f) = &self.f else {
            return Vec::new();
        };
        let len = ZERO_HEAD
            .min(self.len)
            .min(f.size().saturating_sub(self.from));
        let len = usize::try_from(len).unwrap_or(usize::MAX);
        let mut head = f.read_at(self.from, len);
        if head.len() < len {
            return Vec::new();
        }
        for (at, n) in &self.others {
            let to = |x: u64| usize::try_from(x).map_or(len, |x| x.min(len));
            head[to(*at)..to(at.saturating_add(*n))].fill(0);
        }
        head
    }

    /// Whether nothing is on it yet.
    fn is_blank(&self) -> bool {
        let head = self.head();
        self.holds.is_empty() && !head.is_empty() && is_zero(&head)
    }

    /// Whether it is a partition that nothing recognised is to be on.
    fn is_as_it_should_be(&self) -> bool {
        let is = |t: &String| NOTHING_TO_BACK_UP.iter().any(|x| x.eq_ignore_ascii_case(t));
        self.ptype.as_ref().is_some_and(is)
    }

    /// Whether X, which is on it, is swap or a FAT without files, as one an
    /// earlier restore made anew is: nothing puts any into it.  Not one whose
    /// root directory can't be read.
    fn is_empty(&self, x: &Value) -> bool {
        let root = |f: OffsetSource<'_>| {
            let v = crate::fatfs::Volume::open(&f);
            v.and_then(|v| v.read_dir(None)).is_ok_and(|d| d.is_empty())
        };
        ty(x) == "swap" || ty(x) == "vfat" && self.bytes().is_some_and(root)
    }

    /// Whether a probe finds more than that on it.
    fn has_something(&self) -> bool {
        self.holds.iter().any(|x| !self.is_empty(x))
    }
}

/// The bytes of one of T's sectors.
fn unit(t: &TargetDisk) -> u64 {
    t.b.logical_block_size.max(512)
}

/// The partitions T's own table has, but for those that only hold others,
/// each with its number, start and length in bytes.
fn entries(t: &TargetDisk) -> Vec<(u32, u64, u64)> {
    let Some(table) = &t.table else {
        return Vec::new();
    };
    // (A file system's boot sector ends as an MBR does.  This is how the
    // kernel tells them apart.)
    if let Table::Mbr(m) = table {
        if m.parts.iter().any(|p| !matches!(p.boot_flag, 0 | 0x80)) {
            return Vec::new();
        }
    }
    let unit = unit(t);
    let bytes = |(n, start, len): (u32, u64, u64)| {
        let (start, len) = (start.checked_mul(unit)?, len.saturating_mul(unit));
        (start > 0 && start < t.b.size_bytes).then_some((n, start, len))
    };
    let all = table.extents().into_iter();
    all.filter(|(n, ..)| !holds_others(t, *n))
        .filter_map(bytes)
        .collect()
}

/// Whether partition N of T is an MBR's extended one, or its one over a GPT.
fn holds_others(t: &TargetDisk, n: u32) -> bool {
    let Some(Table::Mbr(m)) = &t.table else {
        return false;
    };
    let is = |p: &MbrPart| p.number == n && (p.is_extended() || p.ptype == 0xee);
    m.parts.iter().any(is)
}

/// Where the tables of T's logical partitions are, each a sector: the first
/// is where the extended one begins.
fn tables(t: &TargetDisk) -> Vec<u64> {
    let Some(Table::Mbr(m)) = &t.table else {
        return Vec::new();
    };
    let at = |p: &MbrPart| if p.is_extended() { p.start } else { p.table };
    let all = m.parts.iter().map(at).filter(|at| *at > 0);
    all.filter_map(|at| at.checked_mul(unit(t))).collect()
}

/// The partitions of T, the target of OWN: those the kernel shows, and those
/// only its table has (something here has the disk: a multipath mapping, an
/// array).
fn partitions<'t>(layout: &Layout, sys: &Sys, own: &Disk, t: &'t TargetDisk) -> Vec<Place<'t>> {
    let ptype = |n: u32| {
        let p = t.table.as_ref()?.partition_json(n, unit(t))?.build();
        p.get_str("type").map(str::to_string)
    };
    // It is in the disk, too, when it has no node of its own to open.
    let place = |name: String, n: Option<u32>, start: u64, len: u64| Place {
        at: format!("on {name}"),
        name,
        start: Some(start),
        from: start,
        len,
        ptype: n.and_then(ptype),
        ..Place::whole(sys, t)
    };
    let mut out: Vec<Place<'_>> = Vec::new();
    let others = |b: &&BlockDev| b.partition_number.is_some_and(|n| holds_others(t, n));
    for b in t.parts.iter().filter(|b| !others(b)) {
        let start = b.start_sectors.unwrap_or_default().saturating_mul(512);
        let mut p = place(b.dev_path(), b.partition_number, start, b.size_bytes);
        if let Some(f) = sys.open_dev(&p.name) {
            (p.from, p.len) = (0, f.size());
            p.f = Some(f);
        }
        out.push(p);
    }
    for (n, start, len) in entries(t) {
        if out.iter().all(|p| p.start != Some(start)) {
            let name = part_node(layout, own, &t.b.name, n);
            out.push(place(name, Some(n), start, len));
        }
    }
    out.into_iter().map(Place::probed).collect()
}

/// Where none of T's partitions, HERE, is any more, or a blank one, but one
/// of DISKS' was: what that held may still be there, above all when T's table
/// is gone.
fn lost<'t>(sys: &Sys, t: &'t TargetDisk, here: &[Place<'_>], disks: &[&Disk]) -> Vec<Place<'t>> {
    let mut out: Vec<Place<'_>> = Vec::new();
    for (d, p) in disks
        .iter()
        .flat_map(|d| d.parts.iter().map(move |p| (d, p)))
    {
        let Some(at) = p.start_lba.checked_mul(d.sector_size) else {
            continue;
        };
        let has = |x: &Place<'_>| {
            let within = |s: u64| s < at && at - s < x.len && !x.is_blank();
            x.start.is_some_and(|s| s == at || within(s))
        };
        let known = out.iter().any(|x| x.start == Some(at));
        if at >= t.b.size_bytes || known || here.iter().any(has) {
            continue;
        }
        let next = here.iter().filter_map(|x| x.start).filter(|s| *s > at);
        let end = next.min().unwrap_or(t.b.size_bytes);
        let (n, disk) = (at / unit(t), t.path());
        // (An extended one has only a table of its own.)
        let sectors = if p.extended { 1 } else { p.sectors };
        let place = Place {
            name: format!("{disk}:{n}"),
            at: format!("at sector {n} of {disk}"),
            start: Some(at),
            from: at,
            len: sectors.saturating_mul(d.sector_size).min(end - at),
            ptype: Some(p.ptype.clone()),
            ..Place::whole(sys, t)
        };
        out.push(place.probed());
    }
    out
}

/// Whether DEV was left out and load makes nothing on it, though the layout
/// has its `content`: a container or a member that nothing in the layout is
/// in.  A finished restore has none on it (status.rs).
pub(super) fn not_made(layout: &Layout, dev: &str) -> bool {
    let over = |sect: &str| {
        let on = |d: &Value| {
            d.get_str("name")
                .is_some_and(|n| layout.slaves(n).iter().any(|x| x == dev))
        };
        layout.arr(&["storage", sect]).iter().any(on)
    };
    layout
        .device(dev)
        .and_then(held)
        .is_some_and(|c| matches!(ty(c), "crypto_LUKS" | "linux_raid_member" | "LVM2_member"))
        && !over("md_arrays")
        && !over("dm_devices")
        && !in_group(layout, dev)
}

/// Whether DEV is a physical volume of one of LAYOUT's volume groups.
fn in_group(layout: &Layout, dev: &str) -> bool {
    layout
        .arr(&["storage", "lvm", "volume_groups"])
        .iter()
        .flat_map(|g| g.arr_at(&["physical_volumes"]))
        .any(|p| p.get_str("device") == Some(dev))
}

/// Type TY in words.
fn words(ty: &str) -> &str {
    match ty {
        "crypto_LUKS" => "LUKS container",
        "BitLocker" => "BitLocker volume",
        "linux_raid_member" => "md array member",
        "LVM2_member" => "LVM physical volume",
        "zfs_member" => "ZFS pool",
        "geli" => "GELI container",
        ty => ty,
    }
}

/// Content C in words, with its label; none for what isn't recognised.
fn what(c: &Value) -> String {
    let ty = words(ty(c));
    match c.get_str("label").filter(|l| !l.is_empty()) {
        Some(l) => format!("{ty} \"{l}\""),
        None => ty.to_string(),
    }
}

/// XS, each once, in a sentence.
fn list(xs: impl IntoIterator<Item = String>) -> String {
    let mut out: Vec<String> = Vec::new();
    for x in xs {
        if !out.contains(&x) {
            out.push(x);
        }
    }
    out.join(", ")
}

/// How many of a pool's datasets a question names.
const NAMED: usize = 5;

/// The question about X, which no backup knows, at each of FOUND.
fn new_question(found: &[&Found<'_, '_>], x: Option<&Value>) -> Problem {
    let places = list(found.iter().map(|f| f.at.clone()));
    let it = format!("what is {places} right now");
    let cant_tell = "so it can't tell whether the backup has it";
    let is = match x.map(what) {
        None => format!("bko-holt can't read {it}, {cant_tell}"),
        Some(what) if what.is_empty() => format!("bko-holt doesn't recognise {it}, {cant_tell}"),
        Some(what) => format!("the backup doesn't have {it} ({what})"),
    };
    let (name, t) = (&found[0].name, &found[0].t);
    let text = format!(
        "{name}: {is}: this may be its only copy, and the restore would erase it; copy off what it holds before restoring onto {}, or give --accept-empty {} to restore all the same",
        list(found.iter().map(|f| f.t.path())),
        shell_quote(name)
    );
    Problem::new(ProblemCode::OnlyCopy, text)
        .with("dev", name.as_str())
        .with("target", t.b.name.as_str())
        .with("type", x.map_or("", ty))
        .with("mount", "")
        .with("by", "found")
}

/// A plan problem for each thing that no backup has on one of ERASED, the
/// source's disks and the targets of theirs that this run makes something
/// anew on (GIVEN is the layout as the backup has it, LAYOUT the one this run
/// makes), unless `--accept-empty` names it, or one of the plan's PROBLEMS
/// asks about it.
pub(crate) fn problems(
    given: &Layout,
    layout: &Layout,
    opts: &Options,
    sys: &Sys,
    system: &System,
    erased: impl FnOnce() -> Vec<(String, String)>,
    problems: &[Problem],
) -> Vec<Problem> {
    let Some(source) = Source::of(given).filter(|_| sys.privileged) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for (src, t) in &erased() {
        let (Some(own), Some(made), Some(t)) = (given.disk(src), layout.disk(src), system.disk(t))
        else {
            continue;
        };
        if !target::load_wrote(layout, made, t, sys) {
            found.extend(source.found(sys, own, t));
        }
    }
    // (Those that --accept-empty answers.  No other `only_copy` is about
    // something left out.)
    let asks = |p: &&Problem| {
        use ProblemCode::{FsUnrecognised, LvUnread, ZfsNotImported, ZfsStalePool};
        matches!(
            p.code,
            FsUnrecognised | LvUnread | ZfsNotImported | ZfsStalePool
        )
    };
    let asked = problems
        .iter()
        .filter(asks)
        .filter_map(|p| p.str_field("dev").or_else(|| p.str_field("lv")));
    let accepted = opts.accept_empty.iter().map(String::as_str);
    let names: Vec<&str> = accepted.chain(asked).collect();
    let mut out = Vec::new();
    for (n, t) in source.things.iter().enumerate() {
        let mut its: Vec<&Found<'_, '_>> = found
            .iter()
            .filter(|f| matches!(f.is, Is::It(m, _) | Is::On(m, _) if m == n))
            .collect();
        its.sort_by_key(|f| matches!(f.is, Is::On(..)));
        if !its.is_empty() && !names.iter().any(|x| source.named(t, x)) {
            out.push(source.question(t, &its));
        }
    }
    let mut done: Vec<(&str, &str)> = Vec::new();
    for f in &found {
        let Is::New(x) = &f.is else {
            continue;
        };
        // (One for all the members of one array, pool or group.)
        let one = x.as_ref().and_then(member_of);
        if one.is_some_and(|one| done.contains(&one)) {
            continue;
        }
        done.extend(one);
        let with = |o: &&Found<'_, '_>| {
            let its = |y: &Value| one.is_some() && member_of(y) == one;
            std::ptr::eq(*o, f) || matches!(&o.is, Is::New(Some(y)) if its(y))
        };
        if !names.contains(&f.name.as_str()) {
            let all: Vec<&Found<'_, '_>> = found.iter().filter(with).collect();
            out.push(new_question(&all, x.as_ref()));
        }
    }
    out
}

impl Builder<'_> {
    /// Whether --accept-empty's NAME is something left out, or a place on a
    /// target, whatever is there by now.
    pub(super) fn accepts_left_out(&self, name: &str) -> bool {
        let Some(source) = Source::of(self.layout) else {
            return false;
        };
        let place = |t: &String| {
            let place = name
                .strip_prefix("/dev/")
                .and_then(|n| n.strip_prefix(&**t));
            place.is_some_and(|p| p.chars().all(|c| c.is_ascii_alphanumeric() || c == ':'))
        };
        source.things.iter().any(|t| source.named(t, name))
            || self.names.mapping.pairs.iter().any(|(_, t)| place(t))
    }

    /// A note for each disk, partition or volume left out that the layout
    /// has no `content` for: load makes nothing on it.  And for each on a
    /// mapping that load doesn't make (a multipath disk's).
    pub(super) fn left_out_notes(&mut self) {
        let Some(source) = Source::of(self.layout) else {
            return;
        };
        for d in source.devs {
            let Some(held) = d.left_out() else {
                continue;
            };
            let made = self.names.dev(d.name).is_some();
            let restored = |x: &String| self.names.dev(x).is_some();
            let lost = d.list == "dm_devices" && self.disks_under(d.name).iter().any(restored);
            let bare = d.d.get("content").is_none_or(Value::is_null);
            if (made && !bare) || (!made && !lost) {
                continue;
            }
            let out = match what(held) {
                its if its.is_empty() => {
                    "bko-backup left it out, and bko-holt recognises nothing on it".into()
                }
                its => format!("bko-backup left out its {its}"),
            };
            let kind = match d.list {
                _ if d.is_partition() => "partition",
                "disks" => "disk",
                _ => "volume",
            };
            let then = if made {
                format!("nothing is made there, and it comes back as an empty {kind}")
            } else {
                format!("load doesn't make {}, so it doesn't come back", d.name)
            };
            self.notes.push(format!("{}: {out}: {then}", d.called()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::MemSource;
    use crate::json::parse;
    use crate::parttable::build::{GptSpec, mbr_entry, write_gpt};
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    /// A layout with that in its `storage`.
    fn layout(storage: &str) -> Layout {
        let os = r#""os": {"id": "debian", "version_id": "13"}"#;
        let v = format!(r#"{{"format": "bko-holt", "schema": 1, {os}, "storage": {{{storage}}}}}"#);
        Layout::from_json(parse(&v).unwrap()).unwrap()
    }

    /// Device NAME, left out, with CONTENT.
    fn dev(name: &str, content: &str, more: &str) -> String {
        format!(r#"{{"name": "{name}", "left_out": true, "content": {content}{more}}}"#)
    }

    /// One question for all the devices of a group, an array, a pool or a
    /// file system, and one for a pool's datasets, without what goes with
    /// one of them.  Each by a name that nothing else has.
    #[test]
    fn what_a_question_is_about() {
        let content =
            |ty: &str, id: &str, more: &str| format!(r#"{{"type": "{ty}", "uuid": "{id}"{more}}}"#);
        let two = [
            ("linux_raid_member", "a", ""),
            ("zfs_member", "900", ""),
            ("LVM2_member", "", r#", "vg_uuid": "g""#),
            ("btrfs", "b", r#", "num_devices": 2"#),
            ("bcachefs", "c", r#", "nr_devices": 2"#),
            // A copy, by dd.
            ("btrfs", "d", r#", "num_devices": 1"#),
        ];
        let disk = |sd: &str| {
            let part = |(n, (ty, id, more)): (usize, &(&str, &str, &str))| {
                let id = if id.is_empty() { sd } else { id };
                dev(&format!("{sd}{n}"), &content(ty, id, more), "")
            };
            let parts: Vec<String> = (1..).zip(&two).map(part).collect();
            // Its old signature; and a pool has that name, too.
            let more = format!(
                r#", "partitions": [{}, {{"name": "{sd}9", "holders": ["md127"]}}]"#,
                parts.join(", ")
            );
            dev(sd, &content("ext4", "old", ""), &more)
        };
        let ext4 = content("ext4", "e", "");
        let link = |l: &str| format!(r#", "links": ["/dev/{l}"]"#);
        let mapping = |name: &str, on: &str, more: &str| {
            format!(r#", "slaves": ["{on}"], "dm": {{"dm_name": "{name}"{more}}}"#)
        };
        let volume = r#", "vg": "tank", "lv": "vm", "lv_layer": null"#;
        let set = |name: &str| format!(r#"{{"name": "{name}", "left_out": true}}"#);
        let l = layout(&format!(
            r#""disks": [{}, {}, {}, {}], "md_arrays": [{}, {}, {}], "dm_devices": [{}, {}, {}, {}],
               "lvm": {{"volume_groups": [
                 {{"name": "shut", "physical_volumes": [{{"device": "sda3"}}, {{"device": "sdb3"}}], "logical_volumes": [{{"name": "old"}}]}},
                 {{"name": "tank", "physical_volumes": [{{"device": "sda9"}}, {{"device": "sdb9"}}], "logical_volumes": [{{"name": "vm"}}]}}]}},
               "zfs": {{"tools": {{"datasets": [{}], "imported_pools": [{{"name": "tank", "properties": {{"guid": "7"}}}}]}},
                 "pools_from_labels": [{{"name": "tank0", "pool_guid": 7, "member_devices": ["md127", "sda1"]}},
                   {{"name": "tank", "pool_guid": 8, "member_devices": ["sda6"]}}]}}"#,
            disk("sda"),
            disk("sdb"),
            dev("zd0", &ext4, &link("zvol/my+tank/vm")),
            // (It goes with tank/a.)
            dev("zd16", &ext4, &link("zvol/tank/a/disk")),
            dev("md0", &ext4, &link("md/0")),
            dev(
                "md127",
                &ext4,
                &format!(r#"{}, "slaves": ["sda9", "sdb9"]"#, link("md/data"))
            ),
            format!(
                r#"{{"name": "md1", "slaves": ["sda7"], "partitions": [{}]}}"#,
                dev("md1p1", &ext4, "")
            ),
            dev("dm-0", &ext4, &mapping("vault", "zd16", "")),
            dev("dm-1", &ext4, &mapping("tank-vm", "sda9", volume)),
            dev("dm-2", &ext4, &mapping("in-vault", "dm-0", "")),
            dev("dm-3", &ext4, &mapping("in-that", "dm-2", "")),
            [
                "tank/vm",
                "tank/a",
                "tank/a/b",
                "shut/old",
                "sda9",
                "md127",
                "mapper/vault"
            ]
            .map(set)
            .join(", "),
        ));
        let source = Source::of(&l).unwrap();
        let all: Vec<String> = source.things.iter().map(|t| t.all.join(", ")).collect();
        assert_eq!(
            all,
            [
                "zfs:tank/vm, tank/a",
                "zfs:shut/old",
                "zfs:sda9",
                "zfs:md127",
                "zfs:mapper/vault",
                "sda1, sdb1",
                "sda2, sdb2",
                "sda3, sdb3",
                "sda4, sdb4",
                "sda5, sdb5",
                "sda6",
                "sdb6",
                "my tank/vm",
                "md0",
                "md/data",
                "md1p1",
                "mapper/vault",
                "tank/vm",
                "mapper/in-vault",
                "mapper/in-that",
            ]
        );
        // All that may answer the one about a closed group: load asks about
        // each of its volumes.  A pool's has one name.
        let answers = |n: usize| {
            let names = [
                "sda3",
                "sdb3",
                "shut/old",
                "zfs:tank/vm",
                "tank/a",
                "tank/vm",
                "dm-1",
            ];
            let its = |x: &&str| source.named(&source.things[n], x);
            names.into_iter().filter(its).collect::<Vec<_>>()
        };
        assert_eq!(answers(7), ["sda3", "sdb3", "shut/old"]);
        assert_eq!(answers(0), ["zfs:tank/vm"]);
        assert_eq!(answers(17), ["tank/vm", "dm-1"]);
        // It is lost with any device it is on: a volume with each of its
        // group's.
        let on = |n: usize| source.things[n].on.iter().copied().collect::<Vec<_>>();
        // (A pool by its GUID, whatever its labels call it, and without a
        // member that the array under it runs without.)
        assert_eq!(on(0), ["md127", "sda9", "sdb9"]);
        assert_eq!(on(5), ["sda1", "sdb1"]);
        assert_eq!(on(15), ["md1", "md1p1", "sda7"]);
        assert_eq!(on(17), ["dm-1", "sda9", "sdb9"]);
        let stack = ["dm-0", "dm-2", "dm-3", "md127", "sda9", "sdb9", "zd16"];
        assert_eq!(on(19), stack);
    }

    /// What was left out on all of a disk is a thing of its own, but beside a
    /// partition in use, or one with what the backup has.
    #[test]
    fn what_is_an_old_signature() {
        let its = |part: &str| {
            let d = format!(
                r#"{{"left_out": {{"type": "bcache"}}, "partitions": [{{"name": "sda1"}}, {part}]}}"#
            );
            let d = parse(&d).unwrap();
            let dev = Dev {
                name: "sda",
                d: &d,
                whole: &d,
                list: "disks",
            };
            dev.left_out().map(ty) == Some("bcache")
        };
        for part in [
            r#"{"content": null, "holders": [], "mounted_at": []}"#,
            r#"{"content": {"type": "swap"}}"#,
            // (Nothing is on it.)
            r#"{"content": {"type": "vfat"}}"#,
            r#"{"content": {"type": "ext4"}, "left_out": true}"#,
            r#"{"content": null, "left_out": true, "mounted_at": ["/mnt"]}"#,
        ] {
            assert!(its(part), "{part}");
        }
        for part in [
            r#"{"content": {"type": "zfs_member"}}"#,
            r#"{"content": {"type": "vfat"}, "mounted_at": ["/boot/efi"]}"#,
            r#"{"content": {"type": "swap"}, "holders": ["dm-0"]}"#,
            r#"{"content": null, "raw_partition": {"why": "usr"}}"#,
            r#"{"content": {"type": "vfat"}, "esp_image": [{"offset": 0}]}"#,
        ] {
            assert!(!its(part), "{part}");
        }
    }

    /// Target vda, and what the machine has: IMG on it.
    fn target(img: &[u8]) -> (Tree, Sys, TargetDisk) {
        let tree = Tree::new("left-out-target");
        tree.file("/dev/vda", img);
        let sys = Sys::new(tree.root(), Box::new(FakeRunner::default()), true);
        let b = BlockDev {
            name: "vda".into(),
            size_bytes: img.len() as u64,
            ..BlockDev::default()
        };
        let t = TargetDisk {
            b,
            parts: vec![],
            table: None,
            signatures: vec![],
            uuids: vec![],
            in_use: vec![],
            hard_use: vec![],
            boot_medium: false,
            holds_root: false,
            mounted: vec![],
        };
        (tree, sys, t)
    }

    /// A disk whose first bytes can't all be read isn't a blank one.
    #[test]
    fn what_cant_be_read_isnt_blank() {
        let (tree, sys, t) = target(&vec![0; 5 << 20]);
        let whole = Place::whole(&sys, &t);
        assert!(whole.is_blank());
        // (A read ends at a bad sector as it does here.)
        let file = std::fs::File::options()
            .write(true)
            .open(tree.p("/dev/vda"));
        file.unwrap().set_len(3 << 20).unwrap();
        assert!(!whole.is_blank() && whole.head().is_empty());

        std::fs::remove_file(tree.p("/dev/vda")).unwrap();
        let l = layout(
            r#""disks": [{"name": "sda", "size_bytes": 5242880, "content": {"type": "ext4", "uuid": "1"}, "left_out": true}]"#,
        );
        assert_eq!(says(&l, &sys, &t), ["/dev/vda can't be read"]);

        // (That isn't random bytes, as swap with a random key is.)
        let (_tree, sys, mut t) = target(&vec![0; 1 << 20]);
        t.b.size_bytes = 5 << 20;
        let l = layout(
            r#""disks": [{"name": "sda", "size_bytes": 5242880, "partitions": [
                {"name": "sda1", "number": 1, "start_lba": 2048, "sectors": 2048, "type": "0x83", "content": null, "left_out": true},
                {"name": "sda2", "number": 2, "start_lba": 4096, "sectors": 2048, "type": "0x83", "content": null, "holders": ["dm-0"]}]}]"#,
        );
        assert_eq!(
            says(&l, &sys, &t),
            [
                "/dev/vda:2048 was under it: ",
                "/dev/vda:4096 can't be read"
            ]
        );
    }

    /// Which of the source's disks a target is: those with its serial
    /// number, else with its table's identifier, else with something that is
    /// on it; and where nothing tells, the one it is the target of, if that
    /// is as large.
    #[test]
    fn which_disk_it_is() {
        const A: &str = "aaaaaaaa-0000-4000-8000-00000000000a";
        const B: &str = "bbbbbbbb-0000-4000-8000-00000000000b";
        const ANOTHER: &str = "cccccccc-0000-4000-8000-00000000000c";
        let befs = r#"{"type": "befs", "uuid": null}"#;
        let pv = r#"{"type": "LVM2_member", "vg_uuid": "Yb3kFa-0Pz1-AbCd-EfGh-IjKl-MnOp-QrStUv"}"#;
        let disk = |name: &str, more: &str, start: u32, content: &str| {
            format!(
                r#"{{"name": "{name}", "size_bytes": 8388608, {more}, "partitions": [
                    {{"name": "{name}1", "number": 1, "start_lba": {start}, "sectors": 1024, "type": "0x83", "content": {content}}}]}}"#
            )
        };
        let guid =
            |key: &str, id: &str| format!(r#""{key}": {{"type": "gpt", "disk_guid": "{id}"}}"#);
        let table = guid("partition_table", &A.to_uppercase());
        let l = layout(&format!(
            r#""disks": [{}, {}, {}]"#,
            disk("sda", &format!(r#""serial": "S1", {table}"#), 2048, befs),
            // (Its table is one that load doesn't make.)
            disk(
                "sdb",
                &guid("left_out_table", B),
                6144,
                r#"null, "left_out": true"#
            ),
            disk("sdc", r#""logical_sector_size": 4096"#, 512, pv),
        ));
        let source = Source::of(&l).unwrap();
        let befs = crate::probe::bfs::sample::image("Haiku");
        let pv = &crate::probe::lvm::sample::pv(512, 1 << 20)[..512 * 1024];
        let part = (crate::parttable::MS_BASIC_DATA, A, 40, 1063, 0, "");
        for (serial, table, sectors, pieces, disks) in [
            ("S1", Some((B, 0)), 16384, &[][..], &["sda"][..]),
            ("", Some((A, 0)), 16384, &[], &["sda"]),
            ("", Some((A, 1)), 9000, &[], &["sda"]),
            ("", Some((B, 0)), 16384, &[(2048, &befs[..])], &["sdb"]),
            // (On a partition, or where one was.)
            ("S2", Some((ANOTHER, 1)), 16384, &[(40, pv)], &["sdc"]),
            ("S2", Some((ANOTHER, 1)), 16384, &[(4096, pv)], &["sdc"]),
            ("", None, 16384, &[], &["sda"]),
            // (Of another size, with something that has no UUID; or another
            // disk by its table or number.)
            ("", None, 9000, &[(2048, &befs)], &[]),
            ("", Some((ANOTHER, 0)), 16384, &[], &["sda"]),
            ("", Some((ANOTHER, 1)), 16384, &[], &[]),
            ("S2", None, 16384, &[], &[]),
        ] {
            let mut img = vec![0; sectors * 512];
            for (at, bytes) in pieces {
                img[at * 512..at * 512 + bytes.len()].copy_from_slice(bytes);
            }
            let (_tree, sys, mut t) = target(&img);
            t.b.serial = Some(serial.into()).filter(|_| !serial.is_empty());
            t.table = table.and_then(|(disk_guid, parts)| {
                let mut img = vec![0; 1 << 20];
                let parts = vec![part; parts];
                write_gpt(&mut img, 512, &GptSpec { disk_guid, parts });
                crate::parttable::read_table(&MemSource(img), 512)
            });
            let here = partitions(&l, &sys, &l.disks[0], &t);
            let (its, left_out) = source.disks(&sys, &l.disks[0], &t, &here);
            let names: Vec<&str> = its.iter().map(|d| &*d.name).collect();
            assert_eq!(names, disks, "{serial} {table:?} {sectors}");
            assert_eq!(left_out, matches!(table, Some((B, _))));
        }
    }

    /// The partitions an MBR has, in sectors of any size, and where the
    /// tables of the logical ones are.
    #[test]
    fn what_an_mbr_has() {
        for unit in [512, 4096] {
            let mut img = vec![0; 100 * unit];
            for (at, parts) in [
                (0, [(0x83, 10, 5), (0x0f, 20, 60)]),
                (20, [(0x83, 2, 8), (0x05, 30, 20)]),
                (50, [(0x83, 3, 7), (0, 0, 0)]),
            ] {
                for (n, (ty, start, len)) in parts.into_iter().enumerate() {
                    mbr_entry(&mut img[at * unit..][..512], n, 0, ty, start, len);
                }
            }
            let (_tree, _, mut t) = target(&img);
            t.b.logical_block_size = unit as u64;
            t.table = crate::parttable::read_table(&MemSource(img), unit as u64);
            let bytes = |x: u64| x * unit as u64;
            let parts = [(1, 10, 5), (5, 22, 8), (6, 53, 7)];
            assert_eq!(entries(&t), parts.map(|(n, s, l)| (n, bytes(s), bytes(l))));
            assert_eq!(tables(&t), [bytes(20), bytes(20), bytes(50)]);
        }
    }

    /// How much of a disk whose signatures were wiped is its table's: a
    /// GPT's by its header, behind an MBR what GRUB has there, else a sector.
    #[test]
    fn what_of_a_disk_is_its_table() {
        let gpt = |unit: usize| {
            let mut img = vec![0; 5 << 20];
            img[unit + 8..unit + 16].copy_from_slice(&[0, 0, 1, 0, 92, 0, 0, 0]);
            img
        };
        let grub = |unit: usize| {
            let mut img = vec![0; 5 << 20];
            let core = crate::bootcode::samples::grub2_diskboot_img();
            img[unit..unit + core.len()].copy_from_slice(&core);
            img
        };
        for (img, unit, bytes) in [
            (vec![0; 5 << 20], 512, 512),
            (gpt(512), 512, 1024 + 16384),
            (gpt(4096), 4096, 8192 + 16384),
            // (Through an adapter that shows sectors of another size.)
            (gpt(4096), 512, 8192 + 16384),
            (grub(512), 512, 1 << 20),
            (grub(4096), 4096, 1 << 20),
            (grub(4096), 512, 512),
        ] {
            let (_tree, sys, mut t) = target(&img);
            t.b.logical_block_size = unit;
            let whole = Place::whole(&sys, &t);
            assert_eq!(whole.table(Some(1 << 20)), bytes, "{unit} {bytes}");
        }
    }

    /// What there is to ask about on T, the target of L's first disk: where,
    /// and what it is.
    fn says(l: &Layout, sys: &Sys, t: &TargetDisk) -> Vec<String> {
        let source = Source::of(l).unwrap();
        let is = |f: &Found<'_, '_>| match &f.is {
            Is::It(_, dev) => format!("{} is {dev}", f.name),
            Is::On(_, x) => format!("{} was under it: {}", f.name, ty(x)),
            Is::New(None) => format!("{} can't be read", f.name),
            Is::New(Some(x)) => format!("{} is new: {}", f.name, ty(x)),
        };
        source.found(sys, &l.disks[0], t).iter().map(is).collect()
    }

    /// The same where PIECES are on it, each at a sector.
    fn asked(l: &Layout, pieces: &[(usize, &[u8])]) -> Vec<String> {
        let mut img = vec![0; 8 << 20];
        for (at, bytes) in pieces {
            img[at * 512..at * 512 + bytes.len()].copy_from_slice(bytes);
        }
        let (_tree, sys, mut t) = target(&img);
        t.table = crate::parttable::read_table(&MemSource(img), 512);
        says(l, &sys, &t)
    }

    /// A disk whose table has other partitions than the backup's, or none:
    /// what is where they were, and what lies between them.
    #[test]
    fn what_a_disk_holds_now() {
        let part = |n: u32, start: u32, ty: &str, more: &str| {
            format!(
                r#"{{"name": "sda{n}", "number": {n}, "start_lba": {start}, "sectors": 1024, "type": "{ty}"{more}}}"#
            )
        };
        let content = |ty: &str, id: &str, more: &str| {
            format!(r#", "content": {{"type": "{ty}", "uuid": "{id}"{more}}}"#)
        };
        let of = |disk: &str, parts: &[String]| {
            format!(
                r#"{{"name": "{disk}", "size_bytes": 8388608, "partition_table": {{"type": "dos", "disk_signature": "5eed0001"}}, "partitions": [{}]}}"#,
                parts.join(", ")
            )
        };
        let sda = [
            part(1, 2048, "0x83", r#", "left_out": true"#),
            part(
                2,
                4096,
                "0x83",
                &content(
                    "LVM2_member",
                    "Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff",
                    r#", "vg_uuid": "Yb3kFa-0Pz1-AbCd-EfGh-IjKl-MnOp-QrStUv", "other_signatures": ["ext4"]"#,
                ),
            ),
            part(3, 6144, "0x05", r#", "extended": true"#),
            part(5, 8192, "0x83", &content("ext4", "e", "")),
            // What the backup knows nothing of, and what it has the bytes of,
            // or what was over it.
            part(6, 9216, "0x83", ""),
            part(7, 10240, "0x41", ""),
            part(8, 11264, "0x83", r#", "raw_partition": {"why": "usr"}"#),
            part(9, 12288, "0xef", r#", "esp_image": [{"offset": 0}]"#),
            part(10, 13312, "0x83", r#", "mounted_at": ["/mnt/mac"]"#),
            part(11, 14336, "0xda", r#", "holders": ["dm-0"]"#),
            // (Haiku's has no UUID.)
            part(
                12,
                15360,
                "0xeb",
                r#", "content": {"type": "befs", "uuid": null}"#,
            ),
            // (On a target that is smaller.)
            part(4, 20480, "0x83", ""),
        ];
        // A copy of it, by dd, and partitioned anew.
        let sdb = [(2, 4096), (3, 2560)].map(|(n, start)| {
            part(n, start, "0x83", &content("ext4", "e", "")).replace("sda", "sdb")
        });
        let l = layout(&format!(
            r#""disks": [{}, {}]"#,
            of("sda", &sda),
            of("sdb", &sdb)
        ));

        let table = |parts: &[(u8, u8, u32)]| {
            let mut s = vec![0; 512];
            s[440..444].copy_from_slice(&0x5eed_0001u32.to_le_bytes());
            s[510..].copy_from_slice(&[0x55, 0xaa]);
            for (n, (flag, ty, start)) in parts.iter().enumerate() {
                let sectors = if *ty == 0x83 { 1024 } else { 16384 - start };
                mbr_entry(&mut s, n, *flag, *ty, *start, sectors);
            }
            s
        };
        let (none, two) = (table(&[]), table(&[(0, 0x83, 2048), (0, 0x83, 4096)]));
        let logical = table(&[(0, 0x83, 2048)]);
        // (With boot code, a table without partitions is read, too.)
        let mut both = none.clone();
        both[0] = 0xfa;
        let ntfs = |flag: u8| {
            let mut s = table(&[(flag, 0x83, 6144)]);
            s[..11].copy_from_slice(b"\xeb\x52\x90NTFS    ");
            s[11..14].copy_from_slice(&[0, 2, 8]);
            s
        };
        let (junk, random) = (&[1; 512][..], &[1; 4096][..]);
        let ext4 = crate::probe::ext::sample::image(4, 0x40, 1, "");
        let swap = crate::probe::misc::sample::swap(256, "swp");
        let befs = crate::probe::bfs::sample::image("Haiku");
        let mut pv = crate::probe::lvm::sample::pv(512, 1 << 20)[..512 * 1024].to_vec();
        pv[1024..2048].copy_from_slice(&ext4[1024..2048]);
        // (Another group on the same physical volume.)
        let mut another = pv.clone();
        let group = another.windows(6).position(|w| w == b"Yb3kFa").unwrap();
        another[group] = b'X';
        let fat = &crate::fatfs::testimg::fat16(12288, 7, "", &[])[..1 << 16];
        let grub = crate::bootcode::samples::grub2_diskboot_img();
        let end = 14320 * 512;
        let member = &crate::probe::md::sample::v1(7 << 20, end, "x", 1, 0, 0)[end..];
        for (what, pieces, says) in [
            ("nothing", &[(0, &none[..])][..], &[][..]),
            (
                "in its place",
                &[(0, &two), (2048, junk)],
                &["/dev/vda1 was under it: "],
            ),
            (
                "one that sdb has, too",
                &[(0, &both), (4096, junk)],
                &["/dev/vda:4096 is new: "],
            ),
            (
                "one in another",
                &[(0, &both), (2560, junk)],
                &["/dev/vda:2560 is new: "],
            ),
            (
                "one in another that has something",
                &[(0, &both), (2048, &ext4), (2560, junk)],
                &["/dev/vda:2048 is new: ext4"],
            ),
            (
                "one in another that has nothing any more",
                &[(0, &both), (2048, &swap), (2560, junk)],
                &["/dev/vda:2560 is new: "],
            ),
            (
                "one behind another that has something",
                &[(0, &none), (8192, &ext4), (9216, random)],
                &["/dev/vda:8192 is new: ext4", "/dev/vda:9216 is new: "],
            ),
            (
                "one in what is on all of it",
                &[(0, &both), (2, &ext4[1024..2048]), (2560, junk)],
                &["/dev/vda is new: ext4"],
            ),
            // (What was there before it was made an extended one, but for
            // its table.)
            (
                "an extended one's table",
                &[(0, &none), (6144, &two), (6146, &ext4[1024..2048])],
                &["/dev/vda is new: "],
            ),
            // (Nor is what a logical one needs.)
            (
                "a new one, and its table",
                &[(0, &table(&[(0, 0x05, 8192)])), (8192, &logical)],
                &[],
            ),
            (
                "that, and what was there",
                &[
                    (0, &table(&[(0, 0x05, 8192)])),
                    (8192, &logical),
                    (8193, junk),
                ],
                &["/dev/vda:8192 is new: "],
            ),
            (
                "one with none in it",
                &[(0, &table(&[(0, 0x05, 1024)])), (1024, &none)],
                &[],
            ),
            (
                "a FAT that can't be read",
                &[(0, &none), (8192, fat)],
                &["/dev/vda:8192 is new: vfat"],
            ),
            (
                "nothing known then",
                &[(0, &none), (9216, random)],
                &["/dev/vda:9216 is new: "],
            ),
            ("for a boot loader", &[(0, &none), (10240, junk)], &[]),
            ("its bytes", &[(0, &none), (11264, junk)], &[]),
            ("an ESP's", &[(0, &none), (12288, junk)], &[]),
            ("mounted then", &[(0, &none), (13312, junk)], &[]),
            (
                "swap with a random key",
                &[(0, &none), (14336, random)],
                &[],
            ),
            (
                "in place of that",
                &[(0, &none), (14336, junk)],
                &["/dev/vda:14336 is new: "],
            ),
            (
                "a GPT's MBR",
                &[(0, &table(&[(0, 0xee, 1)])), (2048, junk)],
                &["/dev/vda:2048 was under it: "],
            ),
            // (An array with its metadata at the end, and zeros first.)
            (
                "in an array now",
                &[
                    (0, &table(&[(0, 0xfd, 2048)])),
                    (14336, junk),
                    (16368, &member),
                ],
                &["/dev/vda1 is new: linux_raid_member"],
            ),
            // (That is where the disk's own would be.)
            (
                "in front of one with old metadata",
                &[
                    (0, &table(&[(0, 0xfd, 14336)])),
                    (9216, junk),
                    (16256, &[0xfc, 0x4e, 0x2b, 0xa9]),
                ],
                &[
                    "/dev/vda1 is new: linux_raid_member",
                    "/dev/vda is new: linux_raid_member",
                    "/dev/vda:9216 is new: ",
                ],
            ),
            (
                "after the end",
                &[(0, &table(&[(0, 0x83, 20480), (0, 0x83, 2048)]))],
                &[],
            ),
            (
                "GRUB's, and between two",
                &[(0, &none), (1, &grub), (3584, junk)],
                &["/dev/vda is new: "],
            ),
            ("two signatures", &[(0, &two), (4096, &pv)], &[]),
            ("the same elsewhere", &[(0, &two), (2048, &pv)], &[]),
            ("one without a UUID", &[(0, &none), (15360, &befs)], &[]),
            (
                "another",
                &[(0, &none), (8192, &befs)],
                &["/dev/vda:8192 is new: befs"],
            ),
            (
                "two new ones",
                &[(0, &two), (2048, &another)],
                &["/dev/vda1 is new: LVM2_member"],
            ),
            (
                "a boot sector",
                &[(0, &ntfs(0x41)), (6144, junk)],
                &["/dev/vda is new: ntfs"],
            ),
            (
                "a table",
                &[(0, &ntfs(0x80)), (6144, junk)],
                &["/dev/vda1 is new: ", "/dev/vda is new: ntfs"],
            ),
        ] {
            assert_eq!(asked(&l, pieces), says, "{what}");
        }
        // A logical partition that was deleted.
        for ty in [0x05, 0x0f, 0x85] {
            let its = table(&[(0, 0x83, 2048), (0, ty, 6144)]);
            let says = asked(&l, &[(0, &its), (8192, &ext4)]);
            assert_eq!(says, ["/dev/vda:8192 is new: ext4"], "{ty:#x}");
        }
    }

    /// An earlier restore may have made what is in its own place, but not
    /// what load doesn't make, a FAT with something on it, nor what is
    /// somewhere else.
    #[test]
    fn what_an_earlier_restore_may_have_made() {
        let ext4 = |n: u8| {
            let mut s = crate::probe::ext::sample::image(4, 0x40, 1, "")[1024..2048].to_vec();
            s[104..120].fill(n);
            s
        };
        let id = |n: u8| {
            let x = format!("{n:02x}");
            [4, 2, 2, 2, 6].map(|bytes| x.repeat(bytes)).join("-")
        };
        let part = |n: u32, start: u32, ty: &str, id: &str, more: &str| {
            format!(
                r#"{{"name": "sda{n}", "number": {n}, "start_lba": {start}, "sectors": 1024, "type": "0x83",
                    "content": {{"type": "{ty}", {id}}}{more}}}"#
            )
        };
        let left = r#", "left_out": true"#;
        let uuid = |n: u8| format!(r#""uuid": "{}""#, id(n));
        let group = r#""vg_uuid": "Yb3kFa-0Pz1-AbCd-EfGh-IjKl-MnOp-QrStUv""#;
        let parts = [
            part(1, 2048, "ext4", &uuid(1), left),
            // (With a volume that was left out.)
            part(2, 4096, "LVM2_member", group, ""),
            part(3, 6144, "befs", r#""uuid": null"#, left),
            part(4, 8192, "ext4", &uuid(2), left),
            part(5, 10240, "ext4", &uuid(3), ""),
            part(6, 12288, "vfat", r#""uuid": "0000-0007""#, left),
        ]
        .join(", ");
        let l = layout(&format!(
            r#""disks": [{{"name": "sda", "size_bytes": 8388608, "partitions": [{parts}]}}],
               "dm_devices": [{}],
               "lvm": {{"volume_groups": [{{"name": "g", "physical_volumes": [{{"device": "sda2"}}]}}]}}"#,
            dev(
                "dm-0",
                r#"{"type": "ntfs", "uuid": "1"}"#,
                r#", "slaves": ["sda2"], "dm": {"vg": "g"}"#
            )
        ));
        let pv = &crate::probe::lvm::sample::pv(512, 1 << 20)[..512 * 1024];
        let befs = crate::probe::bfs::sample::image("Haiku");
        let fat = &crate::fatfs::testimg::fat16(12288, 7, "", &[])[..1 << 16];
        let mut img = vec![0; 8 << 20];
        for (at, bytes) in [
            (2050, &ext4(1)[..]),
            (4096, pv),
            (6144, &befs),
            (10242, &ext4(2)),
            (12288, fat),
        ] {
            img[at * 512..at * 512 + bytes.len()].copy_from_slice(bytes);
        }
        let (_tree, sys, t) = target(&img);
        let source = Source::of(&l).unwrap();
        let found = source.found(&sys, &l.disks[0], &t);
        let made = |f: &Found<'_, '_>| (f.name.clone(), f.made);
        assert_eq!(
            found.iter().map(made).collect::<Vec<_>>(),
            [
                (2048, true),
                (4096, true),
                (6144, false),
                (10240, false),
                (12288, false)
            ]
            .map(|(at, made)| (format!("/dev/vda:{at}"), made))
        );
        // Where one of its places isn't its own, nothing of that is said.
        let text = |its: &[&Found<'_, '_>]| source.question(&source.things[0], its).text;
        let says = |its: &[&Found<'_, '_>]| text(its).contains("only copy, or the empty one");
        assert!(says(&[&found[0], &found[1]]) && !says(&[&found[0], &found[3]]));
    }

    /// What a disk had as a whole beside its partitions says nothing of what
    /// is in their places once the table is gone.  A file system that isn't
    /// in the backup may be all there is, as may one in such a place, or one
    /// that is on all of another disk, too.
    #[test]
    fn what_an_old_signature_says() {
        let content = |id: &str| format!(r#""content": {{"type": "ext4", "uuid": "{id}"}}"#);
        let id = |n: u8| {
            let x = format!("{n:02x}");
            [4, 2, 2, 2, 6].map(|bytes| x.repeat(bytes)).join("-")
        };
        let part = |name: &str, start: u32, more: &str| {
            format!(
                r#"{{"name": "{name}", "number": {}, "start_lba": {start}, "sectors": 1024, "type": "0x83", {more}}}"#,
                &name[3..]
            )
        };
        let disk = |name: &str, more: &str, parts: [String; 2]| {
            let parts = parts.join(", ");
            format!(r#"{{"name": "{name}", "size_bytes": 8388608{more}, "partitions": [{parts}]}}"#)
        };
        let sda = [
            part("sda1", 2048, r#""left_out": true"#),
            part("sda2", 4096, &content(&id(2))),
        ];
        let sdb = [
            part("sdb1", 4096, &content(&id(2))),
            part("sdb2", 4608, &content(&id(3))),
        ];
        let l = layout(&format!(
            r#""disks": [{}, {}, {{"name": "sdc", "size_bytes": 8388608, {}}}]"#,
            disk("sda", &format!(", {}", content(&id(1))), sda),
            disk("sdb", "", sdb),
            content(&id(2))
        ));
        let ext4 = |n: u8| {
            let mut s = crate::probe::ext::sample::image(4, 0x40, 1, "")[1024..2048].to_vec();
            s[104..120].fill(n);
            s
        };
        let junk = &[1; 512][..];
        for (what, pieces, says) in [
            (
                "an old one",
                [(2, &ext4(1)[..]), (4096, junk)],
                &["/dev/vda:4096 is new: "][..],
            ),
            (
                "a new one",
                [(2, &ext4(9)), (4096, junk)],
                &["/dev/vda is new: ext4"],
            ),
            (
                "in a partition that is as it was",
                [(4098, &ext4(2)), (4608, junk)],
                &[],
            ),
            (
                "on a disk that is as it was",
                [(2, &ext4(2)), (4096, junk)],
                &[],
            ),
        ] {
            assert_eq!(asked(&l, &pieces), says, "{what}");
        }
    }

    /// What is on all of a disk is asked about, too, where the disk has a
    /// table: the old one under an array that was made on it, say, or what is
    /// left of a GPT at its end.
    #[test]
    fn what_is_over_a_table() {
        use crate::probe::{bcachefs, btrfs, lvm, md};
        const A: &str = "aaaaaaaa-0000-4000-8000-00000000000a";
        let id = |img: &[u8]| {
            let found = crate::probe::probe_all(&MemSource(img.to_vec()));
            found[0].uuid.clone().unwrap()
        };
        let member = md::sample::v1(8 << 20, 4096, "x", 1, 0, 0);
        let bcache = bcachefs::sample::bcache(1);
        let btrfs = btrfs::sample::image("x", 0);
        let pv = &lvm::sample::pv(512, 1 << 20)[..512 * 1024];
        let held = |ty: &str, img: &[u8]| format!(r#"{{"type": "{ty}", "uuid": "{}"}}"#, id(img));
        // The disk, with SDA, its second partition with MORE, and an array on
        // SLAVE.
        let on = |sda: &str, more: &str, slave: &str| {
            layout(&format!(
                r#""disks": [{{"name": "sda", "size_bytes": 8388608, {sda}, "partitions": [
                    {{"name": "sda1", "number": 1, "start_lba": 2048, "sectors": 1024, "type": "0x83", "content": null}},
                    {{"name": "sda2", "number": 2, "start_lba": 4096, "sectors": 1024, "type": "0x83"{more}}}]}}],
                   "md_arrays": [{}]"#,
                dev(
                    "md0",
                    r#"{"type": "ext4", "uuid": "e"}"#,
                    &format!(r#", "slaves": ["{slave}"]"#)
                )
            ))
        };
        let of = held("linux_raid_member", &member);
        let array = on(&format!(r#""content": {of}"#), "", "sda");
        let of = held("bcache", &bcache);
        let bcached = on(&format!(r#""content": null, "left_out": {of}"#), "", "sdb");
        // (Then it is an old signature.)
        let in_use = r#", "content": {"type": "xfs", "uuid": "x"}"#;
        let used = on(
            &format!(r#""content": {of}, "left_out": true"#),
            in_use,
            "sda1",
        );
        let left = on(r#""content": null"#, r#", "left_out": true"#, "sdb");

        let mut mbr = vec![0; 512];
        mbr[510..].copy_from_slice(&[0x55, 0xaa]);
        mbr_entry(&mut mbr, 0, 0, 0x83, 2048, 1024);
        let mut gpt = vec![0; 8 << 20];
        let part = (crate::parttable::MS_BASIC_DATA, A, 2048, 3071, 0, "");
        write_gpt(
            &mut gpt,
            512,
            &GptSpec {
                disk_guid: A,
                parts: vec![part],
            },
        );
        let end = 16384 - 33;
        let (first, last) = (&gpt[..34 * 512], &gpt[end * 512..]);
        let junk = &[1; 512][..];
        for (what, l, pieces, says) in [
            (
                "an array's member",
                &array,
                &[(0, &mbr[..]), (8, &member[4096..8192])][..],
                &["/dev/vda was under it: linux_raid_member"][..],
            ),
            (
                "bcache",
                &bcached,
                &[(0, &mbr), (8, &bcache[4096..8192])],
                &["/dev/vda is sda"],
            ),
            (
                "an old signature",
                &used,
                &[(0, &mbr), (8, &bcache[4096..8192])],
                &[],
            ),
            (
                "that, and what is no part of it",
                &used,
                &[(0, &mbr), (8, &bcache[4096..8192]), (4096, junk)],
                &["/dev/vda:4096 is new: "],
            ),
            // (What isn't recognised where a partition was may be a part.)
            (
                "a new one",
                &used,
                &[(0, &mbr), (0x80, &btrfs[0x10000..0x11000]), (4096, junk)],
                &["/dev/vda is new: btrfs"],
            ),
            (
                "one under a GPT",
                &left,
                &[(0, first), (end, last), (0x80, &btrfs[0x10000..0x11000])],
                &["/dev/vda is new: btrfs"],
            ),
            (
                "one over a GPT",
                &left,
                &[(0, pv), (end, last)],
                &["/dev/vda is new: LVM2_member"],
            ),
            (
                "something over a GPT",
                &left,
                &[(1, junk), (end, last)],
                &["/dev/vda is new: "],
            ),
            (
                "that, on its partition alone",
                &left,
                &[(2048, junk), (end, last)],
                &["/dev/vda1 is new: "],
            ),
            // (A boot loader.)
            ("behind an MBR", &left, &[(0, &mbr), (1, junk)], &[]),
            (
                "behind a GPT",
                &left,
                &[(0, first), (40, junk), (end, last)],
                &[],
            ),
        ] {
            assert_eq!(asked(l, pieces), says, "{what}");
        }
    }

    /// A partition is read by its own node, where the system has none for
    /// the whole disk.
    #[test]
    fn what_a_partitions_node_has() {
        let (tree, sys, mut t) = target(&vec![0; 8 << 20]);
        let ext4 = crate::probe::ext::sample::image(4, 0x40, 1, "");
        std::fs::remove_file(tree.p("/dev/vda")).unwrap();
        tree.file("/dev/vda1", ext4);
        t.parts = [(1, 2048), (2, 4096)]
            .map(|(n, start)| BlockDev {
                name: format!("vda{n}"),
                partition_number: Some(n),
                start_sectors: Some(start),
                ..BlockDev::default()
            })
            .into();
        // (The second is only there for others.)
        let mut mbr = vec![0; 512];
        mbr_entry(&mut mbr, 1, 0, 0x05, 4096, 4096);
        t.table = crate::parttable::read_table(&MemSource(mbr), 512);
        let l = layout(r#""disks": [{"name": "sda"}]"#);
        let its = partitions(&l, &sys, &l.disks[0], &t);
        let [p] = &its[..] else { panic!() };
        assert_eq!((p.start, p.len, p.holds.len()), (Some(1 << 20), 65536, 1));
    }

    /// What a group on a target had in it is asked about, but for what the
    /// notes say, and swap.
    #[test]
    fn what_was_on_it() {
        let on = |n: usize, content: &str| {
            let more = r#", "slaves": ["sda1"], "dm": {"vg": "g"}"#;
            dev(&format!("dm-{n}"), content, more)
        };
        let volumes = [
            r#"{"type": "swap", "uuid": "1"}"#,
            r#"{"type": "crypto_LUKS", "uuid": "2"}"#,
            r#"{"type": "ext4", "uuid": "3"}"#,
            "null",
        ];
        let volumes: Vec<String> = (0..).zip(volumes).map(|(n, c)| on(n, c)).collect();
        let l = layout(&format!(
            r#""disks": [{{"name": "sda", "partitions": [{{"name": "sda1"}}]}}], "dm_devices": [{},
               {{"name": "dm-4", "slaves": ["sda1"], "left_out": {{"type": "BitLocker", "uuid": null}}}}]"#,
            volumes.join(", ")
        ));
        let source = Source::of(&l).unwrap();
        let lost = source.things_on(source.dev("sda1").unwrap());
        let names: Vec<&str> = lost.iter().map(|&n| &*source.things[n].all[0]).collect();
        assert_eq!(names, ["dm-2", "dm-3"]);
    }

    /// A question names where fstab has it, or, of a dataset, where it goes.
    #[test]
    fn where_it_was_mounted() {
        let set = |name: &str, at: &str| {
            format!(r#"{{"name": "{name}", "mountpoint": "{at}", "left_out": true}}"#)
        };
        let l = layout(&format!(
            r#""disks": [{}], "zfs": {{"tools": {{"datasets": [{}, {}, {}, {}]}}}}, "fstab": [
                 {{"spec": "LABEL=x", "resolves_to": "sda", "file": "/mnt"}},
                 {{"spec": "c/ds", "resolves_to": null, "file": "/srv/c"}}]"#,
            dev("sda", "null", ""),
            set("a/ds", "/srv/a"),
            set("b/ds", "legacy"),
            set("c/ds", "legacy"),
            // (An old boot environment's.)
            set("d/ds", "/"),
        ));
        let source = Source::of(&l).unwrap();
        let (_tree, _sys, t) = target(&[]);
        let found = Found {
            t: &t,
            name: String::new(),
            at: String::new(),
            is: Is::On(0, Value::Null),
            made: false,
        };
        let mount = |x: &Thing<'_>| {
            let p = source.question(x, &[&found]);
            let [dev, mount] = ["dev", "mount"].map(|k| p.str_field(k).unwrap().to_string());
            format!("{dev} {mount}")
        };
        let all: Vec<String> = source.things.iter().map(mount).collect();
        assert_eq!(
            all,
            ["a/ds /srv/a", "b/ds ", "c/ds /srv/c", "d/ds ", "sda /mnt"]
        );
    }

    /// Nothing is made on a closed container or a member that nothing in the
    /// layout is in.
    #[test]
    fn what_nothing_is_made_on() {
        let part =
            |(n, ty): (u32, &str)| dev(&format!("sda{n}"), &format!(r#"{{"type": "{ty}"}}"#), "");
        let types = ["crypto_LUKS", "linux_raid_member", "LVM2_member"];
        let parts: Vec<String> = (1..)
            .zip(types.into_iter().chain(types).chain(["ext4"]))
            .map(part)
            .collect();
        let l = layout(&format!(
            r#""disks": [{{"name": "sda", "partitions": [{}, {{"name": "sda8", "content": {{"type": "crypto_LUKS"}}}}]}}],
               "dm_devices": [{{"name": "dm-0", "slaves": ["sda4"]}}], "md_arrays": [{{"name": "md0", "slaves": ["sda5"]}}],
               "lvm": {{"volume_groups": [{{"name": "g", "physical_volumes": [{{"device": "sda6"}}]}}]}}"#,
            parts.join(", ")
        ));
        let none = |n: &u32| not_made(&l, &format!("sda{n}"));
        assert_eq!((1..=8).filter(none).collect::<Vec<_>>(), [1, 2, 3]);
    }

    /// The same thing has one type and one UUID, or is of one group.  A file
    /// system may have a type that --reformat makes.
    #[test]
    fn one_and_the_same() {
        let same = |a: &str, b: &str| same(&parse(a).unwrap(), &parse(b).unwrap());
        let ext4 = r#"{"type": "ext4", "uuid": "1"}"#;
        let pv = |id: &str, vg: &str| {
            format!(r#"{{"type": "LVM2_member", "uuid": "{id}", "vg_uuid": "{vg}"}}"#)
        };
        assert!(same(ext4, ext4));
        assert!(!same(ext4, r#"{"type": "ext4", "uuid": "2"}"#));
        let reformatted = r#"{"type": "xfs", "uuid": "1", "reformatted_from": "ext4"}"#;
        assert!(same(reformatted, ext4));
        let was = |usage: &str| format!(r#"{{"type": "f2fs", "usage": "{usage}", "uuid": "1"}}"#);
        for (ty, made) in [
            ("ext4", true),
            ("xfs", true),
            ("btrfs", true),
            ("ext3", false),
        ] {
            let is = |id: u8| format!(r#"{{"type": "{ty}", "uuid": "{id}"}}"#);
            assert_eq!(same(&was("filesystem"), &is(1)), made, "{ty}");
            assert!(!same(&was("filesystem"), &is(2)), "{ty}");
            // (Something else that was given its UUID.)
            assert!(!same(&was("crypto"), &is(1)), "{ty}");
        }
        assert!(same(&pv("1", "g"), &pv("2", "g")));
        assert!(!same(&pv("1", "g"), &pv("2", "h")));
        // (A new group on what was one of the old one's.)
        assert!(!same(&pv("1", "g"), &pv("1", "h")));
        let bare = r#"{"type": "LVM2_member", "uuid": "1"}"#;
        assert!(same(&pv("1", "g"), bare) && !same(bare, &pv("1", "g")));
        assert!(!same("null", "null"));
    }
}
