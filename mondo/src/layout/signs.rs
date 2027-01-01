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
        // grub-install's own test (util/config.c), as `grub_cryptodisk_on` in
        // holt/src/keyboard.rs: `yes` is on too, but `true` and `Y` aren't.
        let is_on = |v: &str| v.strip_prefix(['"', '\'']).unwrap_or(v).starts_with('y');
        // A value that the shell has to work out can be `y`.
        let yes = |v: &str| is_on(v) || v.contains(['$', '`']);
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
        // `mount` and `df` both list most of these, and one can be at many places.
        let apart = self.apart().filter_map(|u| mapped(&u.device));
        let apart: BTreeSet<&str> = apart.collect();
        let more = !odd && kernel.len() > self.volumes.len() + apart.len();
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
    use super::super::facts::{self, Esp, LvmDevice, Unused};
    use super::super::fdisk::TableKind::{Dos, Gpt};
    use super::super::gather::fixture;
    use super::super::logfile;
    use super::super::lvm::{LvmGroup, LvmVolume, VgText};
    use super::super::silent::without;
    use super::super::tables::Swap;
    use super::super::testing::{
        self, below, cmdline, deb, disk, free, here, keep, line, mount, no_log, no_table, rlvm, row,
    };
    use super::super::{Small, conf::Shell};
    use super::*;
    use crate::json;

    const KEY: &str = "GRUB_ENABLE_CRYPTODISK";

    /// A source that is missing, can't be read or lists nothing, by the start of HOW.
    fn none<T: Default>(how: &str) -> Found<T> {
        match how.split_once('-') {
            Some(("no", _)) => Found::Absent,
            Some(("bad", _)) => testing::bad("x"),
            Some(("empty", _)) => Found::Here(T::default()),
            _ => panic!("{how}"),
        }
    }

    /// F with more in one of its sources, after what that has.  CHANGE is the source
    /// and what is new, much as the source itself has it.  A row without a size has 10,
    /// a line or a mount without options `rw`.
    fn add(f: &mut Facts, change: &str) {
        // autorewritten
        let (source, rest) = change.split_once(' ').unwrap_or((change, ""));
        let w: Vec<&str> = rest.split(' ').collect();
        let text = || (!rest.is_empty()).then(|| rest.to_string());
        let fourth = |or: &str| w.get(3).map_or(format!("{rest} {or}"), |_| rest.into());
        let set = |s: &mut Found<Shell>| here(s).set(w[0], w[1..].join(" "));
        let modules = w.iter().filter_map(|w| w.strip_prefix("insmod="));
        let words = GrubFacts {
            modules: modules.map(Into::into).collect(),
            cmdline: cmdline(rest),
            ..GrubFacts::default()
        };
        let more = |g: &mut Found<GrubFacts>, words: GrubFacts| {
            here(g).modules.extend(words.modules);
            here(g).cmdline.extend(words.cmdline);
        };
        match source {
            // Another machine, or less of it.
            "rlvm" => *f = rlvm(),
            "no-log" => *f = no_log(std::mem::take(f)),
            "no-fdisk" | "bad-fdisk" | "empty-fdisk" => f.fdisk = none(source),
            "no-mounts" | "bad-mounts" | "empty-mounts" => f.mounts = none(source),
            "no-partitions" => f.partitions = none(source),
            "bad-crypttab" => f.crypttab = testing::bad("x"),
            // Mondo's records.
            "row" => row(f, &fourth("10")),
            "copy" => {
                line(f, &fourth("rw"));
                let last = here(&mut f.fstab).pop();
                here(&mut f.fstab_copy).extend(last);
            }
            "pvcreate" => here(&mut f.lvm_commands).pvs.push(rest.into()),
            "vgcreate" => here(&mut f.lvm_commands).groups.push(LvmGroup {
                name: w[0].into(),
                extent_bytes: None,
                pvs: vec![w[1].into()],
            }),
            "lvcreate" => here(&mut f.lvm_commands).volumes.push(LvmVolume {
                group: w[0].into(),
                ..testing::volume(w[1])
            }),
            "raidtab" => here(&mut f.raidtab).extend(text()),
            // The system's files.
            "fstab" => line(f, &fourth("rw")),
            "crypttab" => here(&mut f.crypttab).extend(text()),
            "mdadm" => here(&mut f.mdadm).extend(text()),
            "resume" => here(&mut f.resume).set("RESUME", rest.into()),
            "device" => {
                let (kind, device) = (w[0].into(), w[1].into());
                here(&mut f.lvm_devices).push(LvmDevice { kind, device });
            }
            "backup" | "thin" => {
                let group = format!(r#"{{"physical_volumes": [{{"device_hint": "{}"}}]}}"#, w[1]);
                let group = json::parse(&group).unwrap();
                let odd = (source == "thin").then(|| ("pool".into(), "thin-pool".into()));
                let odd = odd.into_iter().collect();
                let text = Found::Here(VgText { group, odd });
                f.lvm_backups.insert(w[0].into(), text);
            }
            "bad-backup" => {
                f.lvm_backups.insert(rest.into(), testing::bad("x"));
            }
            "grub" => set(&mut f.default_grub),
            "drop-in" => set(f.grub_drop_ins.entry("x.cfg".into()).or_default()),
            "cmdline" => here(&mut f.kernel_cmdline).extend(words.cmdline),
            "menu" => f.grub_cfg.values_mut().for_each(|g| more(g, words.clone())),
            "menu2" => more(f.grub_cfg.entry("/efi/grub.cfg".into()).or_default(), words),
            "entry" => more(f.loader_entries.entry("a.conf".into()).or_default(), words),
            "stub" => {
                let mut esp = Esp::default();
                esp.stubs.insert("os".into(), Found::Here(words));
                f.esps.push(esp);
            }
            "unused" | "second" => {
                let (what, text) = (format!("/etc/{source}"), rest.into());
                f.unused.push(Unused { what, text, words });
            }
            "name" => keep(f, rest),
            "files" => below(f, rest, 3),
            // Mondo's log.
            "kernel" => here(&mut f.cmdline).extend(words.cmdline),
            "mount" => mount(f, &fourth("rw")),
            "df" => {
                free(f, w[0], w[1], 9, 3, 6);
                here(&mut f.df).last_mut().unwrap().kind = w[2].into();
            }
            "excluded" => f.excluded.push((rest.into(), "no such device".into())),
            "mdstat" => here(&mut f.mdstat).extend(text()),
            "partition" => here(&mut f.partitions).push((rest.into(), 4096)),
            "swap" => here(&mut f.swaps).push(Swap {
                path: rest.into(),
                kind: "partition".into(),
                kib: 4096,
            }),
            "disk" => here(&mut f.fdisk).push(no_table(rest, 1 << 30)),
            // DISK NUMBER TYPE.  The disk has a partition 3 too: on `vda`, `deb` has
            // its system there.
            "mbr" | "gpt" => {
                let table = if source == "mbr" { Dos } else { Gpt };
                let part = format!("{} 1 1 {}", w[1], w[2..].join(" "));
                let parts = [&part[..], "3 1 1 83"];
                here(&mut f.fdisk).push(disk(w[0], 1 << 30, table, "", &parts));
            }
            _ => panic!("{change}"),
        }
    }

    /// A `deb` with CHANGES, parted by `; `.
    fn with(changes: &str) -> Facts {
        let mut f = deb();
        let changes = changes.replace("KEY", KEY);
        changes.split("; ").for_each(|c| add(&mut f, c));
        f
    }

    /// The rows of TABLE, `WHAT => WANTED`; a `#` starts a remark.
    fn rows(table: &str) -> Vec<(&str, &str)> {
        let lines = table.lines().map(str::trim);
        let lines = lines.filter(|l| !l.is_empty() && !l.starts_with('#'));
        lines.map(|l| l.split_once(" => ").expect(l)).collect()
    }

    /// Code and text of a refusal, or `ok`.
    fn said(result: Result<(), Refusal>) -> String {
        result.map_or_else(|e| format!("{} {}", e.code, e.text), |()| "ok".into())
    }

    /// The refusals of the tables: code and text, by the word that stands for them there.
    const TEXTS: &str = r"
        luks => luks {}LOST
        word => luks a disk is encrypted ({})LOST
        named => luks {} is encrypted (by its name)LOST
        grub => luks a disk is most likely encrypted ({}, and the backup has neither /etc/crypttab nor the log's lists of mounts and disks, which would say that nothing was)LOST
        mapped => luks {} is most likely encrypted (it is a mapped device, but no LVM volume)LOST
        count => luks {} is most likely encrypted (the log has more mapped devices than there are LVM volumes)LOST
        zfs => zfs {} is on ZFSLATER
        btrfs => btrfs grub.cfg loads GRUB's module btrfs, so that /boot is on a btrfs, but no other record has one
        md => md {} is on Linux software RAID (md)LATER
        multipath => multipath {} is on multipathLATER
        dmraid => dmraid {} is on the RAID of a BIOS (dmraid)LATER
        aside => fs_unsupported {}LATER
        format => fs_unsupported {}, which isn't one of ext2, ext3, ext4, xfs, btrfs, f2fs, nilfs2, vfat and swap
        ok => ok
    ";

    fn whole(short: &str) -> String {
        let (word, told) = short.split_once(' ').unwrap_or((short, ""));
        let mut texts = rows(TEXTS).into_iter();
        let (_, text) = texts.find(|(w, _)| *w == word).expect(short);
        let lost = ".  The backup doesn't hold what is needed to make that again";
        let text = text.replace("{}", told).replace("LOST", lost);
        let text = text.replace("LATER", ", which `bko-mondo layout` can't make yet");
        text.replace("KEY", KEY)
    }

    /// The signs in their sources, in the order in which they are looked for.
    const SIGNS: &str = r"
        crypttab a\b_crypt => luks a\\b_crypt is encrypted (it is in /etc/crypttab)
        kernel cryptdevice=x => word cryptdevice in the kernel command line
        cmdline rd.luks.uuid=x => word rd.luks.uuid in /etc/kernel/cmdline
        menu cryptopts=x => word cryptopts in /boot/grub/grub.cfg
        entry quiet cryptkey => word cryptkey in /boot/loader/entries/a.conf
        grub GRUB_CMDLINE_LINUX luks.name=x => word luks.name in GRUB_CMDLINE_LINUX in /etc/default/grub
        grub GRUB_CMDLINE_LINUX_DEFAULT luks => word luks in GRUB_CMDLINE_LINUX_DEFAULT in /etc/default/grub
        drop-in GRUB_CMDLINE_LINUX rd.luks=1 => word rd.luks in GRUB_CMDLINE_LINUX in /etc/default/grub.d/x.cfg
        drop-in GRUB_CMDLINE_LINUX_DEFAULT luks.a; drop-in GRUB_CMDLINE_LINUX_DEFAULT luks.b; drop-in GRUB_CMDLINE_LINUX_DEFAULT a => word luks.a in GRUB_CMDLINE_LINUX_DEFAULT in /etc/default/grub.d/x.cfg
        unused rd.luks.key=x => word rd.luks.key in /etc/unused
        kernel IDTYPE=crypt_uuid => word it is a crypt_uuid in the kernel command line
        row /dev/vda5 /a crypto_L\S; df /dev/vda6 /b crypto_b => luks /dev/vda5 is encrypted (crypto_L\\S)
        row /dev/mapper/r_crypt /r ext4; row /dev/mapper/a_crypt /a ext4 => named /dev/mapper/r_crypt at /r
        fstab /dev/disk/by-id/dm-name-LUKS_f a/b swap => named /dev/disk/by-id/dm-name-LUKS_f as a/b
        copy /dev/disk/by-id/dm-uuid-CRYPT-c /c ext4 => named /dev/disk/by-id/dm-uuid-CRYPT-c at /c
        mount /dev/mapper/luks-m /m ext4; files m => named /dev/mapper/luks-m at /m
        df /dev/mapper/luks-d /d ext4; files d => named /dev/mapper/luks-d at /d
        device devname /dev/mapper/crypt1 => named /dev/mapper/crypt1 in /etc/lvm/devices/system.devices
        pvcreate /dev/mapper/crypt2 => named /dev/mapper/crypt2 in i-want-my-lvm
        vgcreate g /dev/mapper/crypt3 => named /dev/mapper/crypt3 in i-want-my-lvm
        backup g /dev/mapper/crypt4 => named /dev/mapper/crypt4 in /etc/lvm/backup/g
        kernel root=/dev/mapper/k_crypt => named /dev/mapper/k_crypt as root= in the kernel command line
        entry resume=/dev/mapper/e_crypt => named /dev/mapper/e_crypt as resume= in /boot/loader/entries/a.conf
        resume /dev/mapper/s_crypt => named /dev/mapper/s_crypt in /etc/initramfs-tools/conf.d/resume
        excluded /dev/mapper/x_crypt => named /dev/mapper/x_crypt in Mondo's log
        disk /dev/mapper/d_crypt => named /dev/mapper/d_crypt in the list of disks in Mondo's log
        device crypt_uuid /dev/vda3 => luks /dev/vda3 is encrypted (it is a crypt_uuid in /etc/lvm/devices/system.devices)
        mbr /dev/vda 4 e8 => luks /dev/vda4 is encrypted (by its partition type)
        menu insmod=luks => word grub.cfg loads GRUB's module luks
        stub insmod=luks2 => word grub.cfg loads GRUB's module luks2
        unused insmod=cryptodisk => word grub.cfg loads GRUB's module cryptodisk
        grub KEY y; no-mounts => grub KEY=y in /etc/default/grub
        drop-in KEY y; no-mounts => grub KEY=y in /etc/default/grub.d/x.cfg
        unused a KEY=n; second KEY=y; no-mounts => grub a line with KEY in /etc/unused
        name crypto_keyfile.bin boot/crypto_keyfile.bin => word the backup has /boot/crypto_keyfile.bin
        menu root=ZFS=rpool/ROOT => zfs /
        name etc/zfs/zpool.cache => zfs a pool (/etc/zfs/zpool.cache is there)
        mount tank /a\b zfs; mount tank/x /x zfs => zfs /a\\b
        menu insmod=zfs => zfs /boot (grub.cfg loads zfs)
        menu insmod=btrfs => btrfs
        gpt /dev/vda 5 FreeBSD ZFS boot => zfs /dev/vda5 (by its partition type)
        raidtab raiddev\1 => md raiddev\\1
        mdadm /dev/md/x; mdadm /dev/md/y => md /dev/md/x
        mdstat md2 => md md2
        row /dev/vda10 raid raid; row /dev/vda12 raid raid => md /dev/vda10
        fstab /dev/md4 /m4 ext4 => md /dev/md4
        row /dev/vda11 lvm lvm raid; row /dev/vda13 lvm lvm raid => md /dev/vda11
        kernel resume=/dev/md5 root=/dev/md50 => md /dev/md5
        partition md7; partition md70 => md /dev/md7
        kernel rd.md.uuid=x => md a disk (rd.md.uuid in the kernel command line)
        menu insmod=mdraid09 => md /boot (grub.cfg loads mdraid09)
        stub insmod=mdraid1x => md /boot (grub.cfg loads mdraid1x)
        mbr /dev/vda 6 fd => md /dev/vda6, by its partition type,
        mount /dev/mapper/mpatha /mp ext4 => multipath /dev/mapper/mpatha
        df /dev/mapper/isw_a\b /isw ext4 => dmraid /dev/mapper/isw_a\\b
        pvcreate /dev/mapper/mpathb => multipath /dev/mapper/mpathb
        row /dev/mapper/luk_cryp_uks_rypt /s ext4 => mapped /dev/mapper/luk_cryp_uks_rypt at /s
        copy /dev/dm-3 /dm ext4 => mapped /dev/dm-3 at /dm
        kernel root=/dev/mapper/vg-lv => mapped /dev/mapper/vg-lv as root= in the kernel command line
        cmdline resume=/dev/mapper/old => mapped /dev/mapper/old as resume= in /etc/kernel/cmdline
        disk /dev/mapper/vg-lv => mapped /dev/mapper/vg-lv in the list of disks in Mondo's log
        partition dm-5; no-fdisk => count /dev/dm-5
        swap /dev/dm-6; no-fdisk => count /dev/dm-6
    ";

    #[test]
    fn of_two_signs_the_first_is_told() {
        let all = rows(SIGNS);
        for (n, (sign, want)) in all.iter().enumerate() {
            let later = all[n + 1..].iter().map(|(l, _)| format!("{l}; {sign}"));
            for changes in later.chain([sign.to_string()]) {
                assert_eq!(said(check(&with(&changes))), whole(want), "{changes}");
            }
        }
    }

    /// One sign alone, what is close to one, and what makes one none.
    const CASES: &str = r"
        # What is there and says nothing.
        crypttab; raidtab; mdadm; mdstat; name etc/cryptsetup-keys.d; name etc/zfs/zed.d/zed.rc; grub GRUB_X luks; grub GRUB_X a => ok
        kernel xluks=1 xrd.luks=1 luk rd.luk IDTYPE=sys_wwid X=crypt_uuid IDTYPE cryptkeys=1 rd.md=1 => ok
        kernel root=/dev/zfs boot=zfs root root=zf Root=/dev/mapper/vg-lv root=/dev/mapper/mpatha => ok
        menu insmod=luks3 insmod=zfsinfo insmod=mdraid; partition xmd0; partition mmcblk0; swap /dev/dm-4 => ok
        fstab /dev/vda5 /x cryptoxcrypto_; mount /dev/vda5 /y zfs_member; fstab /dev/dm /z ext4 => ok
        fstab LABEL=/dev/md1 /x ext4; fstab LABEL=/dev/dm-1 /y ext4; disk /dev/mapper/isw_a => ok
        crypttab one; crypttab two => luks one is encrypted (it is in /etc/crypttab)
        raidtab; mdadm /dev/md/x => md /dev/md/x
        df /dev/vda6 /b crypto_b => luks /dev/vda6 is encrypted (crypto_b)
        kernel root=zfs:AUTO => zfs /
        # `=0` and `=no` turn off what `rd.luks` would open.
        kernel rd.luks=0 rd.luks.uuid=no luks=no => ok
        kernel rd.luks=off luks=1 => word rd.luks in the kernel command line
        kernel cryptdevice=0 => word cryptdevice in the kernel command line
        # A device in any word of a command line, and in a line that a later one is over.
        kernel real_root=/dev/mapper/old => mapped /dev/mapper/old as real_root= in the kernel command line
        resume /dev/mapper/a_crypt; resume none => named /dev/mapper/a_crypt in /etc/initramfs-tools/conf.d/resume
        # Every menu counts, in their order.
        menu2 insmod=luks => word grub.cfg loads GRUB's module luks
        menu insmod=luks2; menu2 insmod=luks => word grub.cfg loads GRUB's module luks2
        # The first of two in one source, but the last place of a physical volume.
        device crypt_uuid /dev/vda1; device crypt_uuid /dev/vda3 => luks /dev/vda1 is encrypted (it is a crypt_uuid in /etc/lvm/devices/system.devices)
        device devname /dev/mapper/x; pvcreate /dev/mapper/x => mapped /dev/mapper/x in i-want-my-lvm
        pvcreate /dev/mapper/x; bad-backup f; backup g /dev/mapper/x; backup h /dev/mapper/x => mapped /dev/mapper/x in /etc/lvm/backup/h
        # GRUB's setting counts where no list would say that nothing was encrypted.
        grub KEY y; no-fdisk => ok
        grub KEY y; no-partitions => ok
        grub KEY y; no-fdisk; no-partitions => grub KEY=y in /etc/default/grub
        grub KEY y; no-log; crypttab => ok
        # It is on by the first letter of its value, as for grub-install.
        grub KEY yes; no-log => grub KEY=y in /etc/default/grub
        grub KEY true; drop-in KEY yes; no-log => grub KEY=y in /etc/default/grub.d/x.cfg
        grub KEY 'y'; no-log => grub KEY=y in /etc/default/grub
        grub KEY true; drop-in KEY Y; unused GRUB_ENABLE_CRYPTO=y; no-log => ok
        grub KEY y`:`; no-log => grub KEY=y in /etc/default/grub
        # One that can't be read says nothing; one that is empty does.
        grub KEY y; no-mounts; bad-crypttab => grub KEY=y in /etc/default/grub
        grub KEY y; bad-mounts => grub KEY=y in /etc/default/grub
        grub KEY y; empty-mounts => ok
        # A volume that is gone, by a group that is known, or by any name with a `-` where it may be old.
        vgcreate g /dev/vda3; backup h /dev/vda3; bad-backup i; disk /dev/mapper/g-crypt; disk /dev/mapper/h-crypt; disk /dev/mapper/i-crypt => ok
        lvcreate g a; disk /dev/mapper/g-crypt; resume /dev/mapper/g-crypt => ok
        lvcreate g a; fstab /dev/mapper/g-crypt /x xfs => mapped /dev/mapper/g-crypt at /x
        lvcreate g a; kernel root=/dev/mapper/g-b => mapped /dev/mapper/g-b as root= in the kernel command line
        lvcreate g-crypt a; fstab /dev/mapper/g--crypt-a /x xfs; fstab /dev/disk/by-id/dm-uuid-LVM-crypt /y xfs => ok
        fstab /dev/mapper/LVM_LVM-a /x ext4 => mapped /dev/mapper/LVM_LVM-a at /x
        kernel resume=/dev/mapper/vg-lv; resume /dev/mapper/vg-lv; excluded /dev/mapper/vg-lv => ok
        # What comes and goes with a program, unless the system is on it.
        disk /dev/mapper/loop0p1; disk /dev/mapper/docker-1; excluded /dev/mapper/osprober => mapped /dev/mapper/osprober in Mondo's log
        resume /dev/mapper/loop0p1; disk /dev/mapper/osprober-x => ok
        fstab /dev/mapper/loop0p1 /x ext4 => mapped /dev/mapper/loop0p1 at /x
        # Another disk than the system's, with no files in the backup, if they were counted.
        mount /dev/mapper/luks-a /mnt/a ext4; disk /dev/mapper/luks-a => ok
        mount /dev/mapper/a /mnt/a ext4; disk /dev/mapper/a; files mnt/a => mapped /dev/mapper/a at /mnt/a
        empty-mounts; df /dev/mapper/a /mnt/a ext4; disk /dev/mapper/a => ok
        no-mounts; df /dev/mapper/a /mnt/a ext4; disk /dev/mapper/a => mapped /dev/mapper/a in the list of disks in Mondo's log
        bad-mounts; df /dev/mapper/a /mnt/a ext4; disk /dev/mapper/a => mapped /dev/mapper/a in the list of disks in Mondo's log
        # By number: a volume, if there are any, but never under one.
        rlvm; fstab /dev/dm-0 /x xfs; partition dm-2 => ok
        rlvm; pvcreate /dev/dm-0 => mapped /dev/dm-0 in i-want-my-lvm
        kernel resume=/dev/dm-0; mount /dev/dm-1 /mnt/x ext4; disk /dev/dm-2 => ok
        # More numbers than names, where fdisk's list isn't there.
        empty-fdisk; partition dm-5 => ok
        bad-fdisk; partition dm-5 => count /dev/dm-5
        rlvm; no-fdisk; swap /dev/dm-9; partition xdm-3; partition dm_3 => ok
        rlvm; no-fdisk; partition dm-2 => count /dev/dm-2
        rlvm; no-fdisk; partition dm-2; thin t /dev/vda3 => ok
        rlvm; no-fdisk; partition dm-2; mount /dev/mapper/a /mnt/a ext4 => ok
        # Each name once, at however many places.
        rlvm; no-fdisk; partition dm-2; partition dm-3; mount /dev/mapper/a /mnt/a ext4; mount /dev/mapper/a /mnt/b ext4 => count /dev/dm-3
        rlvm; no-fdisk; partition dm-2; partition dm-3; mount /dev/mapper/a /mnt/a ext4; df /dev/disk/by-id/dm-name-a /mnt/a ext4 => count /dev/dm-3
        rlvm; no-fdisk; partition dm-2; partition dm-3; mount /dev/mapper/a /mnt/a ext4; mount /dev/mapper/b /mnt/b ext4 => ok
        no-fdisk; partition dm-0; partition dm-1; swap /dev/dm-7 => count /dev/dm-1
        no-fdisk; swap /dev/dm_dm-3; swap dm-1; swap /dev/dm-4; swap /dev/dm-5 => count /dev/dm-4
        # A type counts beside something of the system, and where nothing is in use.
        mbr /dev/vda 3 e8; pvcreate /dev/vdc; mbr /dev/vdc 4 e8; mbr /dev/vda 5 e7; mbr /dev/vda 6 fc => ok
        gpt /dev/vda 4 Linux RAIDs; gpt /dev/vda 5 zfs ZF FS; mount /dev/vda7 /mnt/a ext4; mbr /dev/vda 7 e8; pvcreate /dev/vda6; mbr /dev/vda 6 e8 => ok
        pvcreate /dev/vdc3; mbr /dev/vdc 4 e8; mbr /dev/vda 4 e8 => luks /dev/vdc4 is encrypted (by its partition type)
        gpt /dev/vda 4 Linux RAID => md /dev/vda4, by its partition type,
        # A btrfs that a record has is no sign; and a group can have any name.
        mount /dev/vda5 /x btrfs; menu insmod=btrfs => ok
        fstab /dev/mdata/root /x ext4 => md /dev/mdata/root
        lvcreate mdata root; fstab /dev/mdata/root /x ext4; disk /dev/mapper/mdata-root => ok
        lvcreate mpath1 root; fstab /dev/mapper/mpath1-root /x ext4; fstab /dev/mapper/mpatha /y ext4 => multipath /dev/mapper/mpatha
    ";

    #[test]
    fn a_sign_has_its_exceptions() {
        for (changes, want) in rows(CASES) {
            assert_eq!(said(check(&with(changes))), whole(want), "{changes}");
        }
    }

    /// For `formats`: the file systems of the mountlist, and those with a second device.
    const FORMATS: &str = r"
        row /dev/vda5 /srv jfs; row /dev/vda6 image jfs; files image; fstab /dev/vda5 /srv xfs logdev=x => ok
        row /dev/vda5 /a\b j\fs; row /dev/vda6 /var zfs; files a\b => format /a\\b has the file system j\\fs
        # `mount` has the kind where the mountlist only says that any will do.
        row /dev/vda5 /srv auto; mount /dev/vda5 /srv jfs; files srv => format /srv has the file system jfs
        row /dev/vda5 /srv auto; mount /dev/vda5 /srv xfs; copy /dev/vda5 /var xfs rtdev=x; files srv => ok
        fstab /dev/vda5 /srv xfs rw,logdev=a,rtdev=b; files srv => aside /srv has its log or its data on another device (logdev=a)
        mount /dev/vda5 /a\b xfs rtdev=c\d; files a\b => aside /a\\b has its log or its data on another device (rtdev=c\\d)
        mount /dev/vda5 /var ext4 journal_dev=8; fstab /dev/vda6 /etc xfs rtdev=x => aside /etc has its log or its data on another device (rtdev=x)
        row /dev/vda5 /usr jfs; mount /dev/vda5 /var ext4 journal_dev=8 => aside /var has its log or its data on another device (journal_dev=8)
    ";

    #[test]
    fn a_file_system_that_must_come_back_can_be_made() {
        for (changes, want) in rows(FORMATS) {
            assert_eq!(said(formats(&with(changes))), whole(want), "{changes}");
        }
        assert_eq!(aside("rw,journal_path=b,logdev=a"), Some("journal_path=b"));
        assert_eq!(
            aside("logdev,rtdev,journal_path,journal_dev,xlogdev=a"),
            None
        );
    }

    #[test]
    fn a_disk_beside_the_system_is_apart() {
        // autorewritten
        let changes = "mount /dev/mapper/a /mnt/a ext4; mount /dev/mapper/a /mnt/b ext4; \
                       df /dev/mapper/docker-d /mnt/c ext4; mount /dev/vdc1 /mnt/d ext4; \
                       mount /dev/mapper/mpatha /mnt/e ext4; mount /dev/mapper/isw_a /mnt/e ext4; \
                       mount /dev/mapper/saved /mnt/f ext4; files mnt/f; \
                       mount /dev/mapper/saved /mnt/g ext4; fstab /dev/mapper/listed /mnt/i ext4; \
                       mount /dev/mapper/listed /mnt/h ext4; mount /dev/mapper/g-a /mnt/j ext4; \
                       lvcreate g a";
        let all = [("a", "a"), ("a", "b"), ("docker-d", "c")];
        let all = all.map(|(d, m)| (format!("/dev/mapper/{d}"), format!("/mnt/{m}")));
        assert_eq!(apart(&with(changes)), all.into());
        // Nobody has counted the files there.
        assert_eq!(apart(&with(&format!("{changes}; no-mounts"))), [].into());
    }

    /// Both `mount` and `df` list a disk mounted by hand: that is one device, and explains
    /// no second one.
    #[test]
    fn a_disk_beside_the_system_hides_no_other() {
        let log = String::from_utf8(fixture::log("rlvm")).unwrap();
        let with = |numbers: &[u8]| {
            let mut text = String::new();
            for l in log.split_inclusive('\n') {
                text.push_str(l);
                if l.starts_with("/dev/mapper/rl_rocky10--lvm-root on / ") {
                    text.push_str("/dev/mapper/usb on /mnt/usb type ext4 (rw,relatime)\n");
                } else if l.starts_with("/dev/mapper/rl_rocky10--lvm-root xfs ") {
                    text.push_str("/dev/mapper/usb ext4 100000 40000 60000 40% /mnt/usb\n");
                } else if l.ends_with(" dm-1\n") {
                    let one = |n: &u8| format!(" 253 {n} 102400 dm-{n}\n");
                    text.extend(numbers.iter().map(one));
                }
            }
            let mut b = fixture::load("rlvm");
            b.log = logfile::read(&mut text.as_bytes()).unwrap();
            without(&mut b, "missing log fdisk");
            let f = facts::read(&b);
            assert_eq!(apart(&f).len(), 1);
            said(check(&f))
        };
        assert_eq!(with(&[2]), "ok");
        assert_eq!(with(&[2, 3]), whole("count /dev/dm-3"));
    }

    #[test]
    fn a_partition_can_be_encrypted_by_its_type() {
        // autorewritten
        for (change, want) in [
            ("mbr /dev/vda 2 e8", true),
            ("mbr /dev/vda 2 e9", false),
            ("gpt /dev/vda 2 Linux LUKS 2", true),
            ("gpt /dev/vda 2 Linux dm-crypt 2", true),
            ("gpt /dev/vda 2 Linux LUK UKS dm-cryp m-crypt", false),
        ] {
            let mut f = with(change);
            let part = here(&mut f.fdisk).last().and_then(encrypted_part);
            assert_eq!(part, want.then_some("/dev/vda2"), "{change}");
        }
        let two = disk("/dev/vda", 1 << 30, Dos, "", &["2 1 1 e8", "3 1 1 e8"]);
        assert_eq!(encrypted_part(&two), Some("/dev/vda2"));
    }

    /// The functions that know a name, and names for each.  N stands for 15 hexadecimal
    /// digits, W for 31.
    const NAMES: &str = r"
        multipath => mpatha mpathap2 mpath part1-mpath-x part12-mpath part-mpatha
        multipath => nvme.1af4-6465 nvme.f eui.0025p2 uuid.A
        multipath => 3Wa 3W1 3Wa1 3Wa123 3Wap1 3Wa-part12 3Wa_part3 3Na 3Nap123 2NF 2N0-part1
        dmraid => DMRAID-isw_a adaptec_ asr_a ddf1_a hpt37x_a hpt45x_a isw_abc_Volume0p1 jmicron_a lsi_a nvidia_a pdc_a sil_a via_a
        harmless => loop0p1 loop docker-252:3-1-pool osprober-linux-vda3
        - => mpat xmpatha part1mpath part1-x part1-eui.1 part1a-mpatha partx-mpatha 1-mpatha nvme0n1 nvme.x nvme. eui.ga
        - => 3W 3Wg 3Wa1234 3Wap 3Wa-part 3Wap1234 3Wa-1 3Wax1 3Wapart1 3Wapa 3Wap1p1 3N 3Ng 3Na1234 2N 2Wa
        - => 1Na Na 3 DMRAID_DMRAID-a xisw_a Asr_a adaptec asr ddf1 hpt37x hpt45x isw jmicron lsi nvidia
        - => pdc sil via loo_loop docker osprober secret
        mapped => /dev/mapper/a /dev/disk/by-id/dm-name-a /dev/disk/by-id/dm-uuid-CRYPT-a
        volume => /dev/mdata/root
        volume mapped => /dev/mapper/mdata-root /dev/disk/by-id/dm-name-a--b-c
        mapped => /dev/mapper/a-b-c /dev/mapper/mdata-swap
        - => /dev/md0 /dev/mdata/swap /dev/mapper /dev/dm-0 /dev/disk/by-id/ata-a
    ";

    #[test]
    fn a_name_tells_the_kind_of_a_mapped_device() {
        // autorewritten
        let lvs = [("mdata", "root"), ("a-b", "c")];
        let lvs = lvs.map(|(vg, lv)| (vg.into(), lv.into())).into();
        for (kinds, names) in rows(NAMES) {
            let names = names
                .replace('N', "5000c500a1B2c3d")
                .replace('W', "600a098038304437415d4b6a59676d4");
            for name in names.split(' ') {
                let is = [
                    multipath(name).then_some("multipath"),
                    dmraid(name).then_some("dmraid"),
                    harmless(name).then_some("harmless"),
                    volume(&lvs, name).then_some("volume"),
                    mapped(name).map(|_| "mapped"),
                ];
                let is: Vec<_> = is.into_iter().flatten().collect();
                assert_eq!(is.join(" "), kinds.trim_matches('-'), "{name}");
            }
        }
        for (device, name) in [
            ("/dev/mapper/a/b", "a/b"),
            ("/dev/disk/by-id/dm-name-a", "a"),
            ("/dev/disk/by-id/dm-uuid-CRYPT-a", "CRYPT-a"),
        ] {
            assert_eq!(mapped(device), Some(name));
        }
    }

    /// Files, each with a line that a later one is over, or with one that isn't
    /// understood.  `^` is a control character.
    const FILES: &str = r#"
        etc/default/grub: LINUX="cryptdevice=a"\nLINUX="$LINUX b" => word cryptdevice in LINUX in /FILE
        etc/default/grub: [ -e /x ] && LINUX=cryptdevice=a => word cryptdevice in /FILE
        etc/kernel/cmdline: luks "a => word luks in /FILE
        boot/grub/grub.cfg: menuentry 'a^' {\ninsmod luks\n} => word grub.cfg loads GRUB's module luks
        etc/lvm/devices/system.devices: ^\nIDTYPE=crypt_uuid => word it is a crypt_uuid in /FILE
        # These two count only without crypttab and the log.
        etc/default/grub: KEY=y\n[ -e /x ] && KEY=n => grub a line with KEY in /FILE
        etc/default/grub.d/x.cfg: KEY="${X:-y}"\nif [ -e /x ]; then\nKEY=n\nfi => grub KEY=y in /FILE
    "#;

    #[test]
    fn a_line_of_a_file_is_a_sign_whatever_is_around_it() {
        // autorewritten
        let linux = |s: &str| s.replace("LINUX", "GRUB_CMDLINE_LINUX");
        for (file, want) in rows(FILES) {
            let (name, text) = file.split_once(": ").unwrap();
            let text = text.replace("\\n", "\n").replace('^', "\u{7}");
            let text = linux(&text.replace("KEY", KEY));
            let mut b = fixture::load("deb");
            b.names.kept.insert(name.into(), Some(1));
            b.files.insert(name.into(), Small::Bytes(text.into()));
            if want.starts_with("grub") {
                assert_eq!(said(check(&facts::read(&b))), "ok", "{file}");
                without(&mut b, "missing log");
                without(&mut b, "missing file etc/crypttab");
            }
            let want = linux(&whole(want)).replace("FILE", name);
            assert_eq!(said(check(&facts::read(&b))), want, "{file}");
        }
    }
}
