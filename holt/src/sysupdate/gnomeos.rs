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

#[cfg(test)]
mod tests {
    use super::super::{Addon, Input, Instance, Matched, Part, Profile, Read, Transfer, UkiFile};
    use super::{
        EMPTY_LABELS, Facts, GnomeOs, OS_ID, PARTIAL_PENDING, ROOT_NOTE, SHIM, SYSTEMD_BOOT,
        USR_PATTERN, VERITY_PATTERN, empty_label, read, roothash,
    };
    use crate::json::{Value, parse};
    use crate::mounts::{Mount, parse_mountinfo};
    use crate::osrel::OsRelease;
    use crate::sys::{FakeRunner, Sys};
    use crate::testutil::Tree;
    use std::cell::RefCell;

    // ---- a made-up GNOME OS, and what dump says of it ----

    /// What `read` is given.  `Case::new` is a system without a fault; each
    /// test changes something in it.
    struct Case {
        id: Option<&'static str>,
        booted: Option<&'static str>,
        /// The verity transfer (0) and the usr transfer (1).
        reads: Vec<Read>,
        ukis: Vec<UkiFile>,
        mounts: String,
        esps: Vec<(String, String)>,
        parts: Vec<Part>,
        disks: Vec<Value>,
        dm: Vec<Value>,
        loops: Vec<Value>,
        files: Vec<(&'static str, &'static str)>,
        /// The symlinks, and what they lead to.
        links: Vec<(&'static str, &'static str)>,
        /// The mounts whose device `read` asked for.
        asked: RefCell<Vec<String>>,
    }

    const VERITY: usize = 0;
    const USR: usize = 1;
    /// The root hashes of versions 1 and 2 (`instance` makes the PARTUUIDs).
    const HASH1: &str = "c3d2";
    const HASH2: &str = "c5d4";
    const MOUNTS: &str = "\
1 0 0:1 / / rw - btrfs /dev/mapper/root rw
2 1 0:2 / /usr ro - erofs /dev/mapper/usr ro
3 1 0:3 / /boot rw - autofs systemd-1 rw
4 3 0:4 / /boot rw - vfat /dev/vda1 rw
";

    impl Case {
        fn new() -> Self {
            // autorewritten
            let shim = ("/boot/EFI/org.gnome.os/shimx64.efi", "");
            Self {
                id: Some("org.gnome.os"),
                booted: Some("2"),
                reads: vec![
                    transfer(
                        "80-v",
                        "partition",
                        "gnomeos_usr_v_@v",
                        &["vda2 D-2 1", "vda4 D-4 2"],
                    ),
                    transfer(
                        "81-u",
                        "partition",
                        "gnomeos_usr_@v",
                        &["vda3 C-3 1", "vda5 C-5 2"],
                    ),
                ],
                ukis: vec![uki("2", None, &["quiet usrhash=c5d4"])],
                mounts: MOUNTS.into(),
                esps: vec![("vda1".into(), "/boot".into())],
                parts: Vec::new(),
                disks: vec![json(
                    r#"{"name": "vda", "partitions": [
                        {"name": "vda5", "partlabel": "gnomeos_usr_2"},
                        {"name": "vda6", "partlabel": "root", "uuid": "E-6", "content":
                            {"type": "crypto_LUKS", "tokens": [{"type": "systemd-recovery"},
                                {"id": "no type"}, {"type": "systemd-tpm2"}]}}]}"#,
                )],
                dm: vec![
                    json(r#"{"name": "dm-root", "slaves": ["vda6"]}"#),
                    json(
                        r#"{"name": "dm-usr", "slaves": ["vda5", "vda4"],
                            "dm": {"dm_uuid": "CRYPT-VERITY-297938-usr"}}"#,
                    ),
                ],
                loops: vec![
                    json(r#"{"name": "loop1", "backing_file": "/other.img"}"#),
                    json(r#"{"name": "loop0", "backing_file": "/swap/default-swap"}"#),
                ],
                files: vec![
                    shim,
                    ("/boot/EFI/systemd/systemd-bootx64.efi", ""),
                    ("/etc/machine-id", ""),
                    ("/proc/cmdline", "rw usrhash=C5D4 quiet\n"),
                    (
                        "/proc/swaps",
                        "Filename Type Size Used Priority\n\
                         /dev/loop0 partition 3 0 -1\n\
                         /dev/vda9 partition 4 0 -2\n\
                         /loop0 file 5 0 -3\n",
                    ),
                ],
                links: Vec::new(),
                asked: RefCell::default(),
            }
        }

        fn read(&self) -> Option<GnomeOs> {
            // autorewritten
            let t = Tree::new("gnomeos-case");
            for (path, text) in &self.files {
                t.file(path, text);
            }
            for (path, target) in &self.links {
                t.symlink(path, target);
            }
            let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
            let os = self.id.map(|id| OsRelease(vec![("ID".into(), id.into())]));
            // /dev/mapper/usr is dm-usr here.
            let device = |m: &Mount| {
                self.asked
                    .borrow_mut()
                    .push(format!("{} {}", m.target, m.fstype));
                let name = m.source.strip_prefix("/dev/mapper/")?;
                Some(format!("dm-{name}"))
            };
            let inp = Input {
                os: os.as_ref(),
                arch: "x86_64",
                mounts: &parse_mountinfo(&self.mounts),
                esps: &self.esps,
                xbootldr: None,
                parts: self.parts.clone(),
                device: &device,
                own: None,
                image_file: &|_| None,
                entry_selected: None,
                gnome: Facts {
                    disks: &self.disks,
                    dm: &self.dm,
                    loops: &self.loops,
                },
            };
            let g = read(&sys, &inp, &self.reads, &self.ukis, self.booted)?;
            // The JSON says the refusals too, and names no layout with one.
            assert_eq!(
                g.json.get("refusals"),
                Some(&Value::from(g.refusals.clone()))
            );
            assert_eq!(
                g.json.get_str("layout"),
                g.refusals.is_empty().then_some("gnomeos-usr-ab")
            );
            Some(g)
        }

        /// The new system, changed by CHANGE, as dumped.
        fn with(change: impl FnOnce(&mut Self)) -> GnomeOs {
            let mut c = Self::new();
            change(&mut c);
            c.read().unwrap()
        }

        fn without_file(&mut self, path: &str) {
            let before = self.files.len();
            self.files.retain(|(p, _)| *p != path);
            assert_eq!(self.files.len(), before - 1, "{path}");
        }

        fn replace_mount(&mut self, from: &str, to: &str) {
            assert!(self.mounts.contains(from), "{from}");
            self.mounts = self.mounts.replace(from, to);
        }
    }

    fn json(text: &str) -> Value {
        parse(text).unwrap()
    }

    /// The transfer NAME with one target pattern (or more).
    fn transfer(name: &str, ty: &str, patterns: &str, instances: &[&str]) -> Read {
        let text = format!("[Target]\nType={ty}\nMatchPattern={patterns}\n");
        Read {
            t: Transfer::parse(name, &format!("/lib/{name}.transfer"), &text),
            dir: None,
            inst: instances.iter().map(|i| instance(i)).collect(),
        }
    }

    /// "DEVICE PARTUUID VERSION": without a PARTUUID where that is "-", an
    /// empty slot's partition where there is no version.
    fn instance(text: &str) -> Instance {
        // autorewritten
        let mut words = text.split(' ');
        let device = words.next().unwrap();
        let partuuid = words.next().unwrap();
        Instance {
            name: String::new(),
            m: words.next().map(|v| matched(v, None)),
            size: None,
            mode: None,
            part: Some(Part {
                device: device.into(),
                partuuid: (partuuid != "-").then(|| partuuid.into()),
                partlabel: format!("label-{device}"),
                size_bytes: Some(7),
                ..Part::default()
            }),
        }
    }

    fn matched(version: &str, tries_left: Option<u64>) -> Matched {
        Matched {
            version: version.into(),
            tries_left,
            tries_done: None,
        }
    }

    /// The UKI `u-VERSION`.  CMDLINES are its own, a profile's, then its
    /// addons'; "-" is none.
    fn uki(version: &str, tries_left: Option<u64>, cmdlines: &[&str]) -> UkiFile {
        // autorewritten
        let cmdline = |k: usize| {
            cmdlines
                .get(k)
                .filter(|c| **c != "-")
                .map(ToString::to_string)
        };
        UkiFile {
            transfer: String::new(),
            mount: String::new(),
            path: format!("u-{version}"),
            name: String::new(),
            m: matched(version, tries_left),
            size: None,
            sha256: None,
            uki: Some(crate::zfsbootmenu::Uki {
                cmdline: cmdline(0),
                ..Default::default()
            }),
            profiles: vec![Profile {
                profile: String::new(),
                cmdline: cmdline(1),
            }],
            extra_d: Some((
                String::new(),
                (2..cmdlines.len().max(2))
                    .map(|k| Addon {
                        path: String::new(),
                        size: None,
                        sha256: None,
                        cmdline: cmdline(k),
                        stub: None,
                        pe: true,
                    })
                    .collect(),
            )),
            selected: false,
        }
    }

    /// GOT is the JSON WANT, the order of the keys included.
    #[track_caller]
    fn same(got: &Value, want: &str) {
        assert_eq!(got.pretty(), json(want).pretty());
    }

    #[track_caller]
    fn says(g: &GnomeOs, refusals: &[&str], warnings: &[&str]) {
        assert_eq!(g.refusals, refusals, "refusals");
        assert_eq!(g.warnings, warnings, "warnings");
    }

    // ---- the names and the small helpers ----

    #[test]
    fn names() {
        // autorewritten
        assert_eq!(OS_ID, "org.gnome.os");
        assert_eq!(USR_PATTERN, "gnomeos_usr_@v");
        assert_eq!(VERITY_PATTERN, "gnomeos_usr_v_@v");
        assert_eq!(
            EMPTY_LABELS,
            ["_empty", "gnomeos_usr_empty", "gnomeos_usr_v_empty"]
        );
        assert_eq!(SHIM, "EFI/org.gnome.os/shimx64.efi");
        assert_eq!(SYSTEMD_BOOT, "EFI/systemd/systemd-bootx64.efi");
        assert_eq!(
            ROOT_NOTE,
            "GNOME OS: / is the btrfs top level as it is on disk (a non-recursive bind): /etc \
             there is the upper of the confext overlay at /etc, its whiteouts and opaque \
             directories included, never the merged view; /usr is the booted slot, taken raw \
             with the other slot (docs/design/gnome-os.md, \"One tree convention\")"
        );
    }

    #[test]
    fn empty_labels_by_system() {
        // autorewritten
        for (id, label, empty) in [
            (None, "_empty", true),
            (None, "gnomeos_usr_empty", false),
            (Some("debian"), "_empty", true),
            (Some("debian"), "gnomeos_usr_empty", false),
            (Some("debian"), "gnomeos_usr_v_empty", false),
            (Some("org.gnome.os"), "_empty", true),
            (Some("org.gnome.os"), "gnomeos_usr_empty", true),
            (Some("org.gnome.os"), "gnomeos_usr_v_empty", true),
            (Some("org.gnome.os"), "gnomeos_usr_51.1", false),
            (Some("org.gnome.os"), "", false),
        ] {
            let os = id.map(|id: &str| OsRelease(vec![("ID".into(), id.into())]));
            assert_eq!(empty_label(os.as_ref(), label), empty, "{id:?} {label}");
        }
    }

    #[test]
    fn roothash_is_both_partuuids() {
        assert_eq!(roothash("0A-b1-C2", "D3-e4"), "0ab1c2d3e4");
    }

    // ---- a whole dump ----

    #[test]
    fn a_system_without_a_fault() {
        // autorewritten
        let c = Case::new();
        let g = c.read().unwrap();
        says(&g, &[], &[]);
        assert_eq!(g.luks, ["vda6"]);
        assert_eq!(g.shim.as_deref(), Some("EFI/org.gnome.os/shimx64.efi"));
        assert_eq!(*c.asked.borrow(), ["/usr erofs"]);
        same(
            &g.json,
            r#"{
                "layout": "gnomeos-usr-ab",
                "booted_version": "2",
                "usrhash": "C5D4",
                "usr": {"device": "dm-usr", "fstype": "erofs",
                    "dm_uuid": "CRYPT-VERITY-297938-usr", "verity": true,
                    "slaves": ["vda5", "vda4"]},
                "slots": [
                    {"version": "1", "empty": false,
                        "usr": {"device": "vda3", "partuuid": "C-3",
                            "partlabel": "label-vda3", "size_bytes": 7},
                        "verity": {"device": "vda2", "partuuid": "D-2",
                            "partlabel": "label-vda2", "size_bytes": 7},
                        "roothash": "c3d2", "booted": false},
                    {"version": "2", "empty": false,
                        "usr": {"device": "vda5", "partuuid": "C-5",
                            "partlabel": "label-vda5", "size_bytes": 7},
                        "verity": {"device": "vda4", "partuuid": "D-4",
                            "partlabel": "label-vda4", "size_bytes": 7},
                        "roothash": "c5d4", "booted": true}],
                "ukis": [{"path": "u-2", "version": "2", "usrhashes": ["c5d4"],
                    "slots": ["2"], "blessed": true, "newer_than_booted": false}],
                "pending": [],
                "root": {"device": "vda6", "partuuid": "E-6", "encrypted": true,
                    "luks_tokens": ["systemd-recovery", "systemd-tpm2"],
                    "restored_marker_present": true},
                "esp": {"device": "vda1", "mounted_at": "/boot", "automount": true,
                    "fstab": false, "shim": "EFI/org.gnome.os/shimx64.efi",
                    "systemd_boot": true},
                "swap_files": [{"device": "loop0", "file": "/swap/default-swap",
                    "size_bytes": 3072}],
                "refusals": []
            }"#,
        );
    }

    /// Only os-release says GNOME OS: everything else is missing.
    #[test]
    fn a_system_with_nothing() {
        // autorewritten
        let c = Case {
            booted: None,
            reads: Vec::new(),
            ukis: Vec::new(),
            mounts: String::new(),
            esps: Vec::new(),
            disks: Vec::new(),
            dm: Vec::new(),
            loops: Vec::new(),
            files: Vec::new(),
            ..Case::new()
        };
        let g = c.read().unwrap();
        let refusals = [
            "this is GNOME OS, but no sysupdate partition transfer has \
             MatchPattern=gnomeos_usr_@v: a layout bko-holt hasn't seen",
            "this is GNOME OS, but no sysupdate partition transfer has \
             MatchPattern=gnomeos_usr_v_@v: a layout bko-holt hasn't seen",
            "this is GNOME OS, but nothing is mounted at /usr: a layout bko-holt hasn't seen",
            "this is GNOME OS, but no partition is named `root`: a layout bko-holt hasn't seen",
            "this is GNOME OS, and no ESP is mounted (gpt-auto's automount puts it at /boot): its \
             shim, systemd-boot and UKIs would not be backed up; ls /boot/ and dump again",
        ];
        says(&g, &refusals, &[]);
        assert!(g.luks.is_empty());
        assert_eq!(g.shim, None);
        assert!(c.asked.borrow().is_empty());
        let mut json = g.json;
        json.put("refusals", Value::Null);
        same(
            &json,
            r#"{
                "layout": null, "booted_version": null, "usrhash": null,
                "usr": {"device": null, "fstype": null, "dm_uuid": null, "verity": false,
                    "slaves": []},
                "slots": [], "ukis": [], "pending": [],
                "root": {"device": null, "partuuid": null, "encrypted": false,
                    "luks_tokens": [], "restored_marker_present": false},
                "esp": null, "swap_files": [], "refusals": null
            }"#,
        );
    }

    /// Everything that is refused, at once and in order.
    #[test]
    fn every_refusal_in_order() {
        // autorewritten
        let g = Case::with(|c| {
            c.id = Some("debian");
            c.booted = Some("0");
            c.reads.remove(VERITY);
            c.ukis = vec![uki("1", Some(3), &["-"])];
            c.replace_mount("erofs", "ext4");
            c.replace_mount("btrfs", "xfs");
            c.replace_mount(" / / ", " /@ / ");
            c.parts = vec![pending("vda3", PARTIAL_PENDING[3].0)];
            c.loops = vec![json(
                r#"{"name": "loop7", "backing_file": "/home/ann.home"}"#,
            )];
            c.disks = vec![disk("vdb", "gnomeos_usr_1"), disk("vda", "gnomeos_usr_1")];
            c.files = vec![("/proc/77/cmdline", "systemd-sysupdate\0")];
            c.esps.clear();
        });
        says(
            &g,
            &[
                "GNOME OS's usr transfer (/lib/81-u.transfer) is here but os-release says \
                 ID=debian: a layout bko-holt hasn't seen",
                "this is GNOME OS, but no sysupdate partition transfer has \
                 MatchPattern=gnomeos_usr_v_@v: a layout bko-holt hasn't seen",
                "this is GNOME OS, but /usr (/dev/mapper/usr, ext4) is not an erofs on \
                 dm-verity: a layout bko-holt hasn't seen",
                "GNOME OS: /usr's dm-verity device is on vda5 and vda4, which is no usr and \
                 usr-verity slot of the transfers: a layout bko-holt hasn't seen",
                "GNOME OS: the UKI u-1 (version 1) is newer than the booted 0 and not yet blessed \
                 (boot counting: 3 tries left): an update waits for its first good boot; boot it \
                 (or remove it) and dump again",
                "GNOME OS: vda3 (label-vda3) has sysupdate's usr, pending type: an update is \
                 under way or was interrupted; let it finish (updatectl update) or reboot, and \
                 dump again",
                "GNOME OS: systemd-sysupdate is running (pid 77): an update is under way; let it \
                 finish and dump again",
                "GNOME OS: /home/ann.home is an active systemd-homed home (loop7, on \
                 /home/ann.home): bko-holt v1 doesn't back one up while it's open; log the user \
                 out, or `homectl deactivate`, and dump again",
                "GNOME OS: vda and vdb each hold GNOME OS's usr slots: bko-holt v1 supports one \
                 GNOME OS disk",
                "this is GNOME OS, but no partition is named `root`: a layout bko-holt hasn't seen",
                "this is GNOME OS, but / (/dev/mapper/root, xfs, /@) isn't the btrfs top level: a \
                 layout bko-holt hasn't seen",
                "this is GNOME OS, and no ESP is mounted (gpt-auto's automount puts it at /boot): \
                 its shim, systemd-boot and UKIs would not be backed up; ls /boot/ and dump again",
            ],
            &[
                "GNOME OS: the 1 slot on vda3 has its usr partition but no usr-verity one",
                "GNOME OS: the 2 slot on vda5 has its usr partition but no usr-verity one",
                "GNOME OS: the UKI u-1 has no usrhash=: a /usr it boots can't be told",
            ],
        );
    }

    /// Everything that is warned of, at once and in order.
    #[test]
    fn every_warning_in_order() {
        // autorewritten
        let g = Case::with(|c| {
            c.booted = Some("0");
            c.reads[VERITY].inst.remove(0);
            c.ukis = vec![
                uki("1", None, &["-"]),
                uki("0", Some(1), &["usrhash=ff", "usrhash=c5d4"]),
            ];
            c.without_file("/proc/cmdline");
            c.files.push(("/proc/cmdline", "usrhash=ab"));
            c.without_file("/boot/EFI/org.gnome.os/shimx64.efi");
        });
        says(
            &g,
            &[],
            &[
                "GNOME OS: the 1 slot on vda3 has its usr partition but no usr-verity one",
                "GNOME OS: the booted slot is version 2, but os-release's IMAGE_VERSION is 0",
                "GNOME OS: the kernel command line's usrhash=ab isn't the booted slot's PARTUUIDs \
                 (c5d4), as the DPS has it",
                "GNOME OS: the UKI u-1 has no usrhash=: a /usr it boots can't be told",
                "GNOME OS: the UKI u-0 (version 0) boots the slot of version 2",
                "GNOME OS: the UKI u-0 (version 0) boots usrhash=ff, which no slot's PARTUUIDs \
                 are: its /usr isn't on this disk (a half version, kept as is)",
                "GNOME OS: the booted version's UKI u-0 still counts its tries (not blessed: \
                 boot-complete not reached yet); it comes back so named",
                NO_SHIM,
            ],
        );
    }

    const NO_SHIM: &str = "GNOME OS: the ESP has no EFI/org.gnome.os/shimx64.efi: GNOME's shim \
        isn't where GNOME OS puts it, so load names no loader for it";

    // ---- whether this is GNOME OS ----

    #[test]
    fn gnome_os_by_id_or_by_the_usr_transfer() {
        // autorewritten
        let other_id = |id: &str| {
            format!(
                "GNOME OS's usr transfer (/lib/81-u.transfer) is here but os-release says \
                 ID={id}: a layout bko-holt hasn't seen"
            )
        };
        let mut c = Case::new();
        for (id, says) in [
            (Some("org.gnome.os"), vec![]),
            (Some("debian"), vec![other_id("debian")]),
            (None, vec![other_id("")]),
        ] {
            c.id = id;
            assert_eq!(c.read().unwrap().refusals, says, "{id:?}");
        }
        // The usr-verity transfer alone doesn't make it GNOME OS.
        c.reads.remove(USR);
        c.id = Some("debian");
        assert!(c.read().is_none());
        c.id = None;
        assert!(c.read().is_none());
    }

    /// The transfer that has the pattern among its own and writes partitions;
    /// of two, the first.
    #[test]
    fn the_transfers_by_type_and_pattern() {
        // autorewritten
        for (ty, patterns, found) in [
            ("partition", "gnomeos_usr_@v", true),
            ("partition", "x_@v gnomeos_usr_@v y_@v", true),
            ("partition", "gnomeos_usr_@v.raw", false),
            ("partition", "gnomeos_usr_v_@v", false),
            ("regular-file", "gnomeos_usr_@v", false),
        ] {
            let mut c = Case::new();
            c.id = None;
            c.reads
                .insert(0, transfer("10-new", ty, patterns, &["vda5 C-5 2"]));
            let first = c.read().unwrap().refusals.remove(0);
            assert_eq!(first.contains("10-new"), found, "{ty} {patterns}: {first}");
        }
    }

    #[test]
    fn a_second_usr_verity_transfer_is_ignored() {
        let g = Case::with(|c| {
            let second = transfer("90-v", "partition", VERITY_PATTERN, &["vdb2 F-2 9"]);
            c.reads.push(second);
        });
        says(&g, &[], &[]);
        assert_eq!(slots(&g), ["1 vda3 vda2 c3d2", "2 vda5 vda4 c5d4 *"]);
    }

    // ---- the slots ----

    /// The slots as "VERSION USR VERITY ROOTHASH", with a "*" after the
    /// booted one.
    fn slots(g: &GnomeOs) -> Vec<String> {
        // autorewritten
        let word = |v: &Value, path: &[&str]| v.str_at(path).unwrap_or("-").to_string();
        g.json
            .arr_at(&["slots"])
            .iter()
            .map(|s| {
                assert_eq!(
                    s.bool_at(&["empty"]),
                    Some(s.str_at(&["version"]).is_none())
                );
                let words = [
                    word(s, &["version"]),
                    word(s, &["usr", "device"]),
                    word(s, &["verity", "device"]),
                    word(s, &["roothash"]),
                ];
                let booted = s.bool_at(&["booted"]) == Some(true);
                words.join(" ") + if booted { " *" } else { "" }
            })
            .collect()
    }

    #[test]
    fn slots_from_the_two_transfers() {
        // autorewritten
        // The usr partitions, the usr-verity ones, the slots, the warnings.
        type Row<'a> = (&'a [&'a str], &'a [&'a str], &'a [&'a str], &'a [String]);
        let lacks_verity = "has its usr partition but no usr-verity one";
        let lacks_usr = "has its usr-verity partition but no usr one";
        let rows: [Row<'_>; 8] = [
            (&[], &[], &[], &[]),
            // In the usr partitions' order, whatever the versions are.
            (
                &["a1 A 9", "a2 B 1"],
                &["b1 C 1", "b2 D 9"],
                &["9 a1 b2 ad", "1 a2 b1 bc"],
                &[],
            ),
            // Then the versions without a usr partition, then the empty slots.
            (
                &["a1 A", "a2 B 2"],
                &["b1 C 3", "b2 D", "b3 E 1"],
                &["2 a2 - -", "3 - b1 -", "1 - b3 -", "- a1 b2 ad"],
                &[
                    format!("GNOME OS: the 2 slot on a2 {lacks_verity}"),
                    format!("GNOME OS: the 3 slot on b1 {lacks_usr}"),
                    format!("GNOME OS: the 1 slot on b3 {lacks_usr}"),
                ],
            ),
            // The empty ones are paired in disk order; some may be left over.
            (
                &["a1 A", "a2 B"],
                &["b1 C"],
                &["- a1 b1 ac", "- a2 - -"],
                &[format!("GNOME OS: the empty slot on a2 {lacks_verity}")],
            ),
            (
                &["a1 A"],
                &["b1 C", "b2 D"],
                &["- a1 b1 ac", "- - b2 -"],
                &[format!("GNOME OS: the empty slot on b2 {lacks_usr}")],
            ),
            // A version twice.
            (
                &["a1 A 1", "a2 B 1"],
                &["b1 C 1", "b2 D 1"],
                &["1 a1 b1 ac", "1 a2 b1 bc"],
                &[],
            ),
            (
                &[],
                &["b1 C 1", "b2 D 1"],
                &["1 - b1 -"],
                &[format!("GNOME OS: the 1 slot on b1 {lacks_usr}")],
            ),
            // No root hash without both PARTUUIDs.
            (
                &["a1 - 1", "a2 B 2"],
                &["b1 C 1", "b2 - 2"],
                &["1 a1 b1 -", "2 a2 b2 -"],
                &[],
            ),
        ];
        for (usr, verity, want, warnings) in rows {
            let g = Case::with(|c| {
                c.reads[USR].inst = usr.iter().map(|i| instance(i)).collect();
                c.reads[VERITY].inst = verity.iter().map(|i| instance(i)).collect();
                c.ukis.clear();
            });
            assert_eq!(slots(&g), want, "{usr:?} {verity:?}");
            assert_eq!(g.warnings, warnings, "{usr:?} {verity:?}");
        }
    }

    /// What isn't a partition is no slot; what isn't known of one is null.
    #[test]
    fn slots_of_odd_instances() {
        // autorewritten
        let g = Case::with(|c| {
            for k in [USR, VERITY] {
                c.reads[k].inst[0].part = None;
                c.reads[k].inst.push(Instance {
                    part: None,
                    ..instance("x -")
                });
            }
            let part = c.reads[USR].inst[1].part.as_mut().unwrap();
            part.partuuid = None;
            part.size_bytes = None;
        });
        assert_eq!(slots(&g), ["2 vda5 vda4 - *"]);
        same(
            g.json.at(&["slots", "0", "usr"]).unwrap(),
            r#"{"device": "vda5", "partuuid": null, "partlabel": "label-vda5",
                "size_bytes": null}"#,
        );
    }

    #[test]
    fn a_missing_partition_is_null() {
        let g = Case::with(|c| c.reads[VERITY].inst.clear());
        assert_eq!(g.json.at(&["slots", "0", "verity"]), Some(&Value::Null));
        let g = Case::with(|c| c.reads[USR].inst.clear());
        assert_eq!(g.json.at(&["slots", "0", "usr"]), Some(&Value::Null));
    }

    // ---- /usr, and which slot is booted ----

    fn not_erofs_on_verity(source: &str, fstype: &str) -> String {
        format!(
            "this is GNOME OS, but /usr ({source}, {fstype}) is not an erofs on dm-verity: a \
             layout bko-holt hasn't seen"
        )
    }

    #[test]
    fn usr_must_be_an_erofs_on_verity() {
        // autorewritten
        let not_mounted =
            "this is GNOME OS, but nothing is mounted at /usr: a layout bko-holt hasn't seen";
        let usr = |mounts: &str, dm: &str| {
            let g = Case::with(|c| {
                c.mounts = format!("1 0 0:1 / / rw - btrfs /dev/mapper/root rw\n{mounts}");
                c.dm.insert(1, json(dm));
            });
            (g.refusals, g.json.get("usr").unwrap().compact())
        };
        let erofs = "2 1 0:2 / /usr ro - erofs /dev/mapper/usr ro\n";
        let good = r#"{"device":"dm-usr","fstype":"erofs","dm_uuid":"CRYPT-VERITY-297938-usr","verity":true,"slaves":["vda5","vda4"]}"#;
        let nothing = r#"{"device":null,"fstype":null,"dm_uuid":null,"verity":false,"slaves":[]}"#;
        for (mounts, dm, refusals, json) in [
            (erofs.to_string(), "{}", vec![], good),
            // The last mount counts, but no automount.
            (
                format!(
                    "3 1 0:3 / /usr ro - ext4 /dev/vda9 ro\n{erofs}\
                     4 1 0:4 / /usr rw - autofs systemd-1 rw\n\
                     5 1 0:5 / /usr/local rw - ext4 /dev/vda8 rw\n"
                ),
                "{}",
                vec![],
                good,
            ),
            (
                format!("{erofs}3 1 0:3 / /usr ro - ext4 /dev/vda9 ro\n"),
                // (No device-mapper one, so not this either.)
                r#"{"slaves": ["vda9"], "dm": {"dm_uuid": "CRYPT-VERITY-1"}}"#,
                vec![not_erofs_on_verity("/dev/vda9", "ext4")],
                r#"{"device":null,"fstype":"ext4","dm_uuid":null,"verity":false,"slaves":[]}"#,
            ),
            (
                "4 1 0:4 / /usr rw - autofs systemd-1 rw\n".into(),
                "{}",
                vec![not_mounted.to_string()],
                nothing,
            ),
            // An ext4 on dm-verity, an erofs on none, one on a device that
            // the dump doesn't list.
            (
                erofs.replace("erofs", "ext4"),
                "{}",
                vec![not_erofs_on_verity("/dev/mapper/usr", "ext4")],
                r#"{"device":"dm-usr","fstype":"ext4","dm_uuid":"CRYPT-VERITY-297938-usr","verity":true,"slaves":["vda5","vda4"]}"#,
            ),
            (
                erofs.into(),
                r#"{"name": "dm-usr", "slaves": ["vda5", 1], "dm": {"dm_uuid": "X-CRYPT-VERITY-"}}"#,
                vec![not_erofs_on_verity("/dev/mapper/usr", "erofs")],
                r#"{"device":"dm-usr","fstype":"erofs","dm_uuid":"X-CRYPT-VERITY-","verity":false,"slaves":["vda5"]}"#,
            ),
            (
                erofs.into(),
                r#"{"name": "dm-usr", "dm": {"dm_uuid": "CRYPT-VERITY"}}"#,
                vec![not_erofs_on_verity("/dev/mapper/usr", "erofs")],
                r#"{"device":"dm-usr","fstype":"erofs","dm_uuid":"CRYPT-VERITY","verity":false,"slaves":[]}"#,
            ),
            (
                erofs.replace("mapper/usr", "mapper/gone"),
                "{}",
                vec![not_erofs_on_verity("/dev/mapper/gone", "erofs")],
                r#"{"device":"dm-gone","fstype":"erofs","dm_uuid":null,"verity":false,"slaves":[]}"#,
            ),
        ] {
            let want = (refusals, json.to_string());
            assert_eq!(usr(&mounts, dm), want, "{mounts}{dm}");
        }
    }

    /// The booted slot is the one with just the slaves of /usr's device.
    #[test]
    fn booted_by_the_slaves() {
        // autorewritten
        let on = |slaves: &str| {
            format!(
                "GNOME OS: /usr's dm-verity device is on {slaves}, which is no usr and usr-verity \
                 slot of the transfers: a layout bko-holt hasn't seen"
            )
        };
        for (slaves, booted, refusal) in [
            (r#"["vda4", "vda5"]"#, Some(1), None),
            (r#"["vda5", "vda4"]"#, Some(1), None),
            (r#"["vda3", "vda2"]"#, Some(0), None),
            (r#"["vda9"]"#, Some(2), None),
            (r#"["vda8"]"#, Some(3), None),
            (r#"["vda5"]"#, None, Some(on("vda5"))),
            (r#"["vda5", "vda2"]"#, None, Some(on("vda5 and vda2"))),
            (
                r#"["vda5", "vda4", "vda3"]"#,
                None,
                Some(on("vda5 and vda4 and vda3")),
            ),
            ("[]", None, Some(on(""))),
        ] {
            let g = Case::with(|c| {
                // Two half slots: 3 (its usr) and 4 (its usr-verity).
                c.reads[USR].inst.push(instance("vda9 C-9 3"));
                c.reads[VERITY].inst.push(instance("vda8 D-8 4"));
                c.dm[1].put("slaves", json(slaves));
            });
            let found = slots(&g).iter().position(|s| s.ends_with('*'));
            assert_eq!(found, booted, "{slaves}");
            assert_eq!(g.refusals, Vec::from_iter(refusal), "{slaves}");
        }
        // Without dm-verity, that is all that is said.
        let g = Case::with(|c| {
            c.dm[1] = json(r#"{"name": "dm-usr", "slaves": ["vda9"], "dm": {"dm_uuid": "X"}}"#);
        });
        says(&g, &[&not_erofs_on_verity("/dev/mapper/usr", "erofs")], &[]);
    }

    #[test]
    fn of_two_slots_alike_the_first_is_booted() {
        let g = Case::with(|c| {
            c.reads[USR].inst = ["vda5 C-5 2", "vda5 C-5 1"].map(instance).into();
            c.reads[VERITY].inst = ["vda4 D-4 2", "vda4 D-4 1"].map(instance).into();
        });
        says(&g, &[], &[]);
        assert_eq!(slots(&g), ["2 vda5 vda4 c5d4 *", "1 vda5 vda4 c5d4"]);
    }

    #[test]
    fn the_booted_slots_version_and_hash() {
        // autorewritten
        let is = |slot: &str, os: &str| {
            format!(
                "GNOME OS: the booted slot is version {slot}, but os-release's IMAGE_VERSION is \
                 {os}"
            )
        };
        let hash = |hash: &str| {
            format!(
                "GNOME OS: the kernel command line's usrhash={hash} isn't the booted slot's \
                 PARTUUIDs (c5d4), as the DPS has it"
            )
        };
        // The booted slot's instances, IMAGE_VERSION, the command line.
        for (version, booted, cmdline, warnings) in [
            (" 2", Some("2"), "usrhash=c5d4", vec![]),
            (" 2", Some("2"), "usrhash=C5D4", vec![]),
            (" 2", Some("2"), "quiet", vec![]),
            (" 2", Some("1"), "", vec![is("2", "1")]),
            (" 2", None, "", vec![is("2", "(none)")]),
            ("", Some("2"), "", vec![is("empty", "2")]),
            ("", None, "", vec![]),
            (" 2", Some("2"), "usrhash=c3d2", vec![hash("c3d2")]),
            (
                " 2",
                Some("1"),
                "usrhash=Ab",
                vec![is("2", "1"), hash("Ab")],
            ),
        ] {
            let g = Case::with(|c| {
                c.reads[USR].inst = vec![instance(&format!("vda5 C-5{version}"))];
                c.reads[VERITY].inst = vec![instance(&format!("vda4 D-4{version}"))];
                c.ukis.clear();
                c.booted = booted;
                c.without_file("/proc/cmdline");
                c.files.push(("/proc/cmdline", cmdline));
            });
            assert_eq!(g.warnings, warnings, "{version} {booted:?} {cmdline}");
            assert_eq!(
                g.json.str_at(&["usrhash"]),
                cmdline.strip_prefix("usrhash="),
                "{cmdline}"
            );
        }
        // No PARTUUID, no hash to compare.
        let g = Case::with(|c| {
            c.reads[USR].inst[1] = instance("vda5 - 2");
            c.ukis.clear();
        });
        says(&g, &[], &[]);
    }

    // ---- the UKIs ----

    #[test]
    fn the_slots_that_ukis_boot() {
        // autorewritten
        // The command lines (`uki`), the hashes and the slots, the warnings.
        type Row<'a> = (&'a [&'a str], &'a str, &'a str, Vec<String>);
        let no_hash = "GNOME OS: the UKI u-2 has no usrhash=: a /usr it boots can't be told";
        let no_slot = |hash: &str| {
            format!(
                "GNOME OS: the UKI u-2 (version 2) boots usrhash={hash}, which no slot's \
                 PARTUUIDs are: its /usr isn't on this disk (a half version, kept as is)"
            )
        };
        let other =
            |v: &str| format!("GNOME OS: the UKI u-2 (version 2) boots the slot of version {v}");
        let (h1, h2) = (format!("usrhash={HASH1}"), format!("usrhash={HASH2}"));
        let rows: [Row<'_>; 10] = [
            (&[&h2], r#"["c5d4"]"#, r#"["2"]"#, vec![]),
            (&["-", &h2], r#"["c5d4"]"#, r#"["2"]"#, vec![]),
            (&["-", "-", &h2], r#"["c5d4"]"#, r#"["2"]"#, vec![]),
            (&["usrhash=C5D4"], r#"["C5D4"]"#, r#"["2"]"#, vec![]),
            (&["-"], "[]", "[]", vec![no_hash.into()]),
            (
                &["quiet", "roothash=c5d4", "rw"],
                "[]",
                "[]",
                vec![no_hash.into()],
            ),
            // Each once, sorted.
            (
                &[&h2, &h1, &h2, &h1],
                r#"["c3d2", "c5d4"]"#,
                r#"["1", "2"]"#,
                vec![other("1")],
            ),
            (
                &["usrhash=e8f7"],
                r#"["e8f7"]"#,
                r#"["empty"]"#,
                vec![other("empty")],
            ),
            (&["usrhash=c5"], r#"["c5"]"#, "[null]", vec![no_slot("c5")]),
            // The addons' own, and the warnings in the hashes' order.
            (
                &["usrhash=ff", "usrhash=c3d2", "-", "usrhash=aa"],
                r#"["aa", "c3d2", "ff"]"#,
                r#"[null, "1", null]"#,
                vec![no_slot("aa"), other("1"), no_slot("ff")],
            ),
        ];
        for (cmdlines, hashes, leads_to, warnings) in rows {
            let g = Case::with(|c| {
                c.ukis = vec![uki("2", None, cmdlines)];
                // A slot without a hash, which nothing leads to; an empty one.
                c.reads[USR].inst.insert(0, instance("vda9 - 0"));
                c.reads[VERITY].inst.insert(0, instance("vda10 D-9 0"));
                c.reads[USR].inst.push(instance("vda8 E-8"));
                c.reads[VERITY].inst.push(instance("vda7 F-7"));
            });
            assert_eq!(g.warnings, warnings, "{cmdlines:?}");
            assert!(g.refusals.is_empty(), "{cmdlines:?}: {:?}", g.refusals);
            same(
                g.json.at(&["ukis", "0"]).unwrap(),
                &format!(
                    r#"{{"path": "u-2", "version": "2", "usrhashes": {hashes},
                        "slots": {leads_to}, "blessed": true, "newer_than_booted": false}}"#
                ),
            );
        }
        // Of two slots with one hash, the first; a file that is no UKI.
        let g = Case::with(|c| {
            c.reads[USR].inst[0] = instance("vda3 C-5 1");
            c.reads[VERITY].inst[0] = instance("vda2 D-4 1");
            let mut broken = uki("2", None, &[]);
            broken.uki = None;
            broken.extra_d = None;
            c.ukis.push(broken);
        });
        says(&g, &[], &[&other("1"), no_hash]);
    }

    #[test]
    fn every_profile_of_a_uki_counts() {
        // autorewritten
        let g = Case::with(|c| {
            let mut two = uki("2", None, &["-", "usrhash=c5d4"]);
            two.profiles.push(Profile {
                profile: String::new(),
                cmdline: Some("usrhash=c3d2".into()),
            });
            c.ukis = vec![two];
        });
        says(
            &g,
            &[],
            &["GNOME OS: the UKI u-2 (version 2) boots the slot of version 1"],
        );
        same(
            g.json.at(&["ukis", "0"]).unwrap(),
            r#"{"path": "u-2", "version": "2", "usrhashes": ["c3d2", "c5d4"],
                "slots": ["1", "2"], "blessed": true, "newer_than_booted": false}"#,
        );
    }

    #[test]
    fn ukis_that_count_their_tries() {
        // autorewritten
        let refused = |version: &str, tries: u64| {
            format!(
                "GNOME OS: the UKI u-{version} (version {version}) is newer than the booted 9 and \
                 not yet blessed (boot counting: {tries} tries left): an update waits for its \
                 first good boot; boot it (or remove it) and dump again"
            )
        };
        let still = "GNOME OS: the booted version's UKI u-9 still counts its tries (not blessed: \
             boot-complete not reached yet); it comes back so named";
        // Version, tries, booted: newer, refusal, warning.
        for (version, tries, booted, newer, refusal, warning) in [
            // 10 is newer than 9: numbers, not text.
            ("10", None, Some("9"), true, None, None),
            ("10", Some(3), Some("9"), true, Some(refused("10", 3)), None),
            ("10", Some(0), Some("9"), true, Some(refused("10", 0)), None),
            ("10", Some(3), None, false, None, None),
            ("9", None, Some("9"), false, None, None),
            ("9", Some(3), Some("9"), false, None, Some(still)),
            ("9", Some(0), Some("9"), false, None, Some(still)),
            ("8", None, Some("9"), false, None, None),
            ("8", Some(3), Some("9"), false, None, None),
        ] {
            let g = Case::with(|c| {
                c.booted = booted;
                for k in [USR, VERITY] {
                    c.reads[k].inst.clear();
                }
                c.reads[USR]
                    .inst
                    .push(instance(&format!("vda5 C-5 {version}")));
                c.reads[VERITY]
                    .inst
                    .push(instance(&format!("vda4 D-4 {version}")));
                c.ukis = vec![uki(version, tries, &["usrhash=c5d4"])];
            });
            let case = format!("{version} {tries:?} {booted:?}");
            assert_eq!(g.refusals, Vec::from_iter(refusal), "{case}");
            // (Beside the booted slot's version, where it is another.)
            let warnings: Vec<&String> = g.warnings.iter().filter(|w| w.contains("UKI")).collect();
            assert_eq!(warnings, Vec::from_iter(warning), "{case}");
            let uki = g.json.at(&["ukis", "0"]).unwrap();
            assert_eq!(uki.bool_at(&["newer_than_booted"]), Some(newer), "{case}");
            assert_eq!(uki.bool_at(&["blessed"]), Some(tries.is_none()), "{case}");
        }
    }

    // ---- updates, homes, disks ----

    fn pending(device: &str, type_guid: &str) -> Part {
        Part {
            type_guid: type_guid.into(),
            ..instance(&format!("{device} -")).part.unwrap()
        }
    }

    #[test]
    fn partitions_sysupdate_has_not_finished() {
        // autorewritten
        let types = [
            (
                "vda5",
                "ac8558b5-455e-4869-8c5e-d8272455c06a",
                "usr, pending",
            ),
            (
                "vda3",
                "dc0226f3-2b45-4572-844b-c7575b748b24",
                "usr, partial",
            ),
            (
                "vda4",
                "f7362106-3756-44ad-8e7a-24edb3468ad1",
                "usr-verity, pending",
            ),
            (
                "vda2",
                "cbd16ce6-c684-4b88-a682-abc55864d645",
                "usr-verity, partial",
            ),
        ];
        let g = Case::with(|c| {
            c.parts = types.map(|(device, guid, _)| pending(device, guid)).into();
            // The usual type of a usr partition, nearly a pending one's, none.
            c.parts
                .insert(1, pending("vda7", "8484680c-9521-48c6-9c11-b0720656f69e"));
            c.parts
                .insert(2, pending("vda9", "ac8558b5-455e-4869-8c5e-d8272455c06b"));
            c.parts.push(pending("vda8", ""));
        });
        let refusals = types.map(|(device, _, state)| {
            format!(
                "GNOME OS: {device} (label-{device}) has sysupdate's {state} type: an update is \
                 under way or was interrupted; let it finish (updatectl update) or reboot, and \
                 dump again"
            )
        });
        assert_eq!(g.refusals, refusals);
        let list = types.map(|(device, guid, state)| {
            format!(
                r#"{{"device":"{device}","partlabel":"label-{device}","type":"{guid}","state":"{state}"}}"#
            )
        });
        assert_eq!(
            g.json.get("pending").unwrap().compact(),
            format!("[{}]", list.join(","))
        );
    }

    #[test]
    fn sysupdate_runs() {
        // autorewritten
        let g = Case::with(|c| {
            c.files.extend([
                ("/proc/100/cmdline", "systemd-sysupdate\0update\0"),
                ("/proc/20/cmdline", "/usr/lib/systemd/systemd-sysupdate\0"),
                // None of these is one.
                ("/proc/21/cmdline", "/usr/lib/systemd/systemd-sysupdated\0"),
                (
                    "/proc/22/cmdline",
                    "vi\0/usr/lib/systemd/systemd-sysupdate\0",
                ),
                ("/proc/23/cmdline", "/systemd-sysupdate/x\0"),
                ("/proc/24/cmdline", "my-systemd-sysupdate\0"),
                ("/proc/25/cmdline", ""),
                ("/proc/26/comm", "systemd-sysupda"),
                ("/proc/self/cmdline", "systemd-sysupdate\0"),
                ("/proc/27x/cmdline", "systemd-sysupdate\0"),
            ]);
        });
        says(
            &g,
            &[
                "GNOME OS: systemd-sysupdate is running (pid 20, 100): an update is under way; \
                 let it finish and dump again",
            ],
            &[],
        );
    }

    #[test]
    fn open_homes_are_refused() {
        // autorewritten
        let home = |file: &str, on: &str| {
            format!(
                "GNOME OS: {file} is an active systemd-homed home ({on}, on {file}): bko-holt v1 \
                 doesn't back one up while it's open; log the user out, or `homectl deactivate`, \
                 and dump again"
            )
        };
        let g = Case::with(|c| {
            c.loops = [
                r#"{"name": "loop3", "backing_file": "/home/bob.home"}"#,
                r#"{"name": "loop1", "backing_file": "/home/ann.home (deleted)"}"#,
                r#"{"backing_file": "/x.home"}"#,
                r#"{"name": "loop4", "backing_file": "/home/bob.home.img"}"#,
                r#"{"name": "loop5", "backing_file": "/srv/home"}"#,
                r#"{"name": "loop6", "backing_file": "/a.home (deleted) x"}"#,
                r#"{"name": "loop7.home"}"#,
            ]
            .map(json)
            .into();
        });
        assert_eq!(
            g.refusals,
            [
                home("/home/bob.home", "loop3"),
                home("/home/ann.home (deleted)", "loop1"),
                home("/x.home", ""),
            ]
        );
    }

    /// A disk with a partition of each of LABELS: `vda1`, `vda2`, ...
    fn disk(name: &str, labels: &str) -> Value {
        // autorewritten
        let parts: Vec<String> = labels
            .split(' ')
            .enumerate()
            .map(|(k, label)| format!(r#"{{"name": "{name}{}", "partlabel": "{label}"}}"#, k + 1))
            .collect();
        json(&format!(
            r#"{{"name": "{name}", "partitions": [{}]}}"#,
            parts.join(", ")
        ))
    }

    /// One disk has the slots, and the root is on it.
    #[test]
    fn the_disk_and_its_root() {
        // autorewritten
        let two = |disks: &str| {
            format!(
                "GNOME OS: {disks} each hold GNOME OS's usr slots: bko-holt v1 supports one GNOME \
                 OS disk"
            )
        };
        let no_root =
            "this is GNOME OS, but no partition is named `root`: a layout bko-holt hasn't seen";
        for (disks, root, refusals) in [
            (vec![("vda", "gnomeos_usr_1 root")], Some("vda2"), vec![]),
            (
                vec![("vda", "gnomeos_usr_v_empty root root")],
                Some("vda2"),
                vec![],
            ),
            (
                vec![
                    ("vda", "x root"),
                    ("vdb", "gnomeos_usr_1 gnomeos_usr_2 root"),
                ],
                Some("vdb3"),
                vec![],
            ),
            // The slots' disk isn't known: any root will do.
            (
                vec![
                    ("vda", "my-gnomeos_usr_1 gnomeos_x rootfs"),
                    ("vdb", "root"),
                ],
                Some("vdb1"),
                vec![],
            ),
            (
                vec![("vda", "root"), ("vdb", "gnomeos_usr_1 Root")],
                None,
                vec![no_root.to_string()],
            ),
            (
                vec![
                    ("vdc", "gnomeos_usr_1 root"),
                    ("vda", "gnomeos_usr_1 root"),
                    ("vdb", "root"),
                    ("vdc", "gnomeos_usr_1"),
                ],
                Some("vda2"),
                vec![two("vda and vdc")],
            ),
        ] {
            let g = Case::with(|c| {
                c.disks = disks.iter().map(|(name, l)| disk(name, l)).collect();
                // A disk without partitions, one without a name.
                c.disks.insert(0, json(r#"{"name": "vdz"}"#));
                c.disks
                    .push(json(r#"{"partitions": [{"partlabel": "x"}]}"#));
            });
            assert_eq!(g.json.str_at(&["root", "device"]), root, "{disks:?}");
            assert_eq!(g.refusals, refusals, "{disks:?}");
        }
        // A disk without a name counts as one.
        let g = Case::with(|c| {
            c.disks
                .push(json(r#"{"partitions": [{"partlabel": "gnomeos_usr_1"}]}"#));
        });
        assert_eq!(g.refusals, [two(" and vda"), no_root.to_string()]);
    }

    // ---- the root, the ESP, the swap files ----

    #[test]
    fn the_root_encrypted_or_not() {
        // autorewritten
        for (part, luks, want) in [
            (
                r#"{"name": "vda6", "content": {"type": "crypto_LUKS"}}"#,
                Some("vda6"),
                r#"{"device": "vda6", "partuuid": null, "encrypted": true, "luks_tokens": [],"#,
            ),
            (
                r#"{"uuid": "E", "content": {"type": "crypto_LUKS", "tokens": [{"type": "t"}]}}"#,
                None,
                r#"{"device": null, "partuuid": "E", "encrypted": true, "luks_tokens": ["t"],"#,
            ),
            (
                r#"{"name": "vda6", "content": {"type": "btrfs", "tokens": [{"type": "t"}]}}"#,
                None,
                r#"{"device": "vda6", "partuuid": null, "encrypted": false, "luks_tokens": [],"#,
            ),
        ] {
            let g = Case::with(|c| {
                let mut root = json(part);
                root.put("partlabel", "root");
                c.disks = vec![json(r#"{"name": "vda"}"#)];
                c.disks[0].put("partitions", vec![root]);
                // A folder is no marker.
                c.without_file("/etc/machine-id");
                c.files.push(("/etc/machine-id/x", ""));
            });
            says(&g, &[], &[]);
            assert_eq!(g.luks, Vec::from_iter(luks), "{part}");
            same(
                g.json.get("root").unwrap(),
                &format!("{want} \"restored_marker_present\": false}}"),
            );
        }
    }

    #[test]
    fn the_root_must_be_a_btrfs_top_level() {
        // autorewritten
        let good = "1 0 0:1 / / rw - btrfs /dev/mapper/root rw\n";
        let subvolume = "1 0 0:1 /@ / rw - btrfs /dev/vda6 rw\n";
        let ext4 = "1 0 0:1 / / rw - ext4 /dev/vda7 rw\n";
        let refusal = |mount: &str| {
            format!(
                "this is GNOME OS, but / ({mount}) isn't the btrfs top level: a layout bko-holt \
                 hasn't seen"
            )
        };
        for (mounts, refusals) in [
            (good.to_string(), vec![]),
            (String::new(), vec![]),
            (subvolume.into(), vec![refusal("/dev/vda6, btrfs, /@")]),
            (ext4.into(), vec![refusal("/dev/vda7, ext4, /")]),
            // The last mount at / counts.
            (format!("{ext4}{good}"), vec![]),
            (
                format!("{good}{subvolume}"),
                vec![refusal("/dev/vda6, btrfs, /@")],
            ),
        ] {
            let g = Case::with(|c| {
                let rest = c.mounts.split_once('\n').unwrap().1;
                c.mounts = format!("{mounts}{rest}");
            });
            assert_eq!(g.refusals, refusals, "{mounts}");
        }
    }

    #[test]
    fn the_esp() {
        // autorewritten
        const SHIM_THERE: (&str, &str) = ("/EFI/org.gnome.os/shimx64.efi", "");
        // Where the first ESP is mounted, a file more, what is said of it.
        for (at, file, automount, fstab, shim, systemd_boot) in [
            ("/boot", None, true, false, true, true),
            ("/boot/", None, false, false, true, true),
            ("/boot", Some(("/etc/fstab", "")), true, true, true, true),
            ("/usr", None, false, false, false, false),
            ("/", Some(SHIM_THERE), false, false, true, false),
            (
                "/efi",
                Some(("/efi/EFI/systemd/systemd-bootx64.efi", "")),
                false,
                false,
                false,
                true,
            ),
            // A folder is no shim.
            (
                "/efi",
                Some(("/efi/EFI/org.gnome.os/shimx64.efi/x", "")),
                false,
                false,
                false,
                false,
            ),
        ] {
            let g = Case::with(|c| {
                c.esps = vec![("vdb1".into(), at.into()), ("vda1".into(), "/boot".into())];
                c.files.extend(file);
            });
            let warnings: &[&str] = if shim { &[] } else { &[NO_SHIM] };
            says(&g, &[], warnings);
            assert_eq!(g.shim.as_deref(), shim.then_some(SHIM), "{at} {file:?}");
            let shim = if shim {
                r#""EFI/org.gnome.os/shimx64.efi""#
            } else {
                "null"
            };
            same(
                g.json.get("esp").unwrap(),
                &format!(
                    r#"{{"device": "vdb1", "mounted_at": "{at}", "automount": {automount},
                        "fstab": {fstab}, "shim": {shim}, "systemd_boot": {systemd_boot}}}"#
                ),
            );
        }
    }

    /// An fstab is there even as a link to nothing.
    #[test]
    fn an_fstab_that_leads_nowhere() {
        let g = Case::with(|c| c.links.push(("/etc/fstab", "/nowhere")));
        assert_eq!(g.json.bool_at(&["esp", "fstab"]), Some(true));
    }

    #[test]
    fn swap_files_on_loop_devices() {
        // autorewritten
        let g = Case::with(|c| {
            c.loops.push(json(r#"{"name": "loop2"}"#));
            c.loops
                .push(json(r#"{"name": "loop0", "backing_file": "/second"}"#));
            c.without_file("/proc/swaps");
            c.files.push((
                "/proc/swaps",
                "Filename Type Size Used Priority\n\
                 /dev/loop2 partition 1 0 -1\n\
                 /dev/zram0 partition 2 0 -1\n\
                 /dev/loop0 partition 4 0 -1\n",
            ));
        });
        same(
            g.json.get("swap_files").unwrap(),
            r#"[{"device": "loop2", "file": null, "size_bytes": 1024},
                {"device": "loop0", "file": "/swap/default-swap", "size_bytes": 4096}]"#,
        );
    }

    // ---- the LUKS2 headers ----

    #[test]
    fn headers_that_must_be_kept() {
        // autorewritten
        // The LUKS devices, the headers' devices, DIR, the refusals, the
        // warnings.
        type Row<'a> = (
            &'a [&'a str],
            &'a [&'a str],
            &'a str,
            Vec<String>,
            Vec<String>,
        );
        let missing = |device: &str| {
            format!(
                "GNOME OS: the LUKS2 header of {device} wasn't kept (the warnings say why): load \
                 keeps it, with its TPM2 token and recovery key, and can't restore the root \
                 without it; dump again as root, with cryptsetup and room in the header directory"
            )
        };
        let kept = |dir: &str| {
            format!(
                "GNOME OS: the root's LUKS2 header is a file in {dir}: keep it with this dump, in \
                 the same directory as the layout (load looks there, or in its --luks-header-dir)"
            )
        };
        let ram = crate::luksheader::DEFAULT_DIR;
        let rows: [Row<'_>; 6] = [
            (&[], &["vda6"], "/d", vec![], vec![]),
            (&["vda6"], &["vda5", "vda6"], "/d", vec![], vec![kept("/d")]),
            (
                &["vda6"],
                &["vda6"],
                ram,
                vec![],
                vec![kept(&format!("{ram} (RAM, gone at the next boot)"))],
            ),
            (&["vda6"], &["vda5"], "/d", vec![missing("vda6")], vec![]),
            (
                &["b", "a"],
                &[],
                "/d",
                vec![missing("b"), missing("a")],
                vec![],
            ),
            (
                &["b", "a"],
                &["b"],
                "/d",
                vec![missing("a")],
                vec![kept("/d")],
            ),
        ];
        for (luks, headers, dir, refusals, warnings) in rows {
            let case = format!("{luks:?} {headers:?} {dir}");
            let t = Tree::new("gnomeos-headers");
            let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
            let mut g = GnomeOs {
                json: json(r#"{"layout": "x", "refusals": ["first"]}"#),
                refusals: vec!["first".into()],
                warnings: Vec::new(),
                luks: luks.iter().map(ToString::to_string).collect(),
                shim: None,
            };
            let headers: Vec<Value> = headers
                .iter()
                .map(|d| json(&format!(r#"{{"device": "{d}"}}"#)))
                .collect();
            g.require_headers(&sys, &headers, dir);
            let refusals = [vec!["first".to_string()], refusals].concat();
            assert_eq!(g.refusals, refusals, "{case}");
            assert!(g.warnings.is_empty(), "{case}");
            assert_eq!(sys.warnings(), warnings, "{case}");
            assert_eq!(g.json.str_at(&["layout"]), Some("x"));
            assert_eq!(g.json.get("refusals"), Some(&refusals.into()), "{case}");
        }
    }
}
