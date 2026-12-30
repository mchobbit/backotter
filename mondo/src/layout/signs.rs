//! Signs of encryption, ZFS and RAID, in every source that can have one.  No
//! layout has any of these: a sign nobody looks at gives a plain disk where an
//! encrypted one was.  Of a btrfs on several devices: `btrfs::alone`.

use super::conf::Cmdline;
use super::facts::Facts;
use super::fdisk::{Disk, PartKind};
use super::grubcfg::GrubFacts;
use super::mountlist::{MountRow, RowSize};
use super::refuse::{GRUB_LINES, bad_format, can_make, command_lines, needed, words};
use super::{Found, btrfs, fs, volumes};
use crate::entry::show;
use crate::report::Refusal;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

/// Encryption, ZFS and RAID, by every source that can be read.
pub(super) fn check(facts: &Facts) -> Result<(), Refusal> {
    let seen = Seen::of(facts);
    seen.luks()?;
    seen.file_systems()?;
    seen.md()?;
    seen.mapped()?;
    seen.unknown()
}

/// Every file system that must come back is of a kind that can be made.
pub(super) fn formats(facts: &Facts) -> Result<(), Refusal> {
    // autoreviewed: original kept
    outside(facts)?;
    let rows = facts.mountlist.here().into_iter().flatten();
    for r in rows.filter(|r| r.mount.starts_with('/') && needed(facts, &r.mount)) {
        let format = fs::format_of(facts, r);
        if !can_make(format) {
            return Err(bad_format(&show(r.mount.as_bytes()), format));
        }
    }
    Ok(())
}

/// The one of OPTIONS, a mount's, that has the file system's log or its data on
/// a second device.
pub(super) fn aside(options: &str) -> Option<&str> {
    const ASIDE: [&str; 4] = ["logdev=", "rtdev=", "journal_path=", "journal_dev="];
    let mut options = options.split(',');
    options.find(|o| ASIDE.iter().any(|x| o.starts_with(x)))
}

/// A file system that needs a second device: `load` would make it on one, and
/// then the option in fstab keeps it from being mounted.
fn outside(facts: &Facts) -> Result<(), Refusal> {
    // autoreviewed: original kept
    let lines = facts.fstab.here().into_iter().flatten();
    let lines = lines.map(|l| (&l.file, &l.options));
    let mounts = facts.mounts.here().into_iter().flatten();
    let all = lines.chain(mounts.map(|m| (&m.target, &m.options)));
    for (at, options) in all.filter(|(at, _)| needed(facts, at)) {
        if let Some(o) = aside(options) {
            let (at, o) = (show(at.as_bytes()), show(o.as_bytes()));
            return Err(Refusal::new(
                "fs_unsupported",
                format!(
                    "{at} has its log or its data on another device ({o}), which `bko-mondo \
                     layout` can't make yet"
                ),
            ));
        }
    }
    Ok(())
}

/// The devices of device-mapper's that are no volumes of LVM's, and were
/// mounted by hand with nothing of them in the backup: another disk than the
/// system's, as the one the ISOs were written to may be.  With their mount
/// points.
pub(super) fn apart(facts: &Facts) -> BTreeSet<(String, String)> {
    let seen = Seen::of(facts);
    let all = seen.apart().map(|u| (u.device.clone(), u.mount.clone()));
    all.collect()
}

/// The partition of D that is encrypted by its type.
pub(super) fn encrypted_part(d: &Disk) -> Option<&str> {
    let mut parts = d.parts.iter();
    parts.find(|p| is_luks(&p.kind)).map(|p| p.device.as_str())
}

/// A device and what fstab, the mountlist, `mount` or `df` says is on it.
struct Use {
    /// `/dev/vda3`, or fstab's spec.
    device: String,
    mount: String,
    format: String,
    /// It is the system's, or the backup has files of it: it can't be left
    /// out.
    needed: bool,
    /// By fstab or the mountlist, not only by `mount` or `df`.
    recorded: bool,
}

/// How much a device belongs to the system, by the place it is named in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Weight {
    /// The system is on it, or can't start without it.
    Own,
    /// It was there at the backup.
    There,
    /// It may be long gone: `resume=` of an installer's.
    Old,
}

struct Seen<'a> {
    facts: &'a Facts,
    uses: Vec<Use>,
    /// As device-mapper has them, `vg-root`.
    volumes: BTreeSet<String>,
    groups: BTreeSet<String>,
    /// The physical volumes, as LVM's own files and Mindi have them, and
    /// where.
    pvs: BTreeMap<String, String>,
}

impl<'a> Seen<'a> {
    fn of(facts: &'a Facts) -> Self {
        // autorewritten
        let mut groups: BTreeSet<String> = facts.lvm_backups.keys().cloned().collect();
        let commands = facts.lvm_commands.here().into_iter();
        groups.extend(commands.flat_map(|c| &c.groups).map(|g| g.name.clone()));
        let mut volumes = BTreeSet::new();
        for (vg, lv) in volumes::known(facts) {
            volumes.insert(volumes::dm_name(&vg, &lv));
            groups.insert(vg);
        }
        Self {
            facts,
            uses: uses(facts),
            volumes,
            groups,
            pvs: pvs(facts),
        }
    }

    /// Every device a record names, and where.
    fn devices(&self) -> Vec<(Weight, String, String)> {
        // autorewritten
        let facts = self.facts;
        let mut all = Vec::new();
        let mut add = |w, device: &str, place: String| all.push((w, device.to_string(), place));
        for u in self.own() {
            let how = if u.mount.starts_with('/') { "at" } else { "as" };
            add(Weight::Own, &u.device, format!("{how} {}", u.mount));
        }
        for (pv, place) in &self.pvs {
            add(Weight::Own, pv, format!("in {place}"));
        }
        for (what, line) in self.command_lines() {
            for (key, value) in line.iter() {
                let Some(value) = value else { continue };
                let weight = if key == "root" {
                    Weight::Own
                } else {
                    Weight::Old
                };
                add(weight, value, format!("as {key}= in {what}"));
            }
        }
        let resume = facts.resume.here().into_iter();
        for device in resume.flat_map(|r| r.every("RESUME")) {
            let place = "in /etc/initramfs-tools/conf.d/resume";
            add(Weight::Old, device, place.into());
        }
        for (device, _) in &facts.excluded {
            add(Weight::Old, device, "in Mondo's log".into());
        }
        let apart: BTreeSet<&str> = self.apart().map(|u| u.device.as_str()).collect();
        for d in self.disks().filter(|d| !apart.contains(d.device.as_str())) {
            let place = "in the list of disks in Mondo's log";
            add(Weight::There, &d.device, place.into());
        }
        all
    }

    fn disks(&self) -> impl Iterator<Item = &'a Disk> {
        self.facts.fdisk.here().into_iter().flatten()
    }

    /// The uses that make a device the system's.
    fn own(&self) -> impl Iterator<Item = &Use> {
        self.uses.iter().filter(|u| u.recorded || u.needed)
    }

    /// The uses of devices that are none of the system's.
    fn apart(&self) -> impl Iterator<Item = &Use> {
        // Without the list of mounts nobody has counted the files there.
        let counted = self.facts.mounts.here().is_some();
        let own: BTreeSet<&str> = self.own().map(|u| u.device.as_str()).collect();
        self.uses.iter().filter(move |u| {
            counted && self.odd(&u.device).is_some() && !own.contains(u.device.as_str())
        })
    }

    /// The name of DEVICE, if it is one of device-mapper's, but no volume of
    /// LVM's that a record has, no multipath and no RAID of a BIOS.
    fn odd<'d>(&self, device: &'d str) -> Option<&'d str> {
        let name = mapped(device)?;
        // By its link `dm-uuid-LVM-...` it is a volume too.
        let volume = self.volumes.contains(name) || name.starts_with("LVM-");
        let known = volume || multipath(name) || dmraid(name);
        (!known).then_some(name)
    }

    /// Whether NAME, an `odd` one, is of a group that a record has: a volume
    /// that is gone, or a part of another.
    fn of_group(&self, name: &str) -> bool {
        volumes::undo(name).is_some_and(|(vg, _)| self.groups.contains(&vg))
    }

    /// GRUB's modules, by each of its menus and by the files that can't be used.
    fn modules(&self) -> impl Iterator<Item = &String> {
        let facts = self.facts;
        let stubs = facts.esps.iter().flat_map(|e| e.stubs.values());
        let menus = facts.grub_cfg.values().chain(stubs);
        let menus = menus.filter_map(Found::here);
        let all = menus.chain(facts.unused.iter().map(|u| &u.words));
        all.flat_map(|g: &GrubFacts| &g.modules)
    }

    /// The first of GRUB's modules that is one of NAMES.
    fn module(&self, names: &[&str]) -> Option<&String> {
        self.modules().find(|m| names.contains(&m.as_str()))
    }

    /// Every command line that the backup has, whether it was in force or not: with
    /// those that a later line of the same file is over, and with the words in files
    /// that can't be used.
    fn command_lines(&self) -> Vec<(String, Cow<'a, Cmdline>)> {
        // autorewritten
        let facts = self.facts;
        let mut all = command_lines(facts);
        for (file, set) in facts.grub_settings() {
            for (key, value) in &set.over {
                if GRUB_LINES.contains(&key.as_str()) {
                    all.push((format!("{key} in {file}"), Cow::Owned(words(value))));
                }
            }
        }
        let unused = facts.unused.iter();
        all.extend(unused.map(|u| (u.what.clone(), Cow::Borrowed(&u.words.cmdline))));
        all
    }

    /// The first word of a command line that `is`: where the line is from, and the
    /// word's name.
    fn word(&self, is: impl Fn(&str, Option<&str>) -> bool) -> Option<(String, String)> {
        self.command_lines().into_iter().find_map(|(what, line)| {
            let (key, _) = line.iter().find(|(k, v)| is(k, v.as_deref()))?;
            Some((what, key.clone()))
        })
    }

    /// A partition of a type that `is`, on a disk with something of the
    /// system, and nothing that the records have is on it.  One that is in
    /// use has its type from what was there before.
    fn unused(&self, is: impl Fn(&PartKind) -> bool) -> Option<&'a str> {
        let used: BTreeSet<&str> = self.uses.iter().map(|u| u.device.as_str()).collect();
        let used = |d: &str| used.contains(d) || self.pvs.contains_key(d);
        let ours = |d: &&Disk| d.parts.iter().any(|p| used(&p.device));
        let mut parts = self.disks().filter(ours).flat_map(|d| &d.parts);
        let part = parts.find(|p| is(&p.kind) && !used(&p.device))?;
        Some(&part.device)
    }

    /// Whether a source that lists what is encrypted is there: by now, none
    /// lists anything.  `GRUB_ENABLE_CRYPTODISK=y` says no more than that GRUB
    /// may open a disk: elementary OS and Mageia set it on every machine.
    fn none_encrypted(&self) -> bool {
        let facts = self.facts;
        let disks = facts.fdisk.here().is_some() || facts.partitions.here().is_some();
        facts.crypttab.here().is_some() || facts.mounts.here().is_some() && disks
    }

    /// A file that says, or may say, that GRUB can open encrypted disks, and how: any
    /// of those with GRUB's settings, whichever is read last.  What is over it can be in
    /// an `if`, and of a file that can't be used only the name of the setting is sure.
    fn grub_opens(&self) -> Option<(String, &'static str)> {
        // autorewritten
        const KEY: &str = "GRUB_ENABLE_CRYPTODISK";
        // A value that the shell has to work out can be `y`.
        let yes = |v: &str| v == "y" || v.contains(['$', '`']);
        let mut files = self.facts.grub_settings();
        if let Some((file, _)) = files.find(|(_, set)| set.every(KEY).any(yes)) {
            return Some((file, "GRUB_ENABLE_CRYPTODISK=y"));
        }
        let mut unused = self.facts.unused.iter();
        let file = unused.find(|u| u.text.contains(KEY))?;
        Some((file.what.clone(), "a line with GRUB_ENABLE_CRYPTODISK"))
    }
}

/// What the records say is on a device: the mountlist first, then fstab and Mondo's
/// copy of it, `mount` and `df`.
fn uses(facts: &Facts) -> Vec<Use> {
    // autorewritten
    let mut all = Vec::new();
    let mut add = |recorded, device: &str, mount: &str, format: &str| {
        all.push(Use {
            device: device.into(),
            mount: mount.into(),
            format: format.into(),
            needed: needed(facts, mount),
            recorded,
        });
    };
    for r in facts.mountlist.here().into_iter().flatten() {
        add(true, &r.device, &r.mount, &r.format);
    }
    let fstabs = [&facts.fstab, &facts.fstab_copy].into_iter();
    for l in fstabs.filter_map(Found::here).flatten() {
        add(true, &l.spec, &l.file, &l.fstype);
    }
    for m in facts.mounts.here().into_iter().flatten() {
        add(false, &m.source, &m.target, &m.fstype);
    }
    for d in facts.df.here().into_iter().flatten() {
        add(false, &d.device, &d.target, &d.kind);
    }
    all
}

/// The physical volumes, and where each is named: the last place, if in more.
fn pvs(facts: &Facts) -> BTreeMap<String, String> {
    // autorewritten
    let mut all = BTreeMap::new();
    for d in facts.lvm_devices.here().into_iter().flatten() {
        let place = "/etc/lvm/devices/system.devices";
        all.insert(d.device.clone(), place.into());
    }
    if let Some(c) = facts.lvm_commands.here() {
        let listed = c.groups.iter().flat_map(|g| &g.pvs).chain(&c.pvs);
        all.extend(listed.map(|pv| (pv.clone(), "i-want-my-lvm".into())));
    }
    for (vg, file) in &facts.lvm_backups {
        let Some(text) = file.here() else { continue };
        for pv in text.group.arr_at(&["physical_volumes"]) {
            let hint = pv.get_str("device_hint").unwrap_or_default();
            all.insert(hint.into(), format!("/etc/lvm/backup/{vg}"));
        }
    }
    all
}

impl Seen<'_> {
    /// What says by itself that something is encrypted.
    fn luks(&self) -> Result<(), Refusal> {
        // autorewritten
        let facts = self.facts;
        let no = |what: &str, how: &str| Err(luks(what, how, true));
        if let Some(name) = facts.crypttab.here().and_then(|c| c.first()) {
            return no(name, "it is in /etc/crypttab");
        }
        let opens = |k: &str, v: Option<&str>| match k {
            "cryptdevice" | "cryptopts" | "cryptkey" => true,
            // `rd.luks=0` turns it off.
            _ if k.starts_with("rd.luks") || k.starts_with("luks") => {
                !matches!(v, Some("0" | "no"))
            }
            _ => false,
        };
        if let Some((what, word)) = self.word(opens) {
            return no("a disk", &format!("{word} in {what}"));
        }
        // LVM's `system.devices`, with another line that isn't understood.
        let by_id = |k: &str, v: Option<&str>| k == "IDTYPE" && v == Some("crypt_uuid");
        if let Some((what, _)) = self.word(by_id) {
            return no("a disk", &format!("it is a crypt_uuid in {what}"));
        }
        if let Some(u) = self.uses.iter().find(|u| u.format.starts_with("crypto_")) {
            return no(&u.device, &u.format);
        }
        let named = |device: &str| {
            let name = device.to_ascii_lowercase();
            name.contains("luks") || name.contains("crypt")
        };
        let stray = |device: &str| self.odd(device).is_some_and(|n| !self.of_group(n));
        let mut devices = self.devices().into_iter();
        if let Some((_, device, place)) = devices.find(|(_, d, _)| stray(d) && named(d)) {
            return no(&format!("{device} {place}"), "by its name");
        }
        let mut entries = facts.lvm_devices.here().into_iter().flatten();
        if let Some(d) = entries.find(|d| d.kind == "crypt_uuid") {
            let how = "it is a crypt_uuid in /etc/lvm/devices/system.devices";
            return no(&d.device, how);
        }
        if let Some(part) = self.unused(is_luks) {
            return no(part, "by its partition type");
        }
        if let Some(m) = self.module(&["luks", "luks2", "cryptodisk"]) {
            return no("a disk", &format!("grub.cfg loads GRUB's module {m}"));
        }
        if !self.none_encrypted()
            && let Some((file, line)) = self.grub_opens()
        {
            let how = format!(
                "{line} in {}, and the backup has neither /etc/crypttab nor the log's lists of \
                 mounts and disks, which would say that nothing was",
                show(file.as_bytes())
            );
            return Err(luks("a disk", &how, false));
        }
        // The initramfs has the key from here.
        let mut names = facts.names.kept.keys();
        if let Some(n) = names.find(|n| super::names::key(n)) {
            return no("a disk", &format!("the backup has /{n}"));
        }
        Ok(())
    }

    /// ZFS, and a btrfs that only GRUB tells of.
    fn file_systems(&self) -> Result<(), Refusal> {
        // autorewritten
        let zfs = |what: &str| Err(bad_format(what, "zfs"));
        let root = |k: &str, v: Option<&str>| {
            k == "root" && v.is_some_and(|v| v.to_ascii_lowercase().starts_with("zfs"))
        };
        if self.word(root).is_some() {
            return zfs("/");
        }
        if self.facts.names.kept.contains_key("etc/zfs/zpool.cache") {
            return zfs("a pool (/etc/zfs/zpool.cache is there)");
        }
        // A pool is no device, so what is below its mount point counts as files of
        // the file system above.
        if let Some(u) = self.uses.iter().find(|u| u.format == "zfs") {
            return zfs(&show(u.mount.as_bytes()));
        }
        if let Some(m) = self.module(&["zfs"]) {
            return zfs(&format!("/boot (grub.cfg loads {m})"));
        }
        // GRUB reads one that no record has.
        let known = self.uses.iter().any(|u| u.format == btrfs::KIND);
        if !known && let Some(m) = self.module(&[btrfs::KIND]) {
            return Err(Refusal::new(
                btrfs::KIND,
                format!(
                    "grub.cfg loads GRUB's module {m}, so that /boot is on a btrfs, but no other \
                     record has one"
                ),
            ));
        }
        let kind = |k: &PartKind| matches!(k, PartKind::Gpt(n) if n.contains("ZFS"));
        if let Some(part) = self.unused(kind) {
            return zfs(&format!("{part} (by its partition type)"));
        }
        Ok(())
    }

    fn md(&self) -> Result<(), Refusal> {
        // autorewritten
        let facts = self.facts;
        let no = |what: &str| {
            Err(Refusal::new(
                "md",
                format!(
                    "{} is on Linux software RAID (md), which `bko-mondo layout` can't make yet",
                    show(what.as_bytes())
                ),
            ))
        };
        let arrays = [&facts.raidtab, &facts.mdadm, &facts.mdstat];
        let mut arrays = arrays.into_iter().filter_map(Found::here).flatten();
        if let Some(array) = arrays.next() {
            return no(array);
        }
        let lvs = volumes::known(facts);
        let named = |d: &str| d.starts_with("/dev/md") && !volume(&lvs, d);
        let mut uses = self.uses.iter();
        if let Some(u) = uses.find(|u| u.format == "raid" || named(&u.device)) {
            return no(&u.device);
        }
        let array = |r: &&MountRow| r.size == RowSize::Raid;
        if let Some(r) = facts.mountlist.here().into_iter().flatten().find(array) {
            return no(&r.device);
        }
        if let Some((_, device, _)) = self.devices().iter().find(|(_, d, _)| named(d)) {
            return no(device);
        }
        let mut kernel = facts.partitions.here().into_iter().flatten();
        if let Some((n, _)) = kernel.find(|(n, _)| n.starts_with("md")) {
            return no(&format!("/dev/{n}"));
        }
        if let Some((what, word)) = self.word(|k, _| k == "rd.md.uuid") {
            return no(&format!("a disk ({word} in {what})"));
        }
        if let Some(m) = self.module(&["mdraid09", "mdraid1x"]) {
            return no(&format!("/boot (grub.cfg loads {m})"));
        }
        let raid = |k: &PartKind| match k {
            PartKind::Mbr(t) => *t == 0xfd,
            PartKind::Gpt(n) => n == "Linux RAID",
        };
        if let Some(part) = self.unused(raid) {
            return no(&format!("{part}, by its partition type,"));
        }
        Ok(())
    }

    /// Multipath, and the RAID of a BIOS.
    fn mapped(&self) -> Result<(), Refusal> {
        // autorewritten
        let uses = self.uses.iter().map(|u| &u.device);
        for device in uses.chain(self.pvs.keys()) {
            let (code, what) = match mapped(device) {
                Some(name) if self.volumes.contains(name) => continue,
                Some(name) if multipath(name) => ("multipath", "multipath"),
                Some(name) if dmraid(name) => ("dmraid", "the RAID of a BIOS (dmraid)"),
                _ => continue,
            };
            return Err(Refusal::new(
                code,
                format!(
                    "{} is on {what}, which `bko-mondo layout` can't make yet",
                    show(device.as_bytes())
                ),
            ));
        }
        Ok(())
    }

    /// A device of device-mapper's that is none of the above and no volume of
    /// LVM's.  Encryption is what is left.
    fn unknown(&self) -> Result<(), Refusal> {
        // autorewritten
        for (weight, device, place) in self.devices() {
            let unexplained = match (self.odd(&device), weight) {
                (Some(_), Weight::Own) => true,
                (Some(name), Weight::There) => !self.of_group(name) && !harmless(name),
                // Any name with a `-` can be a volume that is gone.
                (Some(name), Weight::Old) => volumes::undo(name).is_none() && !harmless(name),
                // By number it can be a volume, if there are any; but a physical
                // one isn't on another.
                (None, Weight::Own) => {
                    device.starts_with("/dev/dm-")
                        && (self.volumes.is_empty() || self.pvs.contains_key(&device))
                }
                (None, Weight::There | Weight::Old) => false,
            };
            if unexplained {
                let how = "it is a mapped device, but no LVM volume";
                return Err(luks(&format!("{device} {place}"), how, false));
            }
        }
        self.numbered()
    }

    /// The same, where the log has the devices only by their numbers.  fdisk
    /// names every one of them but LVM's private ones: with its list `unknown`
    /// has seen them all, and to count would refuse a thin pool or a snapshot.
    fn numbered(&self) -> Result<(), Refusal> {
        // autorewritten
        let facts = self.facts;
        if facts.fdisk.here().is_some() {
            return Ok(());
        }
        let by_number = |name: &&str| name.starts_with("dm-");
        let kernel = facts.partitions.here().into_iter().flatten();
        let kernel: Vec<&str> = kernel.map(|(n, _)| n.as_str()).filter(by_number).collect();
        // Thin volumes and snapshots have more devices than names, and are
        // refused as such.
        let mut files = facts.lvm_backups.values().filter_map(Found::here);
        let odd = files.any(|t| !t.odd.is_empty());
        let more = !odd && kernel.len() > self.volumes.len() + self.apart().count();
        let swaps = facts.swaps.here().into_iter().flatten();
        let mut swaps = swaps.filter_map(|s| s.path.strip_prefix("/dev/"));
        let found = if more {
            kernel.last().copied()
        } else if self.volumes.is_empty() {
            swaps.find(by_number)
        } else {
            None
        };
        found.map_or(Ok(()), |name| {
            let how = "the log has more mapped devices than there are LVM volumes";
            Err(luks(&format!("/dev/{name}"), how, false))
        })
    }
}

/// SURE: it says so; else nothing else explains it.
fn luks(what: &str, how: &str, sure: bool) -> Refusal {
    // autorewritten
    let most_likely = if sure { "" } else { "most likely " };
    let (what, how) = (show(what.as_bytes()), show(how.as_bytes()));
    Refusal::new(
        "luks",
        format!(
            "{what} is {most_likely}encrypted ({how}).  The backup doesn't hold what is needed to \
             make that again"
        ),
    )
}

/// LUKS and plain dm-crypt.  fdisk of util-linux 2.41 has no name for either
/// GUID; `unknown` has its own refusal.
fn is_luks(kind: &PartKind) -> bool {
    match kind {
        PartKind::Mbr(t) => *t == 0xe8,
        PartKind::Gpt(n) => n.contains("LUKS") || n.contains("dm-crypt"),
    }
}

/// Whether DEVICE is one of LVS: a group can be called `mdata` or `mpath1`.
fn volume(lvs: &BTreeSet<(String, String)>, device: &str) -> bool {
    volumes::lv_of(device).is_some_and(|lv| lvs.contains(&lv))
}

/// What device-mapper calls DEVICE, by the path itself or by one of udev's
/// links: its name, or after `dm-uuid-` its id, `CRYPT-LUKS2-...`.
fn mapped(device: &str) -> Option<&str> {
    let dirs = ["/dev/mapper/", volumes::BY_NAME, "/dev/disk/by-id/dm-uuid-"];
    dirs.iter().find_map(|dir| device.strip_prefix(dir))
}

/// `mpatha`; or, without `user_friendly_names`, the disk's WWID.  Each also
/// with a partition's number.
fn multipath(name: &str) -> bool {
    // `part1-mpath-...`: a partition's id.
    let whole = name.strip_prefix("part").and_then(|n| {
        let after = n.trim_start_matches(|c: char| c.is_ascii_digit());
        after.strip_prefix('-')
    });
    whole.unwrap_or(name).starts_with("mpath") || nvme(name) || wwid(name)
}

/// An `NVMe` disk by its serial, `nvme.1af4-6465-...`, its EUI or its UUID.
fn nvme(name: &str) -> bool {
    let mut kinds = ["nvme.", "eui.", "uuid."].iter();
    let id = kinds.find_map(|k| name.strip_prefix(k));
    id.is_some_and(|id| id.starts_with(|c: char| c.is_ascii_hexdigit()))
}

/// `scsi_id` puts the kind before the number: 3 is NAA's, 2 EUI-64's.
fn wwid(name: &str) -> bool {
    let is = |kind: char, digits| {
        let number = name.strip_prefix(kind);
        let number = number.and_then(|n| n.split_at_checked(digits));
        number.is_some_and(|(n, rest)| n.bytes().all(|b| b.is_ascii_hexdigit()) && is_part(rest))
    };
    is('3', 32) || is('3', 16) || is('2', 16)
}

/// What `kpartx` puts after a disk's name for a partition, or nothing.
fn is_part(rest: &str) -> bool {
    let mut before = ["-part", "_part", "p"].iter();
    let number = before.find_map(|p| rest.strip_prefix(p)).unwrap_or(rest);
    let is_number = matches!(number.len(), 1..=3) && number.bytes().all(|b| b.is_ascii_digit());
    rest.is_empty() || is_number
}

/// The set of a BIOS by its name, or by its id.
fn dmraid(name: &str) -> bool {
    const STARTS: [&str; 13] = [
        "DMRAID-", "adaptec_", "asr_", "ddf1_", "hpt37x_", "hpt45x_", "isw_", "jmicron_", "lsi_",
        "nvidia_", "pdc_", "sil_", "via_",
    ];
    STARTS.iter().any(|s| name.starts_with(s))
}

/// Mapped devices that come and go with a program: a partition in a file,
/// Docker's, and those `os-prober` looks into other systems with.
fn harmless(name: &str) -> bool {
    let mut starts = ["loop", "docker-", "osprober-"].iter();
    starts.any(|s| name.starts_with(s))
}

#[cfg(test)]
mod tests {
    use super::super::gather::{Backup, fixture};
    use super::super::silent::without;
    use super::super::{Small, facts};
    use super::*;

    const KEY: &str = "GRUB_ENABLE_CRYPTODISK";
    const DROP_IN: &str = "etc/default/grub.d/x.cfg";

    /// The backup GUEST with these files, each in place of its own.
    fn with(guest: &str, files: &[(&str, &str)]) -> Backup {
        let mut b = fixture::load(guest);
        for (name, text) in files {
            b.names.kept.insert((*name).into(), Some(1));
            b.files.insert((*name).into(), Small::Bytes((*text).into()));
        }
        b
    }

    /// Without what would say that nothing was encrypted.
    fn unsure(mut b: Backup) -> Backup {
        without(&mut b, "missing log");
        without(&mut b, "missing file etc/crypttab");
        b
    }

    /// The text of B's refusal, or "".
    fn refused(b: &Backup) -> String {
        check(&facts::read(b)).map_or_else(
            |e| {
                assert_eq!(e.code, "luks", "{}", e.text);
                e.text
            },
            |()| String::new(),
        )
    }

    /// A line after it, in the same file or another, can be in an `if` that isn't true.
    #[test]
    fn grub_may_open_disks_if_any_line_says_so() {
        let yes = format!("{KEY}=y\n");
        let off = format!("if [ -e /no/such/file ]; then\n{KEY}=n\nfi\n");
        let both = format!("{yes}{off}");
        let twice = format!("{yes}{KEY}=n\n");
        let main = "etc/default/grub";
        for (files, by) in [
            (&[(main, &yes[..]), (DROP_IN, &off)][..], main),
            (&[(DROP_IN, &both)], DROP_IN),
            (&[(main, &twice)], main),
        ] {
            let why = refused(&unsure(with("deb", files)));
            assert!(why.contains(&format!("({KEY}=y in /{by}, and")), "{why}");
            // With crypttab or the log it says nothing.
            assert_eq!(refused(&with("deb", files)), "");
        }
        assert_eq!(refused(&unsure(with("deb", &[(DROP_IN, &off)]))), "");
        // What the shell works out can be anything.
        let how = format!("{KEY}=\"${{CRYPT:-y}}\"\n");
        assert_ne!(refused(&unsure(with("deb", &[(DROP_IN, &how)]))), "");
    }

    #[test]
    fn grub_may_open_disks_by_a_file_that_cannot_be_used() {
        for line in [
            format!("{KEY}=y \\\n"),
            format!("[ -e /x ] && {KEY}=y\n"),
            format!(": ${{{KEY}:=y}}\n"),
            format!("GRUB_TIMEOUT=5 \\\n  {KEY}=y\n"),
            format!("{KEY}=y\nGRUB_X=a\u{7}b\n"),
        ] {
            for file in [DROP_IN, "etc/default/grub"] {
                let b = with("deb", &[(file, &line)]);
                let why = refused(&unsure(b.clone()));
                let want = format!("(a line with {KEY} in /{file}, and");
                assert!(why.contains(&want), "{line}: {why}");
                assert_eq!(refused(&b), "", "{line}");
            }
        }
        // In a comment, or not there at all.
        for line in [format!("# {KEY}=y\nGRUB_X=1 \\\n"), "GRUB_X=1 \\\n".into()] {
            assert_eq!(refused(&unsure(with("deb", &[(DROP_IN, &line)]))), "");
        }
    }

    /// One word of a command line is enough, with crypttab and the log there: Arch's
    /// `encrypt` needs no crypttab.
    #[test]
    fn a_word_of_encryption_counts_wherever_it_is() {
        let word = "cryptdevice=UUID=0a1b:root";
        let line = |k: &str, v: &str| format!("GRUB_CMDLINE_LINUX{k}={v}\n");
        let set = line("", &format!("\"quiet {word}\""));
        let more = line("", "\"$GRUB_CMDLINE_LINUX splash\"");
        let grub = "etc/default/grub";
        let menu = "boot/grub/grub.cfg";
        let entry = |line: &str| format!("menuentry 'a\u{7}' {{\n{line}\n}}\n");
        let linux = entry(&format!("linux /vmlinuz root=/dev/vda3 {word}"));
        for (file, text, what) in [
            // The last line has it only by its variable.
            (grub, format!("{set}{more}"), "cryptdevice"),
            (DROP_IN, format!("{set}{more}"), "cryptdevice"),
            // Lines that aren't understood.
            (grub, set.replace("quiet ", "quiet \\\n "), "cryptdevice"),
            (grub, set.replace("quiet ", "quiet\n"), "cryptdevice"),
            (DROP_IN, format!("[ -e /x ] && {set}"), "cryptdevice"),
            (DROP_IN, line("+", &format!("\" {word}\"")), "cryptdevice"),
            (grub, format!("{set}GRUB_X=1 2\n"), "cryptdevice"),
            (
                "etc/kernel/cmdline",
                format!("{word} \"quiet\n"),
                "cryptdevice",
            ),
            (
                "boot/loader/entries/a.conf",
                format!("options {word}\ntitle \u{7}\n"),
                "cryptdevice",
            ),
            (menu, linux, "cryptdevice"),
            (menu, entry("insmod luks2"), "module luks2"),
            (menu, entry("cryptomount -u 0a1b"), "module cryptodisk"),
            (
                "etc/initramfs-tools/conf.d/resume",
                "RESUME=/dev/mapper/vda2_crypt x\n".into(),
                "/dev/mapper/vda2_crypt",
            ),
            (
                "etc/initramfs-tools/conf.d/resume",
                "RESUME=/dev/mapper/vda2_crypt\nRESUME=none\n".into(),
                "/dev/mapper/vda2_crypt",
            ),
            (
                "etc/lvm/devices/system.devices",
                "X=\u{7}\nIDTYPE=crypt_uuid IDNAME=CRYPT-LUKS2-0a DEVNAME=/dev/dm-0\n".into(),
                "crypt_uuid",
            ),
        ] {
            let why = refused(&with("deb", &[(file, &text)]));
            assert!(why.contains(what), "{file}: {text}: {why:?}");
        }
        let mut b = fixture::load("deb");
        b.log.cmdline = Found::Here(format!("root=/dev/vda3 {word} \"x\n").into());
        assert!(refused(&b).contains("cryptdevice in the log's kernel command line"));
        // Another system's entry is no sign, in such a file either.
        let others = format!(
            "menuentry 'a' {{\nlinux /vmlinuz root=/dev/vda3\n}}\n{}",
            entry("cryptomount -u 0a1b")
        );
        assert_eq!(refused(&with("deb", &[(menu, &others)])), "");
    }
}
