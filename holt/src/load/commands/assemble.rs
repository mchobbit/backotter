//! The assemble stage: what the layout has between its partitions and its
//! filesystems (md, LUKS, volume groups, pools), made in an order where each
//! finds its devices there.

use super::cmd::{Cmd, OnMark, unless_gone, zvol_link};
use super::datasets::zvols_of;
use super::names::s;
use super::vdevs::{
    LabelPool, guid_text, imported_guid, label_pool, label_taken, not_imported, vdev_words,
    without_gone,
};
use super::{Builder, Undo};
use crate::json::Value;

/// Takes the physical volume's label off DEV, where one is there (`Undo`).
fn unlabel(dev: &str) -> Cmd {
    unless_gone(
        &["test", "-e", dev],
        &format!("{dev}: not there, no physical volume to take off"),
        &["wipefs", "--all", "--types", "LVM2_member", dev],
    )
}

pub(super) enum Item {
    Md(Value),
    Luks(Value),
    Vg(Value),
    Pool(Value),
}

/// An item to assemble.
struct Planned {
    item: Item,
    /// The source devices it sits on.
    on: Vec<String>,
    /// The source devices it makes, with the node each gets here.
    makes: Vec<(String, String)>,
}

/// D's text at PATH.
fn text(d: &Value, path: &[&str]) -> Option<String> {
    d.str_at(path).map(str::to_string)
}

impl Builder<'_> {
    /// The name the container of DM (a `dm_devices` entry) is opened under:
    /// crypttab's, else its own when the dump was made.
    pub(super) fn luks_open_as(&self, dm: &Value) -> String {
        let dm_name = text(dm, &["dm", "dm_name"])
            .or_else(|| s(dm, "name"))
            .unwrap_or_default();
        self.layout
            .crypttab_entry(&dm_name, dm.str_at(&["dm", "luks_uuid"]))
            .and_then(|e| s(e, "name"))
            .unwrap_or(dm_name)
    }

    /// All there is to assemble, in the layout's order.
    fn items(&mut self) -> Vec<Planned> {
        // autorewritten
        let mut items = Vec::new();
        for md in self.layout.arr(&["storage", "md_arrays"]) {
            items.extend(self.md_item(md));
        }
        for dm in self.layout.arr(&["storage", "dm_devices"]) {
            if dm.str_at(&["dm", "target"]) == Some("crypt") {
                items.extend(self.crypt_item(dm));
            }
        }
        for vg in self.layout.arr(&["storage", "lvm", "volume_groups"]) {
            // One in a raw volume comes back with that volume's bytes.
            if !self.in_raw_volumes(vg) {
                items.extend(self.vg_item(vg));
            }
        }
        let pools = self
            .layout
            .arr(&["storage", "zfs", "tools", "imported_pools"]);
        for label in self.layout.arr(&["storage", "zfs", "pools_from_labels"]) {
            self.check_label(label, pools);
        }
        for pool in pools {
            items.push(self.pool_item(pool));
        }
        items
    }

    fn md_item(&mut self, md: &Value) -> Option<Planned> {
        // autorewritten
        let name = s(md, "name").unwrap_or_default();
        let short = text(md, &["md", "devname"])
            .or_else(|| {
                let full = md.str_at(&["md", "name"])?;
                Some(full.rsplit(':').next().unwrap_or(full).to_string())
            })
            .unwrap_or_else(|| name.clone());
        // `/dev/md/NAME` and mdadm's argv: one path word, never an
        // option (ext-audit 002, 005).  Nothing in the plan names it.
        if !crate::sys::safe_dev_name(&short) {
            self.problems.push(format!(
                "md array {name}: {short:?} can't be its name under /dev/md (empty, . or .., a / or control character, a leading -, or over 127 bytes)"
            ));
            return None;
        }
        Some(Planned {
            item: Item::Md(md.clone()),
            on: self.layout.slaves(&name),
            makes: vec![(name, format!("/dev/md/{short}"))],
        })
    }

    fn crypt_item(&mut self, dm: &Value) -> Option<Planned> {
        // autorewritten
        let name = s(dm, "name").unwrap_or_default();
        let on = self.layout.slaves(&name);
        // Made at every boot by crypttab with a random key: nothing to
        // make here (format passes over what's on it).
        if let Some((open_as, key, opt, by)) = self.layout.random_key_crypt(&name) {
            self.notes.push(format!(
                "{name} ({open_as}): plain dm-crypt that {by} makes at every boot with a random key from {key} ({opt}): nothing is made on {} but the partition (its ends zeroed, as every new partition's); the restored system's {by} makes it at its first boot",
                on.join(", ")
            ));
            return None;
        }
        let open_as = self.luks_open_as(dm);
        // `/dev/mapper/NAME` and cryptsetup's argv: one path word, never
        // an option (ext-audit 002, 005).  Nothing in the plan names it.
        if !crate::sys::safe_dev_name(&open_as) {
            self.problems.push(format!(
                "LUKS device {name}: {open_as:?} can't be its name under /dev/mapper (empty, . or .., a / or control character, a leading -, or over 127 bytes)"
            ));
            return None;
        }
        let node = format!("/dev/mapper/{}", crate::sys::dm_escaped(&open_as));
        Some(Planned {
            item: Item::Luks(dm.clone()),
            on,
            makes: vec![(name, node)],
        })
    }

    /// An LV's node is `/dev/mapper/{dm_name}`: one word under /dev/mapper
    /// that LVM's own VG-LV split gives back as this VG, so the layout can't
    /// name a host node such as `../sda` or another VG's LV for format and
    /// mount (ext-audit 002).
    fn vg_item(&mut self, vg: &Value) -> Option<Planned> {
        // autorewritten
        let vgname = s(vg, "name").unwrap_or_default();
        let mut all_named = true;
        let mut makes: Vec<(String, String)> = Vec::new();
        for d in self.layout.arr(&["storage", "dm_devices"]) {
            if d.str_at(&["dm", "vg"]) != Some(vgname.as_str()) {
                continue;
            }
            let (Some(name), Some(dm_name)) = (s(d, "name"), d.str_at(&["dm", "dm_name"])) else {
                continue;
            };
            let split = crate::blockdev::split_lvm_dm_name(dm_name);
            let is_ours = split.is_some_and(|(v, _)| v == vgname);
            if is_ours && crate::sys::safe_dev_name(dm_name) {
                makes.push((name, format!("/dev/mapper/{dm_name}")));
            } else {
                all_named = false;
                self.problems.push(format!(
                    "logical volume {name}: {dm_name:?} can't be its name under /dev/mapper (not a name LVM gives an LV of volume group {vgname:?}: empty, . or .., a / or control character, a leading -, or over 127 bytes)"
                ));
            }
        }
        let pvs = vg.arr_at(&["physical_volumes"]).iter();
        all_named.then(|| Planned {
            item: Item::Vg(vg.clone()),
            on: pvs.filter_map(|p| s(p, "device")).collect(),
            makes,
        })
    }

    fn pool_item(&mut self, pool: &Value) -> Planned {
        // autorewritten
        let (pool, said) = without_gone(&self.names, pool);
        self.notes.extend(said);
        let root = pool
            .at(&["vdevs", "vdevs"])
            .and_then(Value::as_object)
            .and_then(|roots| roots.first())
            .and_then(|(_, root)| root.get("vdevs"));
        let mut leaves = vec![];
        vdev_words(
            &self.names,
            root.unwrap_or(&Value::Null),
            "",
            &mut vec![],
            &mut leaves,
            &mut vec![],
            &mut vec![],
        );
        let zvols = zvols_of(self.layout, pool.get_str("name").unwrap_or_default());
        let link = |ds: String| zvol_link(&self.zname(&ds));
        Planned {
            makes: zvols.into_iter().map(|(src, ds)| (src, link(ds))).collect(),
            on: leaves,
            item: Item::Pool(pool),
        }
    }

    /// What a pool's LABEL on the source's devices says of a pool that isn't
    /// among the imported POOLS, and so isn't made.  (`unimported_pools`
    /// tells the dump which these refuse.)
    fn check_label(&mut self, label: &Value, pools: &[Value]) {
        // autorewritten
        if self.pool_in_raw_volumes(label) {
            return;
        }
        if let Some(t) = label_taken(self.layout, label) {
            self.problems.push(t.refusal());
            return;
        }
        let name = s(label, "name").unwrap_or_default();
        match label_pool(label, pools) {
            LabelPool::Imported => {}
            LabelPool::Aux => self.aux_note(label, pools),
            LabelPool::NotImported => self.pool_not_imported(label, &name, &not_imported(&name)),
            LabelPool::Namesake(imported) => self.namesake_note(label, &name, imported),
        }
    }

    /// LABEL is of another pool of the IMPORTED pool's NAME (an earlier
    /// install's rpool): the imported one is made from its own labels
    /// (`pool_labels`, by GUID), and this one isn't made; said loudly.  Its
    /// devices are left as the partition stage makes them, and status's close
    /// check doesn't look for its label there (`Built::zfs_set_aside`).
    fn namesake_note(&mut self, label: &Value, name: &str, imported: &Value) {
        // autorewritten
        let guid = guid_text(label.get("pool_guid"));
        let live_guid = imported_guid(imported).unwrap_or_default();
        let members = label.arr_at(&["member_devices"]).iter();
        let on: Vec<&str> = members.filter_map(Value::as_str).collect();
        for d in &on {
            let is_stale = guid.is_some()
                && self.layout.content(d).is_some_and(|c| {
                    c.get_str("type") == Some("zfs_member") && guid_text(c.get("uuid")) == guid
                });
            if !is_stale {
                continue;
            }
            if !self.zfs_set_aside.iter().any(|x| x == d) {
                self.zfs_set_aside.push((*d).to_string());
            }
            if !self.zfs_stale.iter().any(|z| z.dev == *d) {
                self.zfs_stale.push(crate::load::unbacked::StalePool {
                    dev: (*d).to_string(),
                    pool: name.to_string(),
                    guid: guid.clone().unwrap_or_default(),
                    live_guid: live_guid.clone(),
                });
            }
        }
        let on_or = |none: &str| {
            if on.is_empty() {
                none.to_string()
            } else {
                on.join(", ")
            }
        };
        self.notes.push(format!(
            "WARNING: {}: it isn't the imported {name} (GUID {live_guid}) but another pool of that name (GUID {}, on {}), an earlier install's, say: nothing restores it, and nothing is made on {}; if it holds data, dump again on the system that the backup is of, which says how to have it in the next backup (under another name); else clear its labels (`zpool labelclear`), or dump again with --exclude-disk naming its disks",
            not_imported(name),
            guid.unwrap_or_default(),
            on_or("a disk"),
            on_or("its disks")
        ));
    }

    /// The assemble stage.
    pub(super) fn assemble(&mut self) -> Vec<Cmd> {
        // autorewritten
        let mut left = self.items();
        // The source devices that are there: the disks', then each item's.
        let mut have: Vec<String> = Vec::new();
        for (src, _) in &self.names.mapping.pairs {
            if let Some(d) = self.layout.disk(src) {
                have.push(d.name.clone());
                have.extend(d.parts.iter().map(|p| p.name.clone()));
            }
        }
        let mut out = vec![];
        if self.fam == Some(crate::other::Family::FreeBsd) {
            out.extend(self.glabels_below());
        }
        // GELI providers first: what sits on them is made on their .eli nodes.
        out.extend(self.geli_assemble(&mut have));
        // So too OpenBSD's softraid volumes, on their DUIDs.
        out.extend(self.softraid_assemble());
        // An item is ready once every device it sits on exists.
        while let Some(i) = self.next_ready(&left, &have) {
            let planned = left.remove(i);
            have.extend(planned.makes.iter().map(|(src, _)| src.clone()));
            self.make(planned, &mut out);
        }
        for planned in left {
            self.not_made_problem(planned, &have);
        }
        // Before any command of the stage: all the containers it clears.
        if !self.kept.is_empty() {
            out.insert(0, self.kept_guard());
        }
        out.extend(self.left_out_labels());
        out
    }

    /// Makes PLANNED, whose devices are all there.
    fn make(&mut self, planned: Planned, out: &mut Vec<Cmd>) {
        // autorewritten
        let Planned { item, on, makes } = planned;
        let mut mark = OnMark::at(out.len());
        for src in &on {
            mark.add(self.disks_under(src));
        }
        for (src, node) in &makes {
            self.names.made.insert(src.clone(), node.clone());
            self.under.insert(src.clone(), mark.disks.clone());
        }
        let (closers, pools) = (self.closers.len(), self.pools.len());
        let mut wipe = Vec::new();
        let mut unseen = Vec::new();
        match item {
            Item::Md(v) => self.md(&v, &makes, out),
            Item::Luks(v) => self.luks(&v, out),
            Item::Vg(v) => {
                wipe.extend(on.iter().map(|pv| unlabel(&self.names.node(pv))));
                unseen = self.unseen_volumes(&v, &makes);
                self.vg(&v, out);
            }
            Item::Pool(v) => self.pool(&v, out),
        }
        // (The first closer of each is what closes it.)
        if let Some(close) = self.closers.get(closers).cloned() {
            let nodes = makes.iter().chain(&unseen).map(|(_, node)| node.clone());
            self.undo.push(Undo {
                nodes: nodes.chain(self.pools[pools..].iter().cloned()).collect(),
                close,
                wipe,
            });
        }
        self.unseen.extend(unseen);
        mark.done(out);
    }

    /// Why PLANNED can't be made: devices that aren't in HAVE.
    fn not_made_problem(&mut self, planned: Planned, have: &[String]) {
        // autorewritten
        let (Item::Md(v) | Item::Luks(v) | Item::Vg(v) | Item::Pool(v)) = planned.item;
        let what = s(&v, "name").unwrap_or_default();
        let mut missing = planned.on;
        missing.retain(|src| !have.contains(src));
        if let Some(p) = missing.iter().find_map(|m| self.on_integrity(&what, m)) {
            self.problems.push(p);
            return;
        }
        self.problems.push(format!(
            "{what} sits on {}, which nothing in this layout makes (an unmapped disk?)",
            missing.join(", ")
        ));
        for m in &missing {
            self.unread_vg_problem(m);
        }
    }

    /// The last look at the containers this stage clears (load/keptwipe.rs).
    fn kept_guard(&self) -> Cmd {
        use crate::load::keptwipe::{emptied_marker, guard};
        let mut c = guard(&self.kept, "/sys", &emptied_marker());
        for d in self.kept.iter().flat_map(|k| &k.disks) {
            if !c.on.contains(d) {
                c.on.push(d.clone());
            }
        }
        c
    }

    /// The next item assemble makes: the first whose devices all exist.
    /// But a ZFS pool whose own dataset `zpool create` mounts waits for
    /// each pool still to be made whose mountpoint lies above that
    /// dataset's (audit b4, zfs-pool-name-order): the mount leaves its
    /// directory in the target after the unmount, and `zpool create`
    /// refuses a mountpoint that "exists and is not empty", canmount=off
    /// or not (Debian's rpool at /, made after a data pool `dpool`).  When
    /// every ready item waits so (the other pool sits on this one), the
    /// first goes, as before.
    fn next_ready(&self, left: &[Planned], have: &[String]) -> Option<usize> {
        // autorewritten
        let is_ready = |p: &Planned| p.on.iter().all(|src| have.contains(src));
        let ready: Vec<usize> = (0..left.len()).filter(|&i| is_ready(&left[i])).collect();
        let waits = |i: &usize| {
            let Some(mine) = self.pool_dir(&left[*i], true) else {
                return false;
            };
            let others = left.iter().enumerate().filter(|(j, _)| j != i);
            others
                .filter_map(|(_, other)| self.pool_dir(other, false))
                .any(|above| mine != above && mine.starts_with(&format!("{above}/")))
        };
        ready
            .iter()
            .copied()
            .find(|i| !waits(i))
            .or(ready.first().copied())
    }

    /// The mountpoint of the pool PLANNED's own dataset, without a / at its
    /// end; with MOUNTED, only where `zpool create` mounts it.
    fn pool_dir(&self, planned: &Planned, mounted: bool) -> Option<String> {
        // autorewritten
        let Item::Pool(pool) = &planned.item else {
            return None;
        };
        let ds = self.dataset(pool.get_str("name")?)?;
        let mountpoint = ds.get_str("mountpoint").filter(|m| m.starts_with('/'))?;
        if mounted && ds.get_str("canmount") == Some("off") {
            return None;
        }
        Some(mountpoint.trim_end_matches('/').to_string())
    }
}
