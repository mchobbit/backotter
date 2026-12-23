//! Signs of encryption, ZFS, btrfs and RAID, in every source that can have
//! one.  No layout has any of these: a sign nobody looks at gives a plain disk
//! where an encrypted one was.

use super::conf::Shell;
use super::facts::Facts;
use super::fdisk::{Disk, PartKind};
use super::grubcfg::GrubFacts;
use super::mountlist::{MountRow, RowSize};
use super::refuse::{bad_format, can_make, command_lines, needed};
use super::{Found, fs, volumes};
use crate::entry::show;
use crate::report::Refusal;
use std::collections::{BTreeMap, BTreeSet};

/// Encryption, ZFS, btrfs and RAID, by every source that can be read.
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
        let mut uses: Vec<Use> = Vec::new();
        let mut add = |recorded, device: &str, mount: &str, format: &str| {
            uses.push(Use {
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
        for l in facts.fstab.here().into_iter().flatten() {
            add(true, &l.spec, &l.file, &l.fstype);
        }
        for l in facts.fstab_copy.here().into_iter().flatten() {
            add(true, &l.spec, &l.file, &l.fstype);
        }
        for m in facts.mounts.here().into_iter().flatten() {
            add(false, &m.source, &m.target, &m.fstype);
        }
        for d in facts.df.here().into_iter().flatten() {
            add(false, &d.device, &d.target, &d.kind);
        }
        let known = volumes::known(facts);
        let mut groups: BTreeSet<String> = known.iter().map(|(vg, _)| vg.clone()).collect();
        groups.extend(facts.lvm_backups.keys().cloned());
        let commands = facts.lvm_commands.here().into_iter();
        groups.extend(commands.flat_map(|c| &c.groups).map(|g| g.name.clone()));
        let volumes = known.iter().map(|(vg, lv)| volumes::dm_name(vg, lv));
        Self {
            facts,
            uses,
            volumes: volumes.collect(),
            groups,
            pvs: pvs(facts),
        }
    }

    /// Every device a record names, and where.
    fn devices(&self) -> Vec<(Weight, String, String)> {
        let facts = self.facts;
        let mut all = Vec::new();
        let mut add = |w, device: &str, place: String| all.push((w, device.to_string(), place));
        for u in self.uses.iter().filter(|u| u.recorded || u.needed) {
            let how = if u.mount.starts_with('/') { "at" } else { "as" };
            add(Weight::Own, &u.device, format!("{how} {}", u.mount));
        }
        for (pv, place) in &self.pvs {
            add(Weight::Own, pv, format!("in {place}"));
        }
        for (what, c) in command_lines(facts) {
            for (k, v) in c.iter() {
                let Some(v) = v else { continue };
                let own = k == "root";
                let weight = if own { Weight::Own } else { Weight::Old };
                add(weight, v, format!("as {k}= in {what}"));
            }
        }
        let resume = facts.resume.here().and_then(|r| r.get("RESUME"));
        if let Some(r) = resume {
            let place = "in /etc/initramfs-tools/conf.d/resume";
            add(Weight::Old, r, place.into());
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

    /// The uses of devices that are none of the system's.
    fn apart(&self) -> impl Iterator<Item = &Use> {
        // Without the list of mounts nobody has counted the files there.
        let known = self.facts.mounts.here().is_some();
        let own = self.uses.iter().filter(|u| u.recorded || u.needed);
        let own: BTreeSet<&str> = own.map(|u| u.device.as_str()).collect();
        let all = self.uses.iter().filter(move |_| known);
        all.filter(move |u| self.odd(&u.device).is_some() && !own.contains(u.device.as_str()))
    }

    /// The name of DEVICE, if it is one of device-mapper's and no volume of
    /// LVM's that a record has.
    fn odd<'d>(&self, device: &'d str) -> Option<&'d str> {
        let name = mapped(device)?;
        // By its link `dm-uuid-LVM-...` it is one too.
        let volume = self.volumes.contains(name) || name.starts_with("LVM-");
        let known = volume || multipath(name) || dmraid(name);
        (!known).then_some(name)
    }

    /// Whether NAME, an `odd` one, is of a group that a record has: a volume
    /// that is gone, or a part of another.
    fn of_group(&self, name: &str) -> bool {
        volumes::undo(name).is_some_and(|(vg, _)| self.groups.contains(&vg))
    }

    fn modules(&self) -> impl Iterator<Item = &String> {
        let facts = self.facts;
        let stubs = facts.esps.iter().flat_map(|e| e.stubs.values());
        let files = facts.grub_cfg.values().chain(stubs);
        let files = files.filter_map(Found::here);
        files.flat_map(|g: &GrubFacts| &g.modules)
    }

    fn module(&self, names: &[&str]) -> Option<&String> {
        self.modules().find(|m| names.contains(&m.as_str()))
    }

    fn word(&self, is: impl Fn(&str, Option<&str>) -> bool) -> Option<(String, String)> {
        command_lines(self.facts).into_iter().find_map(|(what, c)| {
            let w = c.iter().find(|(k, v)| is(k, v.as_deref()))?;
            Some((what, w.0.clone()))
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
        let part = parts.find(|p| is(&p.kind) && !used(&p.device));
        part.map(|p| p.device.as_str())
    }

    /// Whether a source that lists what is encrypted is there: by now, none
    /// lists anything.  `GRUB_ENABLE_CRYPTODISK=y` says no more than that GRUB
    /// may open a disk: elementary OS and Mageia set it on every machine.
    fn none_encrypted(&self) -> bool {
        let facts = self.facts;
        let disks = facts.fdisk.here().is_some() || facts.partitions.here().is_some();
        facts.crypttab.here().is_some() || facts.mounts.here().is_some() && disks
    }

    /// What says by itself that something is encrypted.
    fn luks(&self) -> Result<(), Refusal> {
        let facts = self.facts;
        let no = |what: &str, how: &str| Err(luks(what, how, true));
        if let Some(c) = facts.crypttab.here().and_then(|c| c.first()) {
            return no(c, "it is in /etc/crypttab");
        }
        // `rd.luks=0` turns it off.
        let off = |v: Option<&str>| matches!(v, Some("0" | "no"));
        let word = |k: &str, v: Option<&str>| {
            let is = k.starts_with("rd.luks") || k.starts_with("luks");
            (is && !off(v)) || matches!(k, "cryptdevice" | "cryptopts" | "cryptkey")
        };
        if let Some((what, word)) = self.word(word) {
            return no("a disk", &format!("{word} in {what}"));
        }
        if let Some(u) = self.uses.iter().find(|u| u.format.starts_with("crypto_")) {
            return no(&u.device, &u.format);
        }
        for (_, device, place) in self.devices() {
            let name = device.to_ascii_lowercase();
            let named = name.contains("luks") || name.contains("crypt");
            let mapped = self.odd(&device).is_some_and(|n| !self.of_group(n));
            if mapped && named {
                return no(&format!("{device} {place}"), "by its name");
            }
        }
        let mut entries = facts.lvm_devices.here().into_iter().flatten();
        if let Some(d) = entries.find(|d| d.kind == "crypt_uuid") {
            let how = "it is a crypt_uuid in /etc/lvm/devices/system.devices";
            return no(&d.device, how);
        }
        if let Some(p) = self.unused(is_luks) {
            return no(p, "by its partition type");
        }
        if let Some(m) = self.module(&["luks", "luks2", "cryptodisk"]) {
            return no("a disk", &format!("grub.cfg loads GRUB's module {m}"));
        }
        let grub = facts.default_grub.here();
        let key = "GRUB_ENABLE_CRYPTODISK";
        let set = grub
            .and_then(|g: &Shell| g.get(key))
            .is_some_and(|v| v == "y");
        if set && !self.none_encrypted() {
            let how = format!(
                "{key}=y in /etc/default/grub, and the backup has neither /etc/crypttab nor the \
                 log's lists of mounts and disks, which would say that nothing was"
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

    fn file_systems(&self) -> Result<(), Refusal> {
        let on = |what: &str, fs: &str| Err(bad_format(what, fs));
        let zfs_root = |k: &str, v: Option<&str>| {
            k == "root" && v.is_some_and(|v| v.to_ascii_lowercase().starts_with("zfs"))
        };
        if self.word(zfs_root).is_some() {
            return on("/", "zfs");
        }
        if self.facts.names.kept.contains_key("etc/zfs/zpool.cache") {
            return on("a pool (/etc/zfs/zpool.cache is there)", "zfs");
        }
        for fs in ["zfs", "btrfs"] {
            // A pool is no device, so what is below its mount point counts as
            // files of the file system above.
            let mut uses = self.uses.iter();
            let u = uses.find(|u| (u.needed || fs == "zfs") && u.format == fs);
            if let Some(u) = u {
                return on(&show(u.mount.as_bytes()), fs);
            }
            if let Some(m) = self.module(&[fs]) {
                return on(&format!("/boot (grub.cfg loads {m})"), fs);
            }
        }
        let zfs = |k: &PartKind| matches!(k, PartKind::Gpt(n) if n.contains("ZFS"));
        if let Some(p) = self.unused(zfs) {
            return on(&format!("{p} (by its partition type)"), "zfs");
        }
        Ok(())
    }

    fn md(&self) -> Result<(), Refusal> {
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
        let mut arrays = arrays.into_iter().filter_map(Found::here);
        if let Some(a) = arrays.find_map(|a| a.first()) {
            return no(a);
        }
        let lvs = volumes::known(facts);
        let named = |d: &str| d.starts_with("/dev/md") && !volume(&lvs, d);
        let md = |u: &&Use| u.format == "raid" || named(&u.device);
        if let Some(u) = self.uses.iter().find(md) {
            return no(&u.device);
        }
        let rows = facts.mountlist.here().into_iter().flatten();
        if let Some(r) = rows
            .into_iter()
            .find(|r: &&MountRow| r.size == RowSize::Raid)
        {
            return no(&r.device);
        }
        if let Some((_, d, _)) = self.devices().iter().find(|(_, d, _)| named(d)) {
            return no(d);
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
        if let Some(p) = self.unused(raid) {
            return no(&format!("{p}, by its partition type,"));
        }
        Ok(())
    }

    /// Multipath, and the RAID of a BIOS.
    fn mapped(&self) -> Result<(), Refusal> {
        let uses = self.uses.iter().map(|u| u.device.clone());
        for device in uses.chain(self.pvs.keys().cloned()) {
            let Some(name) = mapped(&device) else {
                continue;
            };
            let (code, what) = if self.volumes.contains(name) {
                continue;
            } else if multipath(name) {
                ("multipath", "multipath")
            } else if dmraid(name) {
                ("dmraid", "the RAID of a BIOS (dmraid)")
            } else {
                continue;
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
        for (weight, device, place) in self.devices() {
            let mapped = self.odd(&device).is_some_and(|name| match weight {
                Weight::Own => true,
                Weight::There => !self.of_group(name) && !harmless(name),
                // Any name with a `-` can be a volume that is gone.
                Weight::Old => volumes::undo(name).is_none() && !harmless(name),
            });
            // By number it can be a volume, if there are any; but a physical
            // one isn't on another.
            let number = device.starts_with("/dev/dm-") && weight == Weight::Own;
            let volume = !self.volumes.is_empty() && !self.pvs.contains_key(&device);
            if mapped || number && !volume {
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
        let facts = self.facts;
        if facts.fdisk.here().is_some() {
            return Ok(());
        }
        let name = |n: &str| n.starts_with("dm-").then(|| n.to_string());
        let rows = facts.partitions.here().into_iter().flatten();
        let rows: Vec<String> = rows.filter_map(|(n, _)| name(n)).collect();
        let mut swaps = facts.swaps.here().into_iter().flatten();
        let swap = swaps.find_map(|s| name(s.path.strip_prefix("/dev/")?));
        // Thin volumes and snapshots have more devices than names, and are
        // refused as such.
        let mut files = facts.lvm_backups.values().filter_map(Found::here);
        let odd = files.any(|t| !t.odd.is_empty());
        let apart = self.apart().count();
        let more = rows.len() > self.volumes.len() + apart && !odd;
        let found = rows.last().filter(|_| more).cloned();
        let found = found.or(swap.filter(|_| self.volumes.is_empty()));
        found.map_or(Ok(()), |n| {
            let how = "the log has more mapped devices than there are LVM volumes";
            Err(luks(&format!("/dev/{n}"), how, false))
        })
    }
}

/// The physical volumes, and where each is named.
fn pvs(facts: &Facts) -> BTreeMap<String, String> {
    let mut all = BTreeMap::new();
    for d in facts.lvm_devices.here().into_iter().flatten() {
        let place = "/etc/lvm/devices/system.devices";
        all.insert(d.device.clone(), place.into());
    }
    if let Some(c) = facts.lvm_commands.here() {
        let listed = c.groups.iter().flat_map(|g| &g.pvs).chain(&c.pvs);
        all.extend(listed.map(|pv| (pv.clone(), "i-want-my-lvm".into())));
    }
    for (vg, text) in &facts.lvm_backups {
        let group = text.here().into_iter();
        for pv in group.flat_map(|t| t.group.arr_at(&["physical_volumes"])) {
            let hint = pv.get_str("device_hint").unwrap_or_default();
            all.insert(hint.into(), format!("/etc/lvm/backup/{vg}"));
        }
    }
    all
}

/// SURE: it says so; else nothing else explains it.
fn luks(what: &str, how: &str, sure: bool) -> Refusal {
    let is = if sure {
        "is encrypted"
    } else {
        "is most likely encrypted"
    };
    let (what, how) = (show(what.as_bytes()), show(how.as_bytes()));
    Refusal::new(
        "luks",
        format!("{what} {is} ({how}).  The backup doesn't hold what is needed to make that again"),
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
    let mut dirs = ["/dev/mapper/", volumes::BY_NAME, "/dev/disk/by-id/dm-uuid-"].iter();
    dirs.find_map(|d| device.strip_prefix(d))
}

/// `mpatha`; or, without `user_friendly_names`, the disk's WWID.  Each also
/// with a partition's number.
fn multipath(name: &str) -> bool {
    // `part1-mpath-...`: a partition's id.
    let whole = name.strip_prefix("part");
    let whole = whole.map(|n| n.trim_start_matches(|c: char| c.is_ascii_digit()));
    let whole = whole.and_then(|n| n.strip_prefix('-')).unwrap_or(name);
    // An NVMe disk by its serial, `nvme.1af4-6465-...`, or its EUI.
    let nvme = ["nvme.", "eui.", "uuid."].iter();
    let nvme = nvme.filter_map(|p| name.strip_prefix(p));
    let hex = |c: &str| c.starts_with(|c: char| c.is_ascii_hexdigit());
    // `scsi_id` puts the kind before the number: 3 is NAA's, 2 EUI-64's.
    let wwid = |first: &str, digits: usize| {
        let id = name
            .strip_prefix(first)
            .and_then(|n| n.split_at_checked(digits));
        id.is_some_and(|(id, rest)| id.bytes().all(|b| b.is_ascii_hexdigit()) && is_part(rest))
    };
    whole.starts_with("mpath")
        || nvme.into_iter().any(hex)
        || wwid("3", 32)
        || wwid("3", 16)
        || wwid("2", 16)
}

/// What `kpartx` puts after a disk's name for a partition, or nothing.
fn is_part(rest: &str) -> bool {
    let mut before = ["-part", "_part", "p"].iter();
    let number = before.find_map(|p| rest.strip_prefix(p));
    let number = number.map_or(rest, |n| if n.is_empty() { "?" } else { n });
    number.len() <= 3 && number.bytes().all(|b| b.is_ascii_digit())
}

fn dmraid(name: &str) -> bool {
    const SETS: [&str; 12] = [
        "adaptec_", "asr_", "ddf1_", "hpt37x_", "hpt45x_", "isw_", "jmicron_", "lsi_", "nvidia_",
        "pdc_", "sil_", "via_",
    ];
    name.starts_with("DMRAID-") || SETS.iter().any(|s| name.starts_with(s))
}

/// Mapped devices that come and go with a program: a partition in a file,
/// Docker's, and those `os-prober` looks into other systems with.
fn harmless(name: &str) -> bool {
    ["loop", "docker-", "osprober-"]
        .iter()
        .any(|s| name.starts_with(s))
}
