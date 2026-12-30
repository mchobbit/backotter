//! GNOME OS's part of `boot.sysupdate` (docs/design/gnome-os.md, GN2), on
//! top of the generic transfers, versions and UKIs (`crate::sysupdate`):
//! its A/B `/usr` slots and which of them is booted, the slot each UKI
//! boots, the root (dump keeps its LUKS2 header by default), the ESP with
//! shim, the swap files, and what version 1 refuses to back up.
//!
//! A slot is two raw GPT partitions (`crate::rawpart`): usr, an erofs, and
//! usr-verity, its dm-verity hash.  By the DPS (the Discoverable Partitions
//! Specification) their PARTUUIDs are the root hash: the usr partition's 128
//! bits, then the usr-verity partition's.  A UKI names it as `usrhash=` to
//! boot the slot.
//!
//! What the guests showed (gnomeos51, gnomeos51-tpm; "What GN2 found"):
//! - `/usr` is `/dev/mapper/usr`, whose dm uuid is `CRYPT-VERITY-<the hash
//!   superblock's UUID>-usr`.  That UUID is the same in both slots, so it
//!   never tells which one is booted: the device's slaves do, which are the
//!   booted slot's two partitions.
//! - The installer names its empty pair `gnomeos_usr_empty` and
//!   `gnomeos_usr_v_empty`, and so does the initrd's repart.  sysupdate takes
//!   them for a version "empty", older than every real one; here they are an
//!   empty slot, never a version.
//! - The root is a btrfs, in LUKS2 sealed to the TPM2 where there is one.

use super::{Input, Instance, Part, Read, UkiFile, cmdline_arg};
use crate::json::{Obj, Value};
use crate::mounts::Mount;
use crate::osrel::OsRelease;
use crate::sys::Sys;

/// os-release's ID.
pub(crate) const OS_ID: &str = "org.gnome.os";
/// The usr transfer's target pattern ([seen] 81-gnomeos-usr.transfer).
pub(crate) const USR_PATTERN: &str = "gnomeos_usr_@v";
/// The usr-verity transfer's ([seen] 80-gnomeos-usr-verity.transfer).
pub(crate) const VERITY_PATTERN: &str = "gnomeos_usr_v_@v";
/// The GPT names of an empty slot's partitions: sysupdate's own, then the
/// two the installer gives (and the initrd's repart, seen remaking a deleted
/// slot).
pub(crate) const EMPTY_LABELS: [&str; 3] = ["_empty", "gnomeos_usr_empty", "gnomeos_usr_v_empty"];
/// shim, signed by GNOME's key, on the ESP.
pub(crate) const SHIM: &str = "EFI/org.gnome.os/shimx64.efi";
/// The systemd-boot that shim loads.
pub(crate) const SYSTEMD_BOOT: &str = "EFI/systemd/systemd-bootx64.efi";
/// The GPT types a usr or usr-verity partition has while sysupdate writes it
/// (partial), and from then until it is made current (pending).  systemd
/// derives them from its app IDs; they are no DPS types
/// (docs/design/gnome-os.md, "What GN1 found").
pub(crate) const PARTIAL_PENDING: [(&str, &str); 4] = [
    (
        "cbd16ce6-c684-4b88-a682-abc55864d645",
        "usr-verity, partial",
    ),
    (
        "f7362106-3756-44ad-8e7a-24edb3468ad1",
        "usr-verity, pending",
    ),
    ("dc0226f3-2b45-4572-844b-c7575b748b24", "usr, partial"),
    ("ac8558b5-455e-4869-8c5e-d8272455c06a", "usr, pending"),
];

/// Whether LABEL is the GPT name of an empty slot's partition.  `_empty` is
/// that on every sysupdate system, the installer's names only on GNOME OS.
pub(crate) fn empty_label(os: Option<&OsRelease>, label: &str) -> bool {
    label == "_empty"
        || (os.and_then(|o| o.get("ID")) == Some(OS_ID) && EMPTY_LABELS.contains(&label))
}

/// A slot's root hash by the DPS: the 32 hex digits of its usr partition's
/// PARTUUID, then those of its usr-verity partition's.
pub(crate) fn roothash(usr: &str, verity: &str) -> String {
    format!("{usr}{verity}")
        .replace('-', "")
        .to_ascii_lowercase()
}

/// The sections of the dump that GNOME OS's part reads, beside the rest of
/// `Input`.
#[derive(Default)]
pub(crate) struct Facts<'a> {
    pub disks: &'a [Value],
    pub dm: &'a [Value],
    pub loops: &'a [Value],
}

/// GNOME OS's part of the dump.
pub(crate) struct GnomeOs {
    pub json: Value,
    /// Also in `json`, where load finds them.
    pub refusals: Vec<String>,
    pub warnings: Vec<String>,
    /// The LUKS devices whose headers dump keeps by default (the root's).
    pub luks: Vec<String>,
    /// shim's path on the ESP, when it's there.
    pub shim: Option<String>,
}

impl GnomeOs {
    /// Refuses each LUKS device that HEADERS (the dump's
    /// `storage.luks_headers`) has no header of, as on Ubuntu Core: load puts
    /// that very header back, for the TPM2 token and the recovery key's
    /// keyslot in it.  DIR is where dump put the header files.
    pub(crate) fn require_headers(&mut self, sys: &Sys, headers: &[Value], dir: &str) {
        // autorewritten
        let (kept, missing): (Vec<&String>, Vec<&String>) = self
            .luks
            .iter()
            .partition(|luks| headers.iter().any(|h| s(h, "device") == Some(luks)));
        for device in missing {
            self.refusals.push(format!(
                "GNOME OS: the LUKS2 header of {device} wasn't kept (the warnings say why): \
                 load keeps it, with its TPM2 token and recovery key, and can't restore the \
                 root without it; dump again as root, with cryptsetup and room in the header \
                 directory"
            ));
        }
        if !kept.is_empty() {
            let in_ram = if dir == crate::luksheader::DEFAULT_DIR {
                " (RAM, gone at the next boot)"
            } else {
                ""
            };
            sys.warn(format!(
                "GNOME OS: the root's LUKS2 header is a file in {dir}{in_ram}: keep it with \
                 this dump, in the same directory as the layout (load looks there, or in its \
                 --luks-header-dir)"
            ));
        }
        // The JSON was made before the headers were kept.
        if let Some(refusals) = self.json.get_mut("refusals") {
            *refusals = self.refusals.clone().into();
        }
    }
}

/// The note on the root's backup source: what is backed up is the btrfs as it
/// is on disk, not the tree that the running system shows.
pub(crate) const ROOT_NOTE: &str = "GNOME OS: / is the btrfs top level as it is on disk \
    (a non-recursive bind): /etc there is the upper of the confext overlay at /etc, its \
    whiteouts and opaque directories included, never the merged view; /usr is the booted \
    slot, taken raw with the other slot (docs/design/gnome-os.md, \"One tree convention\")";

/// What the parts of `read` have to say.
#[derive(Default)]
struct Told {
    refusals: Vec<String>,
    warnings: Vec<String>,
}

/// The string at KEY.
fn s<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

/// A `/usr` slot.  It has at least one of its two partitions.
struct Slot<'a> {
    /// None for an empty slot.
    version: Option<String>,
    usr: Option<&'a Part>,
    verity: Option<&'a Part>,
}

impl Slot<'_> {
    /// What the messages call it.
    fn name(&self) -> &str {
        self.version.as_deref().unwrap_or("empty")
    }

    /// The root hash by the DPS, where both PARTUUIDs are known.
    fn roothash(&self) -> Option<String> {
        let usr = self.usr?.partuuid.as_deref()?;
        let verity = self.verity?.partuuid.as_deref()?;
        Some(roothash(usr, verity))
    }

    fn json(&self, booted: bool) -> Value {
        // autorewritten
        let partition = |p: &Part| {
            Obj::new()
                .set("device", p.device.as_str())
                .set("partuuid", p.partuuid.as_deref())
                .set("partlabel", p.partlabel.as_str())
                .set("size_bytes", p.size_bytes)
        };
        Obj::new()
            .set("version", self.version.as_deref())
            .set("empty", self.version.is_none())
            .set("usr", self.usr.map(partition))
            .set("verity", self.verity.map(partition))
            .set("roothash", self.roothash())
            .set("booted", booted)
            .build()
    }
}

/// A transfer's partitions, in disk order: those that hold a version, with
/// it, and the empty ones.
fn versions_and_empty(instances: &[Instance]) -> (Vec<(&str, &Part)>, Vec<&Part>) {
    // autorewritten
    let (mut versions, mut empty) = (Vec::new(), Vec::new());
    for i in instances {
        match (&i.part, &i.m) {
            (Some(part), Some(m)) => versions.push((m.version.as_str(), part)),
            (Some(part), None) => empty.push(part),
            (None, _) => {}
        }
    }
    (versions, empty)
}

/// The slots, from the usr and the usr-verity transfer.  A version's two
/// partitions make a slot.  Nothing says which empty partitions belong
/// together: they are paired in disk order.
fn slots<'a>(usr: Option<&'a Read>, verity: Option<&'a Read>, told: &mut Told) -> Vec<Slot<'a>> {
    // autorewritten
    let (usrs, empty_usrs) = versions_and_empty(usr.map_or(&[], |r| &r.inst));
    let (verities, empty_verities) = versions_and_empty(verity.map_or(&[], |r| &r.inst));
    let mut slots: Vec<Slot<'a>> = Vec::new();
    for (version, usr) in usrs {
        let verity = verities.iter().find(|(v, _)| *v == version);
        slots.push(Slot {
            version: Some(version.to_string()),
            usr: Some(usr),
            verity: verity.map(|(_, part)| *part),
        });
    }
    // The versions that only have a usr-verity partition.
    for (version, verity) in verities {
        if !slots.iter().any(|s| s.version.as_deref() == Some(version)) {
            slots.push(Slot {
                version: Some(version.to_string()),
                usr: None,
                verity: Some(verity),
            });
        }
    }
    for k in 0..empty_usrs.len().max(empty_verities.len()) {
        slots.push(Slot {
            version: None,
            usr: empty_usrs.get(k).copied(),
            verity: empty_verities.get(k).copied(),
        });
    }
    for slot in &slots {
        let (part, has, lacks) = match (slot.usr, slot.verity) {
            (Some(usr), None) => (usr, "usr", "usr-verity"),
            (None, Some(verity)) => (verity, "usr-verity", "usr"),
            _ => continue,
        };
        told.warnings.push(format!(
            "GNOME OS: the {} slot on {} has its {has} partition but no {lacks} one",
            slot.name(),
            part.device
        ));
    }
    slots
}

/// `/usr` as it is mounted, and its device-mapper device.
struct Usr<'a> {
    fstype: Option<&'a str>,
    device: Option<String>,
    dm_uuid: Option<&'a str>,
    /// Whether the device is a dm-verity one.
    verity: bool,
    /// The devices under it.
    slaves: Vec<&'a str>,
}

impl Usr<'_> {
    fn json(&self) -> Obj {
        Obj::new()
            .set("device", self.device.as_deref())
            .set("fstype", self.fstype)
            .set("dm_uuid", self.dm_uuid)
            .set("verity", self.verity)
            .set("slaves", self.slaves.clone())
    }
}

/// Reads `/usr`, which must be an erofs on a dm-verity device.
fn usr<'a>(inp: &Input<'a>, told: &mut Told) -> Usr<'a> {
    // autorewritten
    // Of the mounts at one place the last is the one in use.  An autofs only
    // waits to mount the real one.
    let mount = inp
        .mounts
        .iter()
        .rfind(|m| m.target == "/usr" && m.fstype != "autofs");
    let device = mount.and_then(|m| (inp.device)(m));
    let dm = device
        .as_deref()
        .and_then(|name| inp.gnome.dm.iter().find(|dm| s(dm, "name") == Some(name)));
    let dm_uuid = dm.and_then(|dm| dm.str_at(&["dm", "dm_uuid"]));
    let verity = dm_uuid.is_some_and(|uuid| uuid.starts_with("CRYPT-VERITY-"));
    match mount {
        None => told.refusals.push(
            "this is GNOME OS, but nothing is mounted at /usr: a layout bko-holt hasn't seen"
                .into(),
        ),
        Some(m) if m.fstype != "erofs" || !verity => told.refusals.push(format!(
            "this is GNOME OS, but /usr ({}, {}) is not an erofs on dm-verity: a layout \
             bko-holt hasn't seen",
            m.source, m.fstype
        )),
        Some(_) => {}
    }
    Usr {
        fstype: mount.map(|m| m.fstype.as_str()),
        device,
        dm_uuid,
        verity,
        slaves: dm
            .map_or(&[][..], |dm| dm.arr_at(&["slaves"]))
            .iter()
            .filter_map(Value::as_str)
            .collect(),
    }
}

/// Which of SLOTS is booted: the one whose partitions are the slaves of
/// `/usr`'s device.  Its version should be BOOTED (os-release's) and its root
/// hash USRHASH (the kernel command line's).
fn booted_slot(
    usr: &Usr<'_>,
    slots: &[Slot<'_>],
    booted: Option<&str>,
    usrhash: Option<&str>,
    told: &mut Told,
) -> Option<usize> {
    // autorewritten
    let mut slaves = usr.slaves.clone();
    slaves.sort_unstable();
    let found = slots.iter().enumerate().find(|(_, slot)| {
        // A slot has at least one partition, so a `/usr` without slaves
        // matches none.
        let mut devices: Vec<&str> = [slot.usr, slot.verity]
            .into_iter()
            .flatten()
            .map(|part| part.device.as_str())
            .collect();
        devices.sort_unstable();
        devices == slaves
    });
    let Some((index, slot)) = found else {
        // Without dm-verity, `usr` has refused already.
        if usr.verity {
            told.refusals.push(format!(
                "GNOME OS: /usr's dm-verity device is on {}, which is no usr and usr-verity \
                 slot of the transfers: a layout bko-holt hasn't seen",
                usr.slaves.join(" and ")
            ));
        }
        return None;
    };
    if slot.version.as_deref() != booted {
        told.warnings.push(format!(
            "GNOME OS: the booted slot is version {}, but os-release's IMAGE_VERSION is {}",
            slot.name(),
            booted.unwrap_or("(none)")
        ));
    }
    if let (Some(roothash), Some(usrhash)) = (slot.roothash(), usrhash) {
        if !roothash.eq_ignore_ascii_case(usrhash) {
            told.warnings.push(format!(
                "GNOME OS: the kernel command line's usrhash={usrhash} isn't the booted slot's \
                 PARTUUIDs ({roothash}), as the DPS has it"
            ));
        }
    }
    Some(index)
}

/// A UKI of the kernel transfer: every `usrhash=` it can boot with (its own,
/// its profiles' and its addons'), and the slot each leads to; and whether it
/// has booted well yet.
fn uki_json(u: &UkiFile, slots: &[Slot<'_>], booted: Option<&str>, told: &mut Told) -> Value {
    // autorewritten
    let (path, version) = (u.path.as_str(), u.m.version.as_str());

    // Its own command line, each profile's and each addon's can have one.
    let profiles = u.profiles.iter().filter_map(|p| p.cmdline.as_deref());
    let addons = u.extra_d.iter().flat_map(|(_, addons)| addons);
    let mut hashes: Vec<String> = u
        .cmdline()
        .into_iter()
        .chain(profiles)
        .chain(addons.filter_map(|a| a.cmdline.as_deref()))
        .filter_map(|cmdline| cmdline_arg(cmdline, "usrhash"))
        .collect();
    hashes.sort();
    hashes.dedup();
    if hashes.is_empty() {
        told.warnings.push(format!(
            "GNOME OS: the UKI {path} has no usrhash=: a /usr it boots can't be told"
        ));
    }

    // The version of the slot that each hash leads to.
    let mut leads_to: Vec<Option<&str>> = Vec::new();
    for hash in &hashes {
        let slot = slots.iter().find(|slot| {
            slot.roothash()
                .is_some_and(|roothash| roothash.eq_ignore_ascii_case(hash))
        });
        let found = slot.map(|slot| slot.version.as_deref().unwrap_or("empty"));
        match found {
            None => told.warnings.push(format!(
                "GNOME OS: the UKI {path} (version {version}) boots usrhash={hash}, which no \
                 slot's PARTUUIDs are: its /usr isn't on this disk (a half version, kept as is)"
            )),
            Some(other) if other != version => told.warnings.push(format!(
                "GNOME OS: the UKI {path} (version {version}) boots the slot of version {other}"
            )),
            Some(_) => {}
        }
        leads_to.push(found);
    }

    // systemd-boot counts a new UKI's tries in its name until a boot of it has
    // gone well: then it is blessed, and the counter goes.  A newer UKI that
    // still has one is an update that hasn't booted well once: refused.  The
    // booted version's own only means that this boot hasn't reached
    // boot-complete.
    let newer = booted.is_some_and(|b| crate::load::transactional::vercmp(version, b).is_gt());
    match (u.m.tries_left, booted) {
        (Some(tries), Some(booted)) if newer => told.refusals.push(format!(
            "GNOME OS: the UKI {path} (version {version}) is newer than the booted {booted} and \
             not yet blessed (boot counting: {tries} tries left): an update waits for its first \
             good boot; boot it (or remove it) and dump again"
        )),
        (Some(_), Some(booted)) if booted == version => told.warnings.push(format!(
            "GNOME OS: the booted version's UKI {path} still counts its tries (not blessed: \
             boot-complete not reached yet); it comes back so named"
        )),
        _ => {}
    }
    Obj::new()
        .set("path", path)
        .set("version", version)
        .set("usrhashes", hashes)
        .set("slots", leads_to)
        .set("blessed", u.m.tries_left.is_none())
        .set("newer_than_booted", newer)
        .build()
}

/// The partitions sysupdate is writing, or has written and not made current.
fn pending(parts: &[Part], told: &mut Told) -> Vec<Value> {
    // autorewritten
    let mut pending = Vec::new();
    for p in parts {
        let known = PARTIAL_PENDING
            .iter()
            .find(|(guid, _)| *guid == p.type_guid);
        let Some((_, state)) = known else { continue };
        told.refusals.push(format!(
            "GNOME OS: {} ({}) has sysupdate's {state} type: \
             an update is under way or was interrupted; \
             let it finish (updatectl update) or reboot, and dump again",
            p.device, p.partlabel
        ));
        pending.push(
            Obj::new()
                .set("device", p.device.as_str())
                .set("partlabel", p.partlabel.as_str())
                .set("type", p.type_guid.as_str())
                .set("state", *state)
                .build(),
        );
    }
    pending
}

/// Whether process PID is systemd-sysupdate, and not systemd-sysupdated, the
/// idle D-Bus service.  Told by argv[0], as comm cuts both names to the same
/// 15 characters.
fn is_sysupdate(sys: &Sys, pid: &str) -> bool {
    let cmdline = sys.read(&format!("/proc/{pid}/cmdline"));
    let argv0 = cmdline.as_deref().and_then(|c| c.split('\0').next());
    argv0.and_then(|a| a.rsplit('/').next()) == Some("systemd-sysupdate")
}

/// Refuses while systemd-sysupdate runs.
fn running(sys: &Sys, told: &mut Told) {
    // autorewritten
    let mut pids = sys.list("/proc");
    pids.retain(|name| name.bytes().all(|c| c.is_ascii_digit()) && is_sysupdate(sys, name));
    if !pids.is_empty() {
        told.refusals.push(format!(
            "GNOME OS: systemd-sysupdate is running (pid {}): \
             an update is under way; let it finish and dump again",
            pids.join(", ")
        ));
    }
}

/// Refuses each active systemd-homed home: a LUKS image, `NAME.home`, on a
/// loop device.
fn open_homes(loops: &[Value], told: &mut Told) {
    // autorewritten
    for l in loops {
        let Some(file) = s(l, "backing_file") else {
            continue;
        };
        // The kernel adds " (deleted)" to the path of a file that is gone.
        let path = file.trim_end_matches(" (deleted)");
        if path.strip_suffix(".home").is_none() {
            continue;
        }
        let device = s(l, "name").unwrap_or("");
        told.refusals.push(format!(
            "GNOME OS: {file} is an active systemd-homed home ({device}, on {file}): \
             bko-holt v1 doesn't back one up while it's open; \
             log the user out, or `homectl deactivate`, and dump again"
        ));
    }
}

/// The partitions of DISKS, each with its disk's name.
fn partitions(disks: &[Value]) -> Vec<(&Value, &str)> {
    let of_disk = |d| {
        let disk = s(d, "name").unwrap_or("");
        d.arr_at(&["partitions"]).iter().map(move |p| (p, disk))
    };
    disks.iter().flat_map(of_disk).collect()
}

/// The disk that has GNOME OS's usr slots, the first by name; a second one
/// is refused.
fn os_disk<'a>(parts: &[(&'a Value, &'a str)], told: &mut Told) -> Option<&'a str> {
    // autorewritten
    let mut disks: Vec<&str> = parts
        .iter()
        .filter(|(p, _)| s(p, "partlabel").is_some_and(|l| l.starts_with("gnomeos_usr")))
        .map(|(_, disk)| *disk)
        .collect();
    disks.sort_unstable();
    disks.dedup();
    if disks.len() > 1 {
        told.refusals.push(format!(
            "GNOME OS: {} each hold GNOME OS's usr slots: \
             bko-holt v1 supports one GNOME OS disk",
            disks.join(" and ")
        ));
    }
    disks.first().copied()
}

/// The root partition.
struct Root<'a> {
    part: Option<&'a Value>,
    encrypted: bool,
    /// Its device, if it is encrypted: at most one, and a list only for
    /// `GnomeOs.luks`.
    luks: Vec<String>,
    /// The types of its LUKS2 tokens (systemd-tpm2, systemd-recovery).
    tokens: Vec<&'a str>,
}

/// Finds the root by its GPT name, `root`, on DISK (on any disk, if that
/// isn't known).  What is mounted at / must be a btrfs's top level.
fn root<'a>(
    parts: &[(&'a Value, &'a str)],
    disk: Option<&str>,
    mounts: &[Mount],
    told: &mut Told,
) -> Root<'a> {
    // autorewritten
    let part = parts
        .iter()
        .find(|(p, on)| s(p, "partlabel") == Some("root") && disk.is_none_or(|d| d == *on))
        .map(|(p, _)| *p);
    if part.is_none() {
        told.refusals.push(
            "this is GNOME OS, but no partition is named `root`: a layout bko-holt hasn't seen"
                .into(),
        );
    }
    // The last mount there is on top.
    let mount = mounts.iter().rev().find(|m| m.target == "/");
    if let Some(m) = mount.filter(|m| m.fstype != "btrfs" || m.root != "/") {
        told.refusals.push(format!(
            "this is GNOME OS, but / ({}, {}, {}) isn't the btrfs top level: a layout bko-holt \
             hasn't seen",
            m.source, m.fstype, m.root
        ));
    }
    let luks = part.filter(|p| p.str_at(&["content", "type"]) == Some("crypto_LUKS"));
    Root {
        part,
        encrypted: luks.is_some(),
        luks: luks
            .and_then(|p| s(p, "name"))
            .map(str::to_string)
            .into_iter()
            .collect(),
        tokens: luks
            .map_or(&[][..], |p| p.arr_at(&["content", "tokens"]))
            .iter()
            .filter_map(|token| s(token, "type"))
            .collect(),
    }
}

impl Root<'_> {
    fn json(&self, sys: &Sys) -> Obj {
        Obj::new()
            .set("device", self.part.and_then(|p| s(p, "name")))
            .set("partuuid", self.part.and_then(|p| s(p, "uuid")))
            .set("encrypted", self.encrypted)
            .set("luks_tokens", self.tokens.clone())
            // Load knows by this file that a root has been restored
            // (`load::gnomeos::MARKER`).
            .set("restored_marker_present", sys.is_file("/etc/machine-id"))
    }
}

/// The ESP.
struct Esp {
    device: String,
    /// Where it is mounted: gpt-auto's automount puts it at /boot.
    at: String,
    automount: bool,
    shim: Option<String>,
}

/// Whether the ESP mounted at AT has the file PATH.
fn on_esp(sys: &Sys, at: &str, path: &str) -> bool {
    sys.is_file(&format!("{}/{path}", at.trim_end_matches('/')))
}

/// The system's own ESP, which must be mounted: the first in the list.
fn esp(sys: &Sys, inp: &Input<'_>, told: &mut Told) -> Option<Esp> {
    // autorewritten
    let Some((device, at)) = inp.esps.first() else {
        told.refusals.push(
            "this is GNOME OS, and no ESP is mounted (gpt-auto's automount puts it at /boot): \
             its shim, systemd-boot and UKIs would not be backed up; ls /boot/ and dump again"
                .into(),
        );
        return None;
    };
    let shim = on_esp(sys, at, SHIM).then(|| SHIM.to_string());
    if shim.is_none() {
        told.warnings.push(format!(
            "GNOME OS: the ESP has no {SHIM}: GNOME's shim isn't where GNOME OS puts it, so load \
             names no loader for it"
        ));
    }
    Some(Esp {
        device: device.clone(),
        at: at.clone(),
        automount: inp
            .mounts
            .iter()
            .any(|m| m.target == *at && m.fstype == "autofs"),
        shim,
    })
}

impl Esp {
    fn json(&self, sys: &Sys) -> Value {
        Obj::new()
            .set("device", self.device.as_str())
            .set("mounted_at", self.at.as_str())
            .set("automount", self.automount)
            .set("fstab", sys.exists("/etc/fstab"))
            .set("shim", self.shim.as_deref())
            .set("systemd_boot", on_esp(sys, &self.at, SYSTEMD_BOOT))
            .build()
    }
}

/// The files that are swapped on through a loop device, as GNOME OS does with
/// /swap/default-swap (seen in 51.1-66).
fn swap_files(sys: &Sys, loops: &[Value]) -> Vec<Value> {
    // autorewritten
    let swaps = sys.read("/proc/swaps").unwrap_or_default();
    crate::mounts::parse_swaps(&swaps)
        .iter()
        .filter_map(|swap| {
            let name = swap.file.strip_prefix("/dev/")?;
            let on = loops.iter().find(|l| s(l, "name") == Some(name))?;
            Some(
                Obj::new()
                    .set("device", name)
                    .set("file", s(on, "backing_file"))
                    .set("size_bytes", swap.size_kib * 1024)
                    .build(),
            )
        })
        .collect()
}

/// GNOME OS's part of the dump: None unless os-release says GNOME OS or its
/// usr transfer is here.
pub(super) fn read(
    sys: &Sys,
    inp: &Input<'_>,
    reads: &[Read],
    ukis: &[UkiFile],
    booted: Option<&str>,
) -> Option<GnomeOs> {
    // autorewritten
    let partition_transfer = |pattern: &str| {
        reads.iter().find(|r| {
            r.t.target_type() == "partition" && r.t.target_patterns().iter().any(|p| p == pattern)
        })
    };
    let usr_transfer = partition_transfer(USR_PATTERN);
    let verity_transfer = partition_transfer(VERITY_PATTERN);
    let mut told = Told::default();
    let id = inp.os.and_then(|o| o.get("ID"));
    if id != Some(OS_ID) {
        // Not GNOME OS at all, unless its usr transfer is here: `?` returns.
        let path = &usr_transfer?.t.path;
        told.refusals.push(format!(
            "GNOME OS's usr transfer ({path}) is here but os-release says ID={}: a layout \
             bko-holt hasn't seen",
            id.unwrap_or("")
        ));
    }
    for (pattern, transfer) in [
        (USR_PATTERN, usr_transfer),
        (VERITY_PATTERN, verity_transfer),
    ] {
        if transfer.is_none() {
            told.refusals.push(format!(
                "this is GNOME OS, but no sysupdate partition transfer has \
                 MatchPattern={pattern}: a layout bko-holt hasn't seen"
            ));
        }
    }

    // Each step adds its refusals and warnings: this is their order too.
    let slots = slots(usr_transfer, verity_transfer, &mut told);
    let usr = usr(inp, &mut told);
    let cmdline = sys.read("/proc/cmdline").unwrap_or_default();
    let usrhash = cmdline_arg(&cmdline, "usrhash");
    let booted_slot = booted_slot(&usr, &slots, booted, usrhash.as_deref(), &mut told);
    let ukis: Vec<Value> = ukis
        .iter()
        .map(|u| uki_json(u, &slots, booted, &mut told))
        .collect();
    let pending = pending(&inp.parts, &mut told);
    running(sys, &mut told);
    open_homes(inp.gnome.loops, &mut told);
    let parts = partitions(inp.gnome.disks);
    let disk = os_disk(&parts, &mut told);
    let root = root(&parts, disk, inp.mounts, &mut told);
    let esp = esp(sys, inp, &mut told);
    let swap_files = swap_files(sys, inp.gnome.loops);

    let slots: Vec<Value> = slots
        .iter()
        .enumerate()
        .map(|(k, slot)| slot.json(booted_slot == Some(k)))
        .collect();
    let Told { refusals, warnings } = told;
    let json = Obj::new()
        // The name of the one layout that load restores; null when it is
        // refused.
        .set("layout", refusals.is_empty().then_some("gnomeos-usr-ab"))
        .set("booted_version", booted)
        .set("usrhash", usrhash)
        .set("usr", usr.json())
        .set("slots", slots)
        .set("ukis", ukis)
        .set("pending", pending)
        .set("root", root.json(sys))
        .set("esp", esp.as_ref().map(|e| e.json(sys)))
        .set("swap_files", swap_files)
        .set("refusals", refusals.clone())
        .build();
    Some(GnomeOs {
        json,
        refusals,
        warnings,
        luks: root.luks,
        shim: esp.and_then(|e| e.shim),
    })
}
