//! Letting go of what holds a target disk named with --erase (layload.md,
//! "Safety"): the LVM volume groups, LUKS mappings, md arrays, other
//! device-mapper devices and ZFS pools a rescue system started on it at
//! boot, stopped from the top of their stack down, before the partition
//! stage's wipefs.  Worked out from sysfs (holders and slaves), the mount
//! table, the swaps, the PVs and the imported pools; refused when any of it
//! is mounted, swap, open, or also on a disk that isn't named with --erase.

use super::target::{System, fs_devices, resolve_name};
use crate::blockdev::{BlockDev, Kind};
use crate::sys::Sys;

/// One thing to stop.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// `zpool export NAME`.
    Pool(String),
    /// `cryptsetup close NAME` (the dm name).
    Crypt(String),
    /// `vgchange --activate n VG`, LVM seeing PVS only (/dev paths).
    Lvm { vg: String, pvs: Vec<String> },
    /// `mdadm --stop /dev/NAME`.
    Md(String),
    /// `dmsetup remove NAME` (the dm name): device-mapper that isn't LVM's or
    /// LUKS's.
    Dm(String),
}

/// An action, what it stops, and which held target disks it's for.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub action: Action,
    /// The devices it stops, described ("dm-0 (vg0-root)").
    pub stops: Vec<String>,
    /// The target disks (kernel names) whose holders these are.
    pub disks: Vec<String>,
}

impl Step {
    /// What the user is told it does.
    pub fn what(&self) -> String {
        match &self.action {
            Action::Pool(name) => format!("ZFS pool {name} exported"),
            Action::Crypt(name) => format!("LUKS mapping {name} closed"),
            Action::Lvm { vg, .. } => format!("volume group {vg} deactivated"),
            Action::Md(name) => format!("md array {name} stopped"),
            Action::Dm(name) => format!("device-mapper device {name} removed"),
        }
    }
}

/// What `plan` found: any problem refuses it all, steps or not.
#[derive(Debug, Default)]
pub struct Release {
    /// Top of the stack first.
    pub steps: Vec<Step>,
    /// (held target disk, why its holders can't be let go).
    pub problems: Vec<(String, String)>,
}

/// The whole disks NAME sits on, through partitions, md arrays and
/// device-mapper (its slaves, all the way down).
pub fn bases(all: &[BlockDev], name: &str) -> Vec<String> {
    // autorewritten
    fn walk(all: &[BlockDev], name: &str, depth: usize, out: &mut Vec<String>) {
        // autorewritten
        // Match both the sysfs kernel name (`dm-N`) and `dm_name` so mdev
        // systems where `/dev/mapper/<dm_name>` is a standalone block node
        // still trace through device-mapper slaves.
        let dev = all
            .iter()
            .find(|b| b.name == name || b.dm_name.as_deref() == Some(name));
        match dev {
            Some(BlockDev {
                parent: Some(disk), ..
            }) => walk(all, disk, depth + 1, out),
            // Slaves in a loop would never end: this deep, it's a base itself.
            Some(b) if depth <= 16 && !b.slaves.is_empty() => {
                for slave in &b.slaves {
                    walk(all, slave, depth + 1, out);
                }
            }
            Some(b) if !out.contains(&b.name) => out.push(b.name.clone()),
            None if !out.iter().any(|o| o == name) => out.push(name.to_string()),
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(all, name, 0, &mut out);
    out
}

/// DISK, its partitions, and everything stacked on them (their holders, all
/// the way up).
pub fn stack(all: &[BlockDev], disk: &str) -> Vec<String> {
    // autorewritten
    let partitions = all.iter().filter(|b| b.parent.as_deref() == Some(disk));
    let mut out = vec![disk.to_string()];
    out.extend(partitions.map(|b| b.name.clone()));
    let mut next = 0;
    while let Some(name) = out.get(next) {
        if let Some(b) = all.iter().find(|b| b.name == *name) {
            for holder in &b.holders {
                if !out.contains(holder) {
                    out.push(holder.clone());
                }
            }
        }
        next += 1;
    }
    out
}

/// B as the messages name it: "dm-0 (vg0-root)", or "md127".
pub(super) fn describe(b: &BlockDev) -> String {
    match &b.dm_name {
        Some(dm_name) => format!("{} ({dm_name})", b.name),
        None => b.name.clone(),
    }
}

/// The VG UUID (no dashes) of an LVM dm device's uuid: "LVM-", 32 characters
/// of the VG's, 32 of the LV's.
fn lvm_vg_uuid(dm_uuid: &str) -> Option<String> {
    // `get`, not indexing: the uuid comes from sysfs through a lossy UTF-8
    // read, so a cut can land inside a multi-byte char (as in report::dm_json).
    dm_uuid.strip_prefix("LVM-")?.get(..32).map(str::to_string)
}

/// `dmsetup info -c --noheadings --separator : -o name,open`: each mapping's
/// open count.  None when dmsetup isn't there to ask.
pub(crate) fn dm_open_counts(sys: &Sys) -> Option<Vec<(String, u32)>> {
    // autorewritten
    let out = sys.run(
        "dmsetup",
        &[
            "info",
            "-c",
            "--noheadings",
            "--separator",
            ":",
            "-o",
            "name,open",
        ],
    )?;
    let count = |line: &str| {
        // The last colon: a name can have one too.
        let (name, open) = line.trim().rsplit_once(':')?;
        Some((name.to_string(), open.trim().parse().ok()?))
    };
    Some(out.lines().filter_map(count).collect())
}

/// What each of HELD (target disks named with --erase, busy only because
/// something holds them or a pool is imported from them) needs stopped, and
/// in what order.  ERASED are every target disk named with --erase: no step
/// may reach a device that also sits on any other disk.
pub fn plan(sys: &Sys, system: &System, held: &[String], erased: &[String]) -> Release {
    // autoreviewed: original kept
    let all = &system.devs;
    let fam = crate::other::Family::current();
    let several: Vec<Vec<String>> = (system.mounts.iter())
        .map(|m| fs_devices(fam, sys, all, m))
        .collect();
    let mut r = Release::default();
    // (key, action, what it stops) in the order first met, and "a before b".
    let mut actions: Vec<(String, Action, Vec<String>, Vec<String>)> = Vec::new();
    let mut before: Vec<(String, String)> = Vec::new();
    let mut open: Option<Option<Vec<(String, u32)>>> = None;
    let not_erased = |names: &[String]| {
        names
            .iter()
            .filter(|d| !erased.contains(d))
            .cloned()
            .collect::<Vec<_>>()
    };
    // DECISION(erase-stops-what-holds-a-disk): with --erase, load stops the LVM, LUKS, RAID and
    // pools that hold the disk. Alternative: refuse, and say what to stop. User, 2026-11-13.
    for disk in held {
        let mut why: Vec<String> = Vec::new();
        let mut mine: Vec<(String, Action, Vec<String>)> = Vec::new();
        let mut edges: Vec<(String, String)> = Vec::new();
        // The disk, its partitions, and everything stacked on them.
        let mut queue: Vec<String> = std::iter::once(disk.clone())
            .chain(
                all.iter()
                    .filter(|b| b.parent.as_deref() == Some(disk.as_str()))
                    .map(|b| b.name.clone()),
            )
            .collect();
        let roots = queue.len();
        let mut i = 0;
        let mut key_of: Vec<(String, String)> = Vec::new();
        while i < queue.len() {
            let name = queue[i].clone();
            let is_root = i < roots;
            i += 1;
            let Some(b) = all.iter().find(|b| b.name == name) else {
                why.push(format!("{name} is in the stack, but not in /sys/block"));
                continue;
            };
            for h in &b.holders {
                if !queue.contains(h) {
                    queue.push(h.clone());
                }
            }
            let on_b = |x: &str| x == b.name || b.dm_name.as_deref() == Some(x);
            // Pools take no holders: each one with a vdev here is on top.
            for p in system
                .pools
                .iter()
                .filter(|p| p.devices.iter().any(|d| on_b(d)))
            {
                let key = format!("pool:{}", p.name);
                if !mine.iter().any(|(k, ..)| *k == key) {
                    let mut ok = true;
                    for m in system.mounts.iter().filter(|m| {
                        m.fstype == "zfs"
                            && (m.source == p.name || m.source.starts_with(&format!("{}/", p.name)))
                    }) {
                        why.push(format!(
                            "ZFS pool {}'s dataset {} is mounted at {}",
                            p.name, m.source, m.target
                        ));
                        ok = false;
                    }
                    for d in &p.devices {
                        let other = not_erased(&bases(all, d));
                        if !other.is_empty() {
                            why.push(format!(
                                "ZFS pool {} also has {d}, on {}, which isn't named with --erase",
                                p.name,
                                other.join(", ")
                            ));
                            ok = false;
                        }
                    }
                    if ok {
                        mine.push((
                            key.clone(),
                            Action::Pool(p.name.clone()),
                            vec![format!("pool {}", p.name)],
                        ));
                    }
                }
                edges.push((key.clone(), format!("dev:{name}")));
            }
            if is_root {
                continue;
            }
            // A holder: never mounted, swap or open, and only on erased disks.
            let d = describe(b);
            for (m, _) in system.mounts.iter().zip(&several).filter(|(m, devs)| {
                m.devno == b.devno
                    || on_b(&resolve_name(sys, &m.source))
                    || devs.contains(&b.name)
            }) {
                why.push(format!("{d} is mounted at {}", m.target));
            }
            if system.swaps.iter().any(|s| on_b(s)) {
                why.push(format!("{d} is in use as swap"));
            }
            let other = not_erased(&bases(all, &b.name));
            if !other.is_empty() {
                why.push(format!(
                    "{d} also sits on {}, which isn't named with --erase",
                    other.join(", ")
                ));
            }
            if b.kind == Kind::Dm {
                let counts = open.get_or_insert_with(|| dm_open_counts(sys));
                if let (Some(counts), Some(n)) = (counts.as_ref(), b.dm_name.as_ref()) {
                    let pools = system
                        .pools
                        .iter()
                        .filter(|p| p.devices.iter().any(|d| on_b(d)))
                        .count();
                    if let Some((_, c)) = counts.iter().find(|(x, _)| x == n) {
                        if *c as usize > b.holders.len() + pools {
                            why.push(format!("{d} is open (open count {c}, of which what's stacked on it accounts for {})", b.holders.len() + pools));
                        }
                    }
                }
            }
            let (key, action) = match (b.kind, b.dm_uuid.as_deref()) {
                (Kind::Md, _) => (format!("md:{}", b.name), Some(Action::Md(b.name.clone()))),
                (Kind::Dm, Some(u)) if u.starts_with("LVM-") => {
                    let Some(vgu) = lvm_vg_uuid(u) else {
                        why.push(format!(
                            "{d}: an LVM device whose UUID ({u}) names no volume group"
                        ));
                        continue;
                    };
                    let key = format!("lvm:{vgu}");
                    let mut act = None;
                    if !mine.iter().any(|(k, ..)| *k == key) {
                        // Every LV of the group goes; each is a holder to check.
                        for lv in all.iter().filter(|x| {
                            x.kind == Kind::Dm
                                && x.dm_uuid.as_deref().and_then(lvm_vg_uuid).as_deref()
                                    == Some(vgu.as_str())
                        }) {
                            if !queue.contains(&lv.name) {
                                queue.push(lv.name.clone());
                            }
                        }
                        let vg = b
                            .dm_name
                            .as_deref()
                            .and_then(crate::blockdev::split_lvm_dm_name)
                            .map(|(v, _)| v)
                            .unwrap_or_default();
                        let pvs: Vec<_> = system
                            .pvs
                            .iter()
                            .filter(|p| p.vg_uuid.replace('-', "") == vgu)
                            .collect();
                        if pvs.is_empty() || vg.is_empty() {
                            why.push(format!(
                                "{d}: which PVs its volume group {} has wasn't read",
                                if vg.is_empty() { "?" } else { &vg }
                            ));
                        }
                        for pv in &pvs {
                            let other = not_erased(&pv.disks);
                            if !other.is_empty() {
                                why.push(format!("volume group {vg} (of {d}) has the PV {}, on {}, which isn't named with --erase", pv.dev, other.join(", ")));
                            }
                        }
                        let paths = pvs
                            .iter()
                            .map(|p| {
                                match all
                                    .iter()
                                    .find(|x| x.name == p.dev)
                                    .and_then(|x| x.dm_name.as_ref())
                                {
                                    Some(n) => format!("/dev/mapper/{n}"),
                                    None => format!("/dev/{}", p.dev),
                                }
                            })
                            .collect();
                        act = Some(Action::Lvm { vg, pvs: paths });
                    }
                    (key, act)
                }
                (Kind::Dm, Some(u)) if u.starts_with("CRYPT-") => match &b.dm_name {
                    Some(n) => (format!("crypt:{n}"), Some(Action::Crypt(n.clone()))),
                    None => {
                        why.push(format!("{d}: a LUKS mapping with no dm name"));
                        continue;
                    }
                },
                (Kind::Dm, _) => match &b.dm_name {
                    Some(n) => (format!("dm:{n}"), Some(Action::Dm(n.clone()))),
                    None => {
                        why.push(format!("{d}: a device-mapper device with no dm name"));
                        continue;
                    }
                },
                _ => {
                    why.push(format!(
                        "{d} holds it, and load knows no way to let go of a {}",
                        b.kind.name()
                    ));
                    continue;
                }
            };
            key_of.push((b.name.clone(), key.clone()));
            match mine.iter_mut().find(|(k, ..)| *k == key) {
                Some((_, _, stops)) => {
                    if !stops.contains(&d) {
                        stops.push(d);
                    }
                }
                None => {
                    if let Some(a) = action {
                        mine.push((key.clone(), a, vec![d]));
                    }
                }
            }
            // What sits on it goes first.
            for h in &b.holders {
                edges.push((format!("dev:{h}"), key.clone()));
            }
        }
        // Device names in edges, to their actions' keys.
        let resolve = |k: &str| -> Option<String> {
            match k.strip_prefix("dev:") {
                Some(n) => key_of.iter().find(|(x, _)| x == n).map(|(_, k)| k.clone()),
                None => Some(k.to_string()),
            }
        };
        if !why.is_empty() {
            why.dedup();
            r.problems.push((disk.clone(), why.join("; ")));
            continue;
        }
        for (a, b) in edges {
            if let (Some(a), Some(b)) = (resolve(&a), resolve(&b)) {
                if a != b && !before.contains(&(a.clone(), b.clone())) {
                    before.push((a, b));
                }
            }
        }
        for (k, a, stops) in mine {
            match actions.iter_mut().find(|(x, ..)| *x == k) {
                Some((_, _, s, disks)) => {
                    for d in stops {
                        if !s.contains(&d) {
                            s.push(d);
                        }
                    }
                    if !disks.contains(disk) {
                        disks.push(disk.clone());
                    }
                }
                None => actions.push((k, a, stops, vec![disk.clone()])),
            }
        }
    }
    // A disk refused drops its own steps (and its problem refuses the whole
    // plan, so nothing runs).  Top-down: an action goes once everything that must precede it has.
    let mut done: Vec<String> = Vec::new();
    while done.len() < actions.len() {
        let next = actions.iter().find(|(k, ..)| {
            !done.contains(k)
                && before
                    .iter()
                    .filter(|(_, b)| b == k)
                    .all(|(a, _)| done.contains(a) || !actions.iter().any(|(x, ..)| x == a))
        });
        let Some((k, a, stops, disks)) = next else {
            r.problems.push((
                held.first().cloned().unwrap_or_default(),
                "what holds it stacks in a loop; nothing is let go".into(),
            ));
            r.steps.clear();
            return r;
        };
        done.push(k.clone());
        r.steps.push(Step {
            action: a.clone(),
            stops: stops.clone(),
            disks: disks.clone(),
        });
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::target::{HostPv, ImportedPool};
    use crate::mounts::Mount;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    const DMSETUP: &str = "dmsetup info -c --noheadings --separator : -o name,open";
    const VG: &str = "Yb3kFa0Pz1AbCdEfGhIjKlMnOpQrStUv";
    const VG_DASHED: &str = "Yb3kFa-0Pz1-AbCd-EfGh-IjKl-MnOp-QrStUv";

    fn strings(list: &[&str]) -> Vec<String> {
        list.iter().map(ToString::to_string).collect()
    }

    fn dev(name: &str, kind: Kind, slaves: &[&str]) -> BlockDev {
        BlockDev {
            name: name.into(),
            kind,
            devno: format!("9:{name}"),
            slaves: strings(slaves),
            ..BlockDev::default()
        }
    }

    fn disk(name: &str) -> BlockDev {
        dev(name, Kind::Disk, &[])
    }

    fn part(name: &str, disk: &str) -> BlockDev {
        BlockDev {
            parent: Some(disk.into()),
            ..dev(name, Kind::Partition, &[])
        }
    }

    fn md(name: &str, slaves: &[&str]) -> BlockDev {
        dev(name, Kind::Md, slaves)
    }

    fn dm(name: &str, dm_name: &str, uuid: &str, slaves: &[&str]) -> BlockDev {
        BlockDev {
            dm_name: Some(dm_name.into()),
            dm_uuid: Some(uuid.into()),
            ..dev(name, Kind::Dm, slaves)
        }
    }

    /// The dm uuid of vg0's LV number N.
    fn lv(n: u8) -> String {
        format!("LVM-{VG}{}", n.to_string().repeat(32))
    }

    fn pv(dev: &str, disks: &[&str]) -> HostPv {
        HostPv {
            dev: dev.into(),
            uuid: "x".into(),
            vg: "vg0".into(),
            vg_uuid: VG_DASHED.into(),
            disks: strings(disks),
        }
    }

    fn pool(name: &str, devices: &[&str]) -> ImportedPool {
        ImportedPool {
            name: name.into(),
            altroot: "-".into(),
            devices: strings(devices),
        }
    }

    fn mount(devno: &str, source: &str, fstype: &str, target: &str) -> Mount {
        Mount {
            devno: devno.into(),
            source: source.into(),
            fstype: fstype.into(),
            target: target.into(),
            ..Mount::default()
        }
    }

    /// DEVS, each also a holder of its slaves, as sysfs has it.
    fn system(mut devs: Vec<BlockDev>) -> System {
        // autorewritten
        for i in 0..devs.len() {
            let name = devs[i].name.clone();
            for slave in devs[i].slaves.clone() {
                if let Some(b) = devs.iter_mut().find(|b| b.name == slave) {
                    b.holders.push(name.clone());
                }
            }
        }
        System {
            disks: vec![],
            mounts: vec![],
            pools: vec![],
            pvs: vec![],
            devs,
            swaps: vec![],
        }
    }

    /// vdb2 a PV of vg0, with root and swap LVs active (`BackShot2`'s L3).
    fn lvm_system() -> System {
        // autorewritten
        let mut s = system(vec![
            disk("vdb"),
            part("vdb1", "vdb"),
            part("vdb2", "vdb"),
            disk("vdc"),
            dm("dm-0", "vg0-root", &lv(1), &["vdb2"]),
            dm("dm-1", "vg0-swap", &lv(2), &["vdb2"]),
        ]);
        s.pvs.push(pv("vdb2", &["vdb"]));
        s
    }

    /// The md array md127 across vdb1 and vdc1, with MORE on it.
    fn md_system(more: Vec<BlockDev>) -> System {
        // autorewritten
        let mut devs = vec![
            disk("vdb"),
            part("vdb1", "vdb"),
            disk("vdc"),
            part("vdc1", "vdc"),
            md("md127", &["vdb1", "vdc1"]),
        ];
        devs.extend(more);
        system(devs)
    }

    /// `plan`, dmsetup answering OPEN (None: it isn't there), and how often
    /// it was asked.
    fn plan_asking(
        s: &System,
        held: &[&str],
        erased: &[&str],
        open: Option<&str>,
    ) -> (Release, usize) {
        // autorewritten
        let tree = Tree::new("release");
        let mut runner = FakeRunner::default();
        if let Some(open) = open {
            runner = runner.with(DMSETUP, open);
        }
        let calls = runner.calls.clone();
        let sys = Sys::new(tree.root(), Box::new(runner), true);
        let r = plan(&sys, s, &strings(held), &strings(erased));
        assert!(calls.borrow().iter().all(|c| c == DMSETUP));
        let asked = calls.borrow().len();
        (r, asked)
    }

    /// The steps for HELD, all of them named with --erase.
    fn steps(s: &System, held: &[&str]) -> Vec<Step> {
        let (r, _) = plan_asking(s, held, held, None);
        assert_eq!(r.problems, vec![]);
        r.steps
    }

    /// What `steps` do.
    fn whats(s: &System, held: &[&str]) -> Vec<String> {
        steps(s, held).iter().map(Step::what).collect()
    }

    /// Why vdb, alone held and erased, can't be let go.
    fn refusal(s: &System) -> String {
        refusal_open(s, None)
    }

    fn refusal_open(s: &System, open: Option<&str>) -> String {
        let (r, _) = plan_asking(s, &["vdb"], &["vdb"], open);
        assert_eq!(r.steps, vec![]);
        let [(disk, why)] = &r.problems[..] else {
            panic!("not one problem: {:?}", r.problems);
        };
        assert_eq!(disk, "vdb");
        why.clone()
    }

    fn step(action: Action, stops: &[&str], disks: &[&str]) -> Step {
        Step {
            action,
            stops: strings(stops),
            disks: strings(disks),
        }
    }

    fn vg0_on(pvs: &[&str]) -> Action {
        Action::Lvm {
            vg: "vg0".into(),
            pvs: strings(pvs),
        }
    }

    #[test]
    fn lvm_on_an_erased_disk_is_deactivated() {
        let stops = ["dm-0 (vg0-root)", "dm-1 (vg0-swap)"];
        assert_eq!(
            steps(&lvm_system(), &["vdb"]),
            vec![step(vg0_on(&["/dev/vdb2"]), &stops, &["vdb"])]
        );
        // Nothing on it: nothing to do.
        assert_eq!(steps(&lvm_system(), &["vdc"]), vec![]);
        assert_eq!(steps(&lvm_system(), &[]), vec![]);
    }

    #[test]
    fn a_volume_group_on_another_disk_too_is_refused() {
        // autorewritten
        let mut s = lvm_system();
        s.pvs.push(pv("vdc1", &["vdc"]));
        assert_eq!(
            refusal(&s),
            "volume group vg0 (of dm-0 (vg0-root)) has the PV vdc1, on vdc, \
             which isn't named with --erase"
        );
        // Both disks named: the group goes, PVs on both.
        let both = ["vdb", "vdc"];
        let (r, _) = plan_asking(&s, &["vdb"], &both, None);
        assert_eq!(r.problems, vec![]);
        assert_eq!(r.steps[0].action, vg0_on(&["/dev/vdb2", "/dev/vdc1"]));

        // An LV of the group that sits on the other disk is checked too.
        s.devs.push(part("vdc1", "vdc"));
        s.devs.push(dm("dm-2", "vg0-home", &lv(3), &["vdc1"]));
        let (r, _) = plan_asking(&s, &["vdb"], &both, None);
        assert_eq!(r.steps[0].stops.last().unwrap(), "dm-2 (vg0-home)");
        s.mounts
            .push(mount("9:dm-2", "/dev/mapper/vg0-home", "ext4", "/home"));
        let (r, _) = plan_asking(&s, &["vdb"], &both, None);
        assert_eq!(r.steps, vec![]);
        assert_eq!(r.problems[0].1, "dm-2 (vg0-home) is mounted at /home");
    }

    #[test]
    fn a_volume_group_with_unread_pvs_is_refused() {
        // autorewritten
        let mut s = lvm_system();
        s.pvs[0].vg_uuid = "another".into();
        assert_eq!(
            refusal(&s),
            "dm-0 (vg0-root): which PVs its volume group vg0 has wasn't read"
        );
        // No VG in the dm name; the PV elsewhere is told all the same.
        let mut s = system(vec![disk("vdb"), dm("dm-0", "nodash", &lv(1), &["vdb"])]);
        s.pvs.push(pv("vdc1", &["vdc"]));
        assert_eq!(
            refusal(&s),
            "dm-0 (nodash): which PVs its volume group ? has wasn't read; \
             volume group  (of dm-0 (nodash)) has the PV vdc1, on vdc, \
             which isn't named with --erase"
        );
    }

    #[test]
    fn a_pv_on_a_mapping_goes_by_its_dm_name() {
        // autorewritten
        let mut s = system(vec![
            disk("vdb"),
            dm("dm-0", "cr", "CRYPT-LUKS2-abc-cr", &["vdb"]),
            dm("dm-1", "vg0-root", &lv(1), &["dm-0"]),
        ]);
        s.pvs.push(pv("dm-0", &["vdb"]));
        assert_eq!(
            steps(&s, &["vdb"]),
            vec![
                step(vg0_on(&["/dev/mapper/cr"]), &["dm-1 (vg0-root)"], &["vdb"]),
                step(Action::Crypt("cr".into()), &["dm-0 (cr)"], &["vdb"]),
            ]
        );
    }

    /// `lvm_system`, dm-0 holding a LUKS mapping, dm-3, with a pool on it.
    fn pool_on_luks_on_lvm() -> System {
        // autorewritten
        let mut s = lvm_system();
        s.devs[4].holders.push("dm-3".into());
        s.devs.push(dm(
            "dm-3",
            "cryptroot",
            "CRYPT-LUKS2-abc-cryptroot",
            &["dm-0"],
        ));
        s.pools.push(pool("tank", &["dm-3"]));
        s
    }

    #[test]
    fn luks_on_lvm_closes_top_down() {
        // autorewritten
        let mut s = pool_on_luks_on_lvm();
        let all = [
            "ZFS pool tank exported",
            "LUKS mapping cryptroot closed",
            "volume group vg0 deactivated",
        ];
        assert_eq!(whats(&s, &["vdb"]), all);
        assert_eq!(steps(&s, &["vdb"])[0].stops, ["pool tank"]);
        // A vdev by its dm name is the same one.
        s.pools[0].devices = strings(&["cryptroot"]);
        assert_eq!(whats(&s, &["vdb"]), all);
        // On the group's second LV it is met after the group, and goes first.
        let mut s = lvm_system();
        s.pools.push(pool("tank", &["dm-1"]));
        assert_eq!(whats(&s, &["vdb"]), [all[0], all[2]]);
    }

    #[test]
    fn an_open_mapping_is_refused() {
        // autorewritten
        let s = pool_on_luks_on_lvm();
        // As open as what's stacked on it makes it (cryptroot's pool, too).
        let sound = "vg0-root:1\nvg0-swap:0\ncryptroot:1\n";
        let (r, asked) = plan_asking(&s, &["vdb"], &["vdb"], Some(sound));
        assert_eq!((r.problems, r.steps.len(), asked), (vec![], 3, 1));
        assert_eq!(
            refusal_open(&s, Some("vg0-root:1\nvg0-swap:0\ncryptroot:2\n")),
            "dm-3 (cryptroot) is open (open count 2, of which what's stacked on it accounts for 1)"
        );
        assert_eq!(
            refusal_open(&s, Some("vg0-swap:1\n")),
            "dm-1 (vg0-swap) is open (open count 1, of which what's stacked on it accounts for 0)"
        );
    }

    #[test]
    fn dmsetup_is_asked_once_and_only_of_mappings() {
        // autorewritten
        let both = ["vdb", "vdc"];
        let s = system(vec![
            disk("vdb"),
            disk("vdc"),
            dm("dm-0", "a", "", &["vdb"]),
            dm("dm-1", "b", "", &["vdc"]),
        ]);
        assert_eq!(plan_asking(&s, &both, &both, Some("a:0\n")).1, 1);
        // Nor again when it isn't there.
        assert_eq!(plan_asking(&s, &both, &both, None).1, 1);
        assert_eq!(plan_asking(&md_system(vec![]), &both, &both, None).1, 0);
    }

    #[test]
    fn a_pool_with_a_dataset_mounted_is_refused() {
        // autorewritten
        let mut s = lvm_system();
        s.pools.push(pool("tank", &["vdb1"]));
        s.mounts = vec![
            // Another pool's, and no dataset at all.
            mount("0:97", "tankx", "zfs", "/x"),
            mount("0:98", "tank/nfs", "nfs", "/nfs"),
        ];
        assert_eq!(steps(&s, &["vdb"]).len(), 2);
        s.mounts.push(mount("0:99", "tank/home", "zfs", "/home"));
        s.mounts.push(mount("0:100", "tank", "zfs", "/tank"));
        assert_eq!(
            refusal(&s),
            "ZFS pool tank's dataset tank/home is mounted at /home; \
             ZFS pool tank's dataset tank is mounted at /tank"
        );
    }

    #[test]
    fn a_pool_with_a_vdev_elsewhere_is_refused() {
        // autorewritten
        let mut s = lvm_system();
        s.pools.push(pool("tank", &["vdb1", "vdc", "gone"]));
        assert_eq!(
            refusal(&s),
            "ZFS pool tank also has vdc, on vdc, which isn't named with --erase; \
             ZFS pool tank also has gone, on gone, which isn't named with --erase"
        );
        // Met at two of its vdevs, it is refused for a reason once.
        s.pools[0].devices = strings(&["vdb1", "vdb2", "vdc"]);
        assert_eq!(
            refusal(&s),
            "ZFS pool tank also has vdc, on vdc, which isn't named with --erase"
        );
        // On two erased disks it is exported once, for both.
        assert_eq!(
            steps(&s, &["vdc", "vdb"])[0],
            step(Action::Pool("tank".into()), &["pool tank"], &["vdc", "vdb"])
        );
    }

    #[test]
    fn md_with_a_member_elsewhere_is_refused() {
        // autorewritten
        let s = md_system(vec![]);
        assert_eq!(
            refusal(&s),
            "md127 also sits on vdc, which isn't named with --erase"
        );
        // Named twice, a disk is still told once.
        assert_eq!(
            steps(&s, &["vdb", "vdc", "vdb"]),
            vec![step(
                Action::Md("md127".into()),
                &["md127"],
                &["vdb", "vdc"]
            )]
        );
    }

    #[test]
    fn md_under_lvm_stops_after_the_group() {
        let mut s = md_system(vec![dm("dm-0", "vg0-root", &lv(1), &["md127"])]);
        s.pvs.push(pv("md127", &["vdb", "vdc"]));
        let steps = steps(&s, &["vdb", "vdc"]);
        assert_eq!(steps[0].action, vg0_on(&["/dev/md127"]));
        assert_eq!(steps[1].what(), "md array md127 stopped");
        assert_eq!(steps.len(), 2);
    }

    #[test]
    fn mounted_or_swap_lv_is_refused() {
        // autorewritten
        let mut s = lvm_system();
        s.swaps = strings(&["dm-1", "vg0-swap"]);
        s.mounts
            .push(mount("9:dm-0", "/dev/mapper/vg0-root", "ext4", "/mnt/old"));
        // By its source alone: a kernel name, or a dm name.
        s.mounts.push(mount("0:40", "/dev/dm-0", "btrfs", "/a"));
        s.mounts.push(mount("0:41", "vg0-root", "btrfs", "/b"));
        assert_eq!(
            refusal(&s),
            "dm-0 (vg0-root) is mounted at /mnt/old; dm-0 (vg0-root) is mounted at /a; \
             dm-0 (vg0-root) is mounted at /b; dm-1 (vg0-swap) is in use as swap"
        );
    }

    #[test]
    fn one_holders_reasons_come_in_order() {
        // autorewritten
        let mut s = system(vec![
            disk("vdb"),
            disk("vdc"),
            dm("dm-0", "x", "LVM-short", &["vdb", "vdc"]),
        ]);
        s.pools.push(pool("tank", &["x"]));
        s.mounts.push(mount("9:dm-0", "x", "ext4", "/x"));
        s.swaps.push("x".into());
        assert_eq!(
            refusal_open(&s, Some("x:2\n")),
            "ZFS pool tank also has x, on vdc, which isn't named with --erase; \
             dm-0 (x) is mounted at /x; dm-0 (x) is in use as swap; \
             dm-0 (x) also sits on vdc, which isn't named with --erase; \
             dm-0 (x) is open (open count 2, of which what's stacked on it accounts for 1); \
             dm-0 (x): an LVM device whose UUID (LVM-short) names no volume group"
        );
    }

    #[test]
    fn a_holder_load_cant_name_or_stop_is_refused() {
        // autorewritten
        let luks = BlockDev {
            dm_uuid: Some("CRYPT-LUKS2-abc".into()),
            ..dev("dm-1", Kind::Dm, &["vdb"])
        };
        let mut s = system(vec![
            disk("vdb"),
            dev("dm-0", Kind::Dm, &["vdb"]),
            luks,
            dev("loop0", Kind::Loop, &["vdb"]),
        ]);
        s.devs[0].holders.push("gone".into());
        assert_eq!(
            refusal(&s),
            "dm-0: a device-mapper device with no dm name; dm-1: a LUKS mapping with no dm name; \
             loop0 holds it, and load knows no way to let go of a loop; \
             gone is in the stack, but not in /sys/block"
        );
    }

    #[test]
    fn two_stacks_go_in_the_order_met() {
        // autorewritten
        // What waited for z goes before w, which was met later.
        let s = system(vec![
            disk("vdb"),
            disk("vdc"),
            dm("dm-0", "x", "", &["vdb"]),
            dm("dm-1", "y", "mpath-1", &["vdb"]),
            dm("dm-2", "z", "", &["dm-0"]),
            dm("dm-3", "w", "", &["vdc"]),
        ]);
        let removed = ["y", "z", "x", "w"].map(|n| format!("device-mapper device {n} removed"));
        assert_eq!(whats(&s, &["vdb", "vdc"]), removed);
        assert_eq!(
            steps(&s, &["vdc"]),
            vec![step(Action::Dm("w".into()), &["dm-3 (w)"], &["vdc"])]
        );
    }

    #[test]
    fn a_refused_disk_keeps_the_others_steps() {
        // autorewritten
        let s = system(vec![
            disk("vdb"),
            disk("vdc"),
            dev("loop0", Kind::Loop, &["vdb"]),
            md("md1", &["vdb"]),
            md("md2", &["vdc"]),
        ]);
        let both = ["vdb", "vdc"];
        let (r, _) = plan_asking(&s, &both, &both, None);
        assert_eq!(
            r.steps,
            vec![step(Action::Md("md2".into()), &["md2"], &["vdc"])]
        );
        let why = "loop0 holds it, and load knows no way to let go of a loop";
        assert_eq!(r.problems, vec![("vdb".to_string(), why.to_string())]);
    }

    #[test]
    fn a_stack_in_a_loop_is_refused() {
        // autorewritten
        // vg0 on a mapping on an LV of vg0: neither can go first.
        let mut s = system(vec![
            disk("vdc"),
            disk("vdb"),
            dm("dm-0", "vg0-a", &lv(1), &["vdb"]),
            dm("dm-1", "cr", "CRYPT-LUKS2-abc-cr", &["dm-0"]),
            dm("dm-2", "vg0-b", &lv(2), &["dm-1"]),
            md("md1", &["vdc"]),
        ]);
        s.pvs.push(pv("vdb", &["vdb"]));
        let (r, _) = plan_asking(&s, &["vdc", "vdb"], &["vdc", "vdb"], None);
        assert_eq!(r.steps, vec![]);
        let why = "what holds it stacks in a loop; nothing is let go";
        assert_eq!(r.problems, vec![("vdc".to_string(), why.to_string())]);

        // An LV on an LV of its own group (a thin pool) is no loop.
        s.devs[4].slaves = strings(&["dm-0"]);
        s.devs[2].holders = strings(&["dm-2"]);
        assert_eq!(whats(&s, &["vdb"]), ["volume group vg0 deactivated"]);
    }

    #[test]
    fn bases_go_down_to_the_disks() {
        // autorewritten
        let s = md_system(vec![dm("dm-0", "vg0-root", &lv(1), &["md127", "vdc1"])]);
        let on = |name: &str| bases(&s.devs, name);
        assert_eq!(on("dm-0"), ["vdb", "vdc"]);
        assert_eq!(on("vg0-root"), ["vdb", "vdc"]);
        assert_eq!(on("vdc1"), ["vdc"]);
        assert_eq!(on("gone"), ["gone"]);
        assert_eq!(bases(&[], "vdb"), ["vdb"]);
        // A mapping without slaves is its own base, by its kernel name.
        assert_eq!(bases(&[dm("dm-7", "zero", "", &[])], "zero"), ["dm-7"]);
    }

    #[test]
    fn bases_stop_17_slaves_down() {
        // autorewritten
        let mut chain: Vec<_> = (0..20)
            .map(|i| md(&format!("md{i}"), &[&format!("md{}", i + 1)]))
            .collect();
        chain.push(part("md20", "vdb"));
        assert_eq!(bases(&chain, "md0"), ["md17"]);
        assert_eq!(bases(&chain, "md3"), ["vdb"]);
        // A loop ends there too.
        let ring = [md("md0", &["md1"]), md("md1", &["md0"])];
        assert_eq!(bases(&ring, "md0"), ["md1"]);
    }

    #[test]
    fn a_stack_goes_up_to_every_holder() {
        // autorewritten
        let mut s = md_system(vec![
            part("md127p1", "md127"),
            dm("dm-0", "vg0-root", &lv(1), &["md127", "vdb1"]),
            dm("dm-1", "cr", "CRYPT-", &["dm-0"]),
            md("md5", &["vdb"]),
        ]);
        s.devs[1].holders.push("gone".into());
        // Breadth first, each once; md127's own partition isn't followed.
        assert_eq!(
            stack(&s.devs, "vdb"),
            ["vdb", "vdb1", "md5", "md127", "dm-0", "gone", "dm-1"]
        );
        assert_eq!(stack(&s.devs, "cr"), ["cr"]);
        assert_eq!(stack(&[], "vdb"), ["vdb"]);
    }

    #[test]
    fn lvm_vg_uuid_cuts_only_on_a_char_boundary() {
        // autorewritten
        let of = |rest: &str| lvm_vg_uuid(&format!("LVM-{rest}"));
        let lv = "a".repeat(32);
        assert_eq!(of(&format!("{VG}{lv}")).as_deref(), Some(VG));
        // lvm2's id alphabet has '!' and '#' too (pvcreate --uuid).
        let odd = "Yb3kFa0Pz1Ab!dEfGhIjKlMn#pQrStUv";
        assert_eq!(of(&format!("{odd}{lv}")).as_deref(), Some(odd));
        assert_eq!(of(&format!("{}é{lv}", "a".repeat(31))), None);
        assert_eq!(of(&format!("{}\u{FFFD}{lv}", "a".repeat(30))), None);
        assert_eq!(of(&"a".repeat(31)), None);
        assert_eq!(lvm_vg_uuid(&format!("CRYPT-LUKS2-{VG}")), None);
    }

    #[test]
    fn dm_open_counts_drops_lines_without_a_count() {
        // autorewritten
        let counts = |answer: Option<&str>| {
            let tree = Tree::new("release-open");
            let mut runner = FakeRunner::default();
            if let Some(answer) = answer {
                runner = runner.with(DMSETUP, answer);
            }
            dm_open_counts(&Sys::new(tree.root(), Box::new(runner), true))
        };
        let odd = "  a:b:1\ny : 0\nz:+2\nno colon\nempty:\nminus:-1\nbig:4294967296\n";
        let told = [("a:b", 1), ("y ", 0), ("z", 2)].map(|(n, c)| (n.to_string(), c));
        assert_eq!(counts(Some(odd)), Some(told.to_vec()));
        assert_eq!(counts(Some("")), Some(vec![]));
        assert_eq!(counts(None), None);
    }
}
