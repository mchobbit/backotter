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

/// An item to assemble, the source devices it sits on, and the source
/// devices it makes with the node each gets here.
type Planned = (Item, Vec<String>, Vec<(String, String)>);

impl Builder<'_> {
    /// The name the container of DM (a `dm_devices` entry) is opened under:
    /// crypttab's, else its own when the dump was made.
    pub(super) fn luks_open_as(&self, dm: &Value) -> String {
        let dm_name = dm
            .at(&["dm", "dm_name"])
            .and_then(Value::as_str)
            .map_or_else(|| s(dm, "name").unwrap_or_default(), str::to_string);
        self.layout
            .crypttab_entry(
                &dm_name,
                dm.at(&["dm", "luks_uuid"]).and_then(Value::as_str),
            )
            .and_then(|e| s(e, "name"))
            .unwrap_or(dm_name)
    }

    fn items(&mut self) -> Vec<Planned> {
        let mut items = Vec::new();
        for md in self.layout.arr(&["storage", "md_arrays"]) {
            let name = s(md, "name").unwrap_or_default();
            let inputs = self.layout.slaves(&name);
            let devname = md
                .at(&["md", "devname"])
                .and_then(Value::as_str)
                .map(str::to_string);
            let short = devname
                .or_else(|| {
                    md.at(&["md", "name"])
                        .and_then(Value::as_str)
                        .map(|n| n.rsplit(':').next().unwrap_or(n).to_string())
                })
                .unwrap_or_else(|| name.clone());
            // `/dev/md/NAME` and mdadm's argv: one path word, never an
            // option (ext-audit 002, 005).  Nothing in the plan names it.
            if !crate::sys::safe_dev_name(&short) {
                self.problems.push(format!(
                    "md array {name}: {short:?} can't be its name under /dev/md (empty, . or .., a / or control character, a leading -, or over 127 bytes)"
                ));
                continue;
            }
            items.push((
                Item::Md(md.clone()),
                inputs,
                vec![(name, format!("/dev/md/{short}"))],
            ));
        }
        for dm in self.layout.arr(&["storage", "dm_devices"]) {
            if dm.at(&["dm", "target"]).and_then(Value::as_str) != Some("crypt") {
                continue;
            }
            let name = s(dm, "name").unwrap_or_default();
            // Made at every boot by crypttab with a random key: nothing to
            // make here (format passes over what's on it).
            if let Some((open_as, key, opt, by)) = self.layout.random_key_crypt(&name) {
                let under = self.layout.slaves(&name).join(", ");
                self.notes.push(format!(
                    "{name} ({open_as}): plain dm-crypt that {by} makes at every boot with a random key from {key} ({opt}): nothing is made on {under} but the partition (its ends zeroed, as every new partition's); the restored system's {by} makes it at its first boot"
                ));
                continue;
            }
            let open_as = self.luks_open_as(dm);
            let node_name = crate::sys::dm_escaped(&open_as);
            // `/dev/mapper/NAME` and cryptsetup's argv: one path word, never
            // an option (ext-audit 002, 005).  Nothing in the plan names it.
            if !crate::sys::safe_dev_name(&open_as) {
                self.problems.push(format!(
                    "LUKS device {name}: {open_as:?} can't be its name under /dev/mapper (empty, . or .., a / or control character, a leading -, or over 127 bytes)"
                ));
                continue;
            }
            items.push((
                Item::Luks(dm.clone()),
                self.layout.slaves(&name),
                vec![(name, format!("/dev/mapper/{node_name}"))],
            ));
        }
        for vg in self.layout.arr(&["storage", "lvm", "volume_groups"]) {
            // One in a raw volume comes back with that volume's bytes.
            if self.in_raw_volumes(vg) {
                continue;
            }
            let vgname = s(vg, "name").unwrap_or_default();
            let inputs: Vec<String> = vg
                .get("physical_volumes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|p| s(p, "device"))
                .collect();
            // An LV's node is `/dev/mapper/{dm_name}`: one word under
            // /dev/mapper that LVM's own VG-LV split gives back as this VG,
            // so the layout can't name a host node such as `../sda` or
            // another VG's LV for format and mount (ext-audit 002).
            let mut outputs: Vec<(String, String)> = Vec::new();
            let mut bad = false;
            for d in self.layout.arr(&["storage", "dm_devices"]) {
                if d.at(&["dm", "vg"]).and_then(Value::as_str) != Some(vgname.as_str()) {
                    continue;
                }
                let (Some(name), Some(dm_name)) = (
                    s(d, "name"),
                    d.at(&["dm", "dm_name"]).and_then(Value::as_str),
                ) else {
                    continue;
                };
                let ours =
                    crate::blockdev::split_lvm_dm_name(dm_name).is_some_and(|(v, _)| v == vgname);
                if !crate::sys::safe_dev_name(dm_name) || !ours {
                    self.problems.push(format!(
                        "logical volume {name}: {dm_name:?} can't be its name under /dev/mapper (not a name LVM gives an LV of volume group {vgname:?}: empty, . or .., a / or control character, a leading -, or over 127 bytes)"
                    ));
                    bad = true;
                    continue;
                }
                outputs.push((name, format!("/dev/mapper/{dm_name}")));
            }
            if bad {
                continue;
            }
            items.push((Item::Vg(vg.clone()), inputs, outputs));
        }
        let pools = self
            .layout
            .v
            .at(&["storage", "zfs", "tools", "imported_pools"])
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for p in self.layout.arr(&["storage", "zfs", "pools_from_labels"]) {
            let n = s(p, "name").unwrap_or_default();
            if self.pool_in_raw_volumes(p) {
                continue;
            }
            if let Some(t) = label_taken(self.layout, p) {
                self.problems.push(t.refusal());
                continue;
            }
            // (`unimported_pools` tells the dump which these refuse.)
            let pool = label_pool(p, &pools);
            if matches!(pool, LabelPool::Aux) {
                self.aux_note(p, &pools);
                continue;
            }
            if !matches!(pool, LabelPool::Imported) {
                let t = not_imported(&n);
                let LabelPool::Namesake(q) = pool else {
                    self.pool_not_imported(p, &n, &t);
                    continue;
                };
                let g = guid_text(p.get("pool_guid"));
                // Another pool of an imported pool's name (an earlier
                // install's rpool): the imported one is made from its own
                // labels (`pool_labels`, by GUID), and this one isn't made,
                // as before the GUIDs were compared; said loudly.  Its
                // devices are left as the partition stage makes them, and
                // status's close check doesn't look for its label there
                // (`Built::zfs_set_aside`).
                let on: Vec<String> = p
                    .get("member_devices")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect();
                for d in &on {
                    let stale = self.layout.content(d).is_some_and(|c| {
                        s(c, "type").as_deref() == Some("zfs_member")
                            && guid_text(c.get("uuid")).is_some_and(|u| Some(&u) == g.as_ref())
                    });
                    if stale && !self.zfs_set_aside.contains(d) {
                        self.zfs_set_aside.push(d.clone());
                    }
                    if stale && !self.zfs_stale.iter().any(|z| z.dev == *d) {
                        self.zfs_stale.push(crate::load::unbacked::StalePool {
                            dev: d.clone(),
                            pool: n.clone(),
                            guid: g.clone().unwrap_or_default(),
                            live_guid: imported_guid(q).unwrap_or_default(),
                        });
                    }
                }
                self.notes.push(format!(
                    "WARNING: {t}: it isn't the imported {n} (GUID {}) but another pool of that name (GUID {}, on {}), an earlier install's, say: nothing restores it, and nothing is made on {}; if it holds data, dump again on the system that the backup is of, which says how to have it in the next backup (under another name); else clear its labels (`zpool labelclear`), or dump again with --exclude-disk naming its disks",
                    imported_guid(q).unwrap_or_default(),
                    g.clone().unwrap_or_default(),
                    if on.is_empty() { "a disk".to_string() } else { on.join(", ") },
                    if on.is_empty() { "its disks".to_string() } else { on.join(", ") }
                ));
            }
        }
        for p in pools {
            let (p, said) = without_gone(&self.names, &p);
            self.notes.extend(said);
            let mut words = vec![];
            let mut leaves = vec![];
            let mut probs = vec![];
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
            let outs = zvols_of(self.layout, &s(&p, "name").unwrap_or_default())
                .into_iter()
                .map(|(src, ds)| (src, zvol_link(&self.zname(&ds))))
                .collect();
            items.push((Item::Pool(p), leaves, outs));
        }
        items
    }

    pub(super) fn assemble(&mut self) -> Vec<Cmd> {
        let items = self.items();
        // Order: an item is ready once every device it sits on exists.
        let mut have: Vec<String> = Vec::new();
        for (src, _) in &self.names.mapping.pairs {
            if let Some(d) = self.layout.disk(src) {
                have.push(d.name.clone());
                have.extend(d.parts.iter().map(|p| p.name.clone()));
            }
        }
        let mut left: Vec<_> = items.into_iter().collect();
        let mut out = if self.fam == Some(crate::other::Family::FreeBsd) {
            self.glabels_below()
        } else {
            vec![]
        };
        // GELI providers first: what sits on them is made on their .eli nodes.
        out.extend(self.geli_assemble(&mut have));
        // So too OpenBSD's softraid volumes, on their DUIDs.
        out.extend(self.softraid_assemble());
        while let Some(i) = self.next_ready(&left, &have) {
            let (item, ins, outs) = left.remove(i);
            let mut on = OnMark::at(out.len());
            ins.iter().for_each(|x| on.add(self.disks_under(x)));
            for (src, node) in &outs {
                self.names.made.insert(src.clone(), node.clone());
                self.under.insert(src.clone(), on.disks.clone());
                have.push(src.clone());
            }
            let (closers, pools) = (self.closers.len(), self.pools.len());
            let mut wipe = Vec::new();
            match item {
                Item::Md(v) => self.md(&v, &outs, &mut out),
                Item::Luks(v) => self.luks(&v, &mut out),
                Item::Vg(v) => {
                    wipe.extend(ins.iter().map(|x| unlabel(&self.names.node(x))));
                    self.vg(&v, &mut out);
                }
                Item::Pool(v) => self.pool(&v, &mut out),
            }
            // (The first closer of each is what closes it.)
            if let Some(close) = self.closers.get(closers).cloned() {
                let nodes = outs.into_iter().map(|(_, node)| node);
                self.undo.push(Undo {
                    nodes: nodes.chain(self.pools[pools..].iter().cloned()).collect(),
                    close,
                    wipe,
                });
            }
            on.done(&mut out);
        }
        for (item, ins, _) in left {
            let what = match item {
                Item::Md(v) | Item::Luks(v) | Item::Vg(v) | Item::Pool(v) => {
                    s(&v, "name").unwrap_or_default()
                }
            };
            let missing: Vec<String> = ins.into_iter().filter(|x| !have.contains(x)).collect();
            if let Some(p) = missing.iter().find_map(|m| self.on_integrity(&what, m)) {
                self.problems.push(p);
                continue;
            }
            self.problems.push(format!(
                "{what} sits on {}, which nothing in this layout makes (an unmapped disk?)",
                missing.join(", ")
            ));
            missing.iter().for_each(|m| self.unread_vg_problem(m));
        }
        // Before any command of the stage: all the containers it clears.
        if !self.kept.is_empty() {
            let mut c = crate::load::keptwipe::guard(
                &self.kept,
                "/sys",
                &crate::load::keptwipe::emptied_marker(),
            );
            for d in self.kept.iter().flat_map(|k| &k.disks) {
                if !c.on.contains(d) {
                    c.on.push(d.clone());
                }
            }
            out.insert(0, c);
        }
        out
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
        let ready: Vec<usize> = (0..left.len())
            .filter(|&i| left[i].1.iter().all(|x| have.contains(x)))
            .collect();
        let pool_dir = |item: &Item, mounted: bool| -> Option<String> {
            let Item::Pool(v) = item else { return None };
            let ds = self.dataset(&s(v, "name")?)?;
            let mp = s(&ds, "mountpoint").filter(|m| m.starts_with('/'))?;
            if mounted && s(&ds, "canmount").as_deref() == Some("off") {
                return None;
            }
            Some(mp.trim_end_matches('/').to_string())
        };
        let waits = |i: usize| {
            let Some(mine) = pool_dir(&left[i].0, true) else {
                return false;
            };
            left.iter().enumerate().any(|(j, (other, _, _))| {
                j != i
                    && pool_dir(other, false).is_some_and(|above| {
                        mine != above && mine.starts_with(&format!("{above}/"))
                    })
            })
        };
        ready
            .iter()
            .copied()
            .find(|&i| !waits(i))
            .or_else(|| ready.first().copied())
    }
}
