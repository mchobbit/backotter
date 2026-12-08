//! GNOME OS's part of `boot.sysupdate` (docs/design/gnome-os.md, GN2): on
//! top of the generic transfers, versions and UKIs (`crate::sysupdate`),
//! its A/B `/usr` slots (an erofs and its dm-verity hash, raw GPT
//! partitions: `crate::rawpart`), which one is booted, which slot each
//! UKI's `usrhash=` leads to, the ESP gpt-auto mounts, shim in
//! `EFI/org.gnome.os`, the root (btrfs, LUKS2 sealed to the TPM2 where
//! there is one: its header kept by default), and v1's refusals.
//!
//! What the guests showed (gnomeos51, gnomeos51-tpm; "What GN2 found"):
//! `/usr` is `/dev/mapper/usr`, dm uuid `CRYPT-VERITY-<the hash
//! superblock's UUID>-usr`, its slaves the booted usr and usr-verity
//! partitions; that UUID is the same in both slots, so a slot is found by
//! its PARTUUIDs, never by it.  Per the DPS each slot's root hash is its
//! usr PARTUUID's 128 bits then its usr-verity PARTUUID's, which is the
//! `usrhash=` of the UKI that boots it.  The installer's (and the initrd
//! repart's) empty pair is `gnomeos_usr_empty` / `gnomeos_usr_v_empty`,
//! which sysupdate matches as version "empty" and ranks below every real
//! version; here they are empty slots, never a version.

use super::{Read, UkiFile, cmdline_arg};
use crate::json::{Obj, Value};
use crate::osrel::OsRelease;
use crate::sys::Sys;

pub(crate) const OS_ID: &str = "org.gnome.os";
/// The usr transfer's target pattern ([seen] 81-gnomeos-usr.transfer).
pub(crate) const USR_PATTERN: &str = "gnomeos_usr_@v";
/// The usr-verity transfer's ([seen] 80-gnomeos-usr-verity.transfer).
pub(crate) const VERITY_PATTERN: &str = "gnomeos_usr_v_@v";
/// The GPT names of an empty slot: sysupdate's own, and the installer's
/// (and the initrd repart's, seen remaking a deleted pair) pair.
pub(crate) const EMPTY_LABELS: [&str; 3] = ["_empty", "gnomeos_usr_empty", "gnomeos_usr_v_empty"];
/// shim, signed by GNOME's key, and the systemd-boot it loads.
pub(crate) const SHIM: &str = "EFI/org.gnome.os/shimx64.efi";
pub(crate) const SYSTEMD_BOOT: &str = "EFI/systemd/systemd-bootx64.efi";
/// The GPT types sysupdate gives a usr or usr-verity partition while it
/// writes it (partial) or before it's made current (pending): derived from
/// systemd's app IDs, not DPS types (docs/design/gnome-os.md, "What GN1
/// found").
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

/// Whether LABEL is an empty slot's GPT name on the system OS.
pub(crate) fn empty_label(os: Option<&OsRelease>, label: &str) -> bool {
    label == "_empty"
        || (os.and_then(|o| o.get("ID")) == Some(OS_ID) && EMPTY_LABELS.contains(&label))
}

/// A slot's root hash by the DPS: its usr PARTUUID's 32 hex digits, then its
/// usr-verity PARTUUID's.
pub(crate) fn roothash(usr: &str, verity: &str) -> String {
    let h = |u: &str| u.replace('-', "").to_ascii_lowercase();
    format!("{}{}", h(usr), h(verity))
}

/// What dump knows beside the sysupdate input: the dump's own sections.
#[derive(Default)]
pub(crate) struct Facts<'a> {
    pub disks: &'a [Value],
    pub dm: &'a [Value],
    pub loops: &'a [Value],
}

/// GNOME OS's part of the dump.
pub(crate) struct GnomeOs {
    pub json: Value,
    pub refusals: Vec<String>,
    pub warnings: Vec<String>,
    /// The LUKS devices whose headers dump keeps by default (the root's).
    pub luks: Vec<String>,
    /// shim's path on the ESP, when it's there.
    pub shim: Option<String>,
}

impl GnomeOs {
    /// Every LUKS device's header must be among HEADERS (the dump's
    /// `storage.luks_headers`): one that isn't is refused, as on Ubuntu
    /// Core, since load keeps the header (the TPM2 token and the recovery
    /// key's keyslot) and can't without it.
    pub(crate) fn require_headers(&mut self, sys: &Sys, headers: &[Value], dir: &str) {
        let kept = |d: &str| {
            headers
                .iter()
                .any(|h| h.get("device").and_then(Value::as_str) == Some(d))
        };
        let missing: Vec<String> = self.luks.iter().filter(|d| !kept(d)).cloned().collect();
        for d in &missing {
            self.refusals.push(format!("GNOME OS: the LUKS2 header of {d} wasn't kept (the warnings say why): load keeps it, with its TPM2 token and recovery key, and can't restore the root without it; dump again as root, with cryptsetup and room in the header directory"));
        }
        if !self.luks.is_empty() && missing.len() < self.luks.len() {
            sys.warn(format!("GNOME OS: the root's LUKS2 header is a file in {dir}{}: keep it with this dump, in the same directory as the layout (load looks there, or in its --luks-header-dir)", if dir == crate::luksheader::DEFAULT_DIR { " (RAM, gone at the next boot)" } else { "" }));
        }
        if let Some(v) = self.json.get_mut("refusals") {
            *v = Value::from(self.refusals.clone());
        }
    }
}

fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}

/// The partitions of DISKS (name, its JSON, its disk's name).
fn partitions(disks: &[Value]) -> Vec<(&Value, &str)> {
    disks
        .iter()
        .flat_map(|d| {
            let disk = s(d, "name").unwrap_or("");
            d.get("partitions")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(move |p| (p, disk))
        })
        .collect()
}

/// The process ids whose program is systemd-sysupdate (not
/// systemd-sysupdated, the idle D-Bus service: by argv[0], since comm cuts
/// both to 15 characters).
fn sysupdate_jobs(sys: &Sys) -> Vec<String> {
    sys.list("/proc")
        .into_iter()
        .filter(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_digit()))
        .filter(|p| {
            sys.read(&format!("/proc/{p}/cmdline")).is_some_and(|c| {
                let argv0 = c.split('\0').next().unwrap_or("");
                argv0.rsplit('/').next() == Some("systemd-sysupdate")
            })
        })
        .collect()
}

struct Slot<'a> {
    version: Option<String>,
    usr: Option<&'a super::Instance>,
    verity: Option<&'a super::Instance>,
}

fn part_json(i: Option<&super::Instance>) -> Value {
    i.and_then(|i| i.part.as_ref()).map_or(Value::Null, |p| {
        Obj::new()
            .set("device", p.device.as_str())
            .set("partuuid", p.partuuid.clone())
            .set("partlabel", p.partlabel.as_str())
            .set("size_bytes", p.size_bytes)
            .build()
    })
}

fn dev_of(i: Option<&super::Instance>) -> Option<&str> {
    i.and_then(|i| i.part.as_ref()).map(|p| p.device.as_str())
}

/// GNOME OS's part, when this is GNOME OS (os-release's ID) or its usr
/// transfer is here.
#[allow(clippy::too_many_lines)]
pub(super) fn read(
    sys: &Sys,
    inp: &super::Input<'_>,
    reads: &[Read],
    ukis: &[UkiFile],
    booted: Option<&str>,
) -> Option<GnomeOs> {
    let id = inp.os.and_then(|o| o.get("ID"));
    let has = |pat: &str| {
        reads.iter().find(|r| {
            r.t.target_type() == "partition" && r.t.target_patterns().iter().any(|p| p == pat)
        })
    };
    let usr_t = has(USR_PATTERN);
    let ver_t = has(VERITY_PATTERN);
    if id != Some(OS_ID) && usr_t.is_none() {
        return None;
    }
    let f = &inp.gnome;
    let mut refusals: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    if id != Some(OS_ID) {
        refusals.push(format!(
            "GNOME OS's usr transfer ({}) is here but os-release says ID={}: a layout bko-holt hasn't seen",
            usr_t.map_or("", |r| r.t.path.as_str()),
            id.unwrap_or("")
        ));
    }
    for (pat, r) in [(USR_PATTERN, usr_t), (VERITY_PATTERN, ver_t)] {
        if r.is_none() {
            refusals.push(format!("this is GNOME OS, but no sysupdate partition transfer has MatchPattern={pat}: a layout bko-holt hasn't seen"));
        }
    }
    // The slots: each version's usr and usr-verity partitions; the empty
    // ones paired in disk order.
    fn inst(r: Option<&Read>) -> Vec<&super::Instance> {
        r.map(|r| r.inst.iter().filter(|i| i.part.is_some()).collect())
            .unwrap_or_default()
    }
    let (usrs, vers) = (inst(usr_t), inst(ver_t));
    let mut slots: Vec<Slot<'_>> = Vec::new();
    for u in usrs.iter().filter(|i| i.m.is_some()) {
        let v = u.m.as_ref().map(|m| m.version.clone());
        let verity = vers
            .iter()
            .find(|x| x.m.as_ref().map(|m| &m.version) == v.as_ref())
            .copied();
        slots.push(Slot {
            version: v,
            usr: Some(*u),
            verity,
        });
    }
    for x in vers.iter().filter(|x| x.m.is_some()) {
        let v = x.m.as_ref().map(|m| m.version.clone());
        if !slots.iter().any(|s| s.version == v) {
            slots.push(Slot {
                version: v,
                usr: None,
                verity: Some(*x),
            });
        }
    }
    let (eu, ev): (Vec<_>, Vec<_>) = (
        usrs.iter().filter(|i| i.m.is_none()).collect(),
        vers.iter().filter(|i| i.m.is_none()).collect(),
    );
    for k in 0..eu.len().max(ev.len()) {
        slots.push(Slot {
            version: None,
            usr: eu.get(k).map(|i| **i),
            verity: ev.get(k).map(|i| **i),
        });
    }
    for sl in slots
        .iter()
        .filter(|s| s.usr.is_none() || s.verity.is_none())
    {
        let have = dev_of(sl.usr).or(dev_of(sl.verity)).unwrap_or("");
        warnings.push(format!(
            "GNOME OS: the {} slot on {have} has its {} partition but no {} one",
            sl.version.as_deref().unwrap_or("empty"),
            if sl.usr.is_some() {
                "usr"
            } else {
                "usr-verity"
            },
            if sl.usr.is_some() {
                "usr-verity"
            } else {
                "usr"
            },
        ));
    }
    let slot_hash = |sl: &Slot<'_>| -> Option<String> {
        let pu = sl.usr?.part.as_ref()?.partuuid.as_deref()?;
        let pv = sl.verity?.part.as_ref()?.partuuid.as_deref()?;
        Some(roothash(pu, pv))
    };
    // /usr: an erofs on a dm-verity device whose slaves are the booted slot.
    let usr_mount = inp
        .mounts
        .iter()
        .rev()
        .find(|m| m.target == "/usr" && m.fstype != "autofs");
    let usr_dev = usr_mount.and_then(|m| (inp.device)(m));
    let usr_dm = usr_dev
        .as_deref()
        .and_then(|d| f.dm.iter().find(|x| s(x, "name") == Some(d)));
    let dm_uuid = usr_dm.and_then(|x| x.str_at(&["dm", "dm_uuid"]));
    let verity = dm_uuid.is_some_and(|u| u.starts_with("CRYPT-VERITY-"));
    let slaves: Vec<String> = usr_dm
        .and_then(|x| x.get("slaves"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    match usr_mount {
        None => refusals.push("this is GNOME OS, but nothing is mounted at /usr: a layout bko-holt hasn't seen".into()),
        Some(m) if m.fstype != "erofs" || !verity => refusals.push(format!(
            "this is GNOME OS, but /usr ({}, {}) is not an erofs on dm-verity: a layout bko-holt hasn't seen",
            m.source, m.fstype
        )),
        Some(_) => {}
    }
    let cmdline = sys.read("/proc/cmdline").unwrap_or_default();
    let usrhash = cmdline_arg(&cmdline, "usrhash");
    let booted_idx = slots.iter().position(|sl| {
        let mut d: Vec<&str> = [dev_of(sl.usr), dev_of(sl.verity)]
            .into_iter()
            .flatten()
            .collect();
        let mut want: Vec<&str> = slaves.iter().map(String::as_str).collect();
        d.sort_unstable();
        want.sort_unstable();
        !want.is_empty() && d == want
    });
    if verity && booted_idx.is_none() {
        refusals.push(format!(
            "GNOME OS: /usr's dm-verity device is on {}, which is no usr and usr-verity slot of the transfers: a layout bko-holt hasn't seen",
            slaves.join(" and ")
        ));
    }
    if let Some(sl) = booted_idx.and_then(|i| slots.get(i)) {
        if sl.version.as_deref() != booted {
            warnings.push(format!(
                "GNOME OS: the booted slot is version {}, but os-release's IMAGE_VERSION is {}",
                sl.version.as_deref().unwrap_or("empty"),
                booted.unwrap_or("(none)")
            ));
        }
        if let (Some(h), Some(c)) = (slot_hash(sl), usrhash.as_deref()) {
            if !h.eq_ignore_ascii_case(c) {
                warnings.push(format!("GNOME OS: the kernel command line's usrhash={c} isn't the booted slot's PARTUUIDs ({h}), as the DPS has it"));
            }
        }
    }
    // The UKIs of the kernel transfer: which slot each one's usrhash= (and
    // every profile's and addon's) leads to.
    let mut uki_json: Vec<Value> = Vec::new();
    for u in ukis {
        let mut hashes: Vec<String> = u
            .cmdline()
            .and_then(|c| cmdline_arg(c, "usrhash"))
            .into_iter()
            .collect();
        hashes.extend(
            u.profiles
                .iter()
                .filter_map(|p| p.cmdline.as_deref().and_then(|c| cmdline_arg(c, "usrhash"))),
        );
        hashes.extend(
            u.extra_d
                .iter()
                .flat_map(|(_, a)| a)
                .filter_map(|a| a.cmdline.as_deref().and_then(|c| cmdline_arg(c, "usrhash"))),
        );
        hashes.sort();
        hashes.dedup();
        let slot_of = |h: &str| {
            slots
                .iter()
                .find(|sl| slot_hash(sl).is_some_and(|x| x.eq_ignore_ascii_case(h)))
        };
        let to: Vec<Option<String>> = hashes
            .iter()
            .map(|h| slot_of(h).map(|sl| sl.version.clone().unwrap_or_else(|| "empty".into())))
            .collect();
        if hashes.is_empty() {
            warnings.push(format!(
                "GNOME OS: the UKI {} has no usrhash=: a /usr it boots can't be told",
                u.path
            ));
        }
        for (h, t) in hashes.iter().zip(&to) {
            match t {
                None => warnings.push(format!("GNOME OS: the UKI {} (version {}) boots usrhash={h}, which no slot's PARTUUIDs are: its /usr isn't on this disk (a half version, kept as is)", u.path, u.m.version)),
                Some(v) if *v != u.m.version => warnings.push(format!("GNOME OS: the UKI {} (version {}) boots the slot of version {v}", u.path, u.m.version)),
                Some(_) => {}
            }
        }
        // A UKI still counting its tries isn't blessed yet: a newer one is
        // an update that hasn't booted well once (refused); the booted
        // version's own is a boot that hasn't reached boot-complete.
        let newer = booted.is_some_and(|b| {
            crate::load::transactional::vercmp(&u.m.version, b) == std::cmp::Ordering::Greater
        });
        let counting = u.m.tries_left.is_some();
        if counting && newer {
            refusals.push(format!("GNOME OS: the UKI {} (version {}) is newer than the booted {} and not yet blessed (boot counting: {} tries left): an update waits for its first good boot; boot it (or remove it) and dump again", u.path, u.m.version, booted.unwrap_or(""), u.m.tries_left.unwrap_or(0)));
        } else if counting && booted == Some(u.m.version.as_str()) {
            warnings.push(format!("GNOME OS: the booted version's UKI {} still counts its tries (not blessed: boot-complete not reached yet); it comes back so named", u.path));
        }
        uki_json.push(
            Obj::new()
                .set("path", u.path.as_str())
                .set("version", u.m.version.as_str())
                .set("usrhashes", hashes.clone())
                .set("slots", to)
                .set("blessed", !counting)
                .set("newer_than_booted", newer)
                .build(),
        );
    }
    // Partitions sysupdate is writing, or wrote and hasn't made current.
    let pending: Vec<Value> = inp
        .parts
        .iter()
        .filter_map(|p| {
            PARTIAL_PENDING
                .iter()
                .find(|(g, _)| *g == p.type_guid)
                .map(|(_, what)| (p, *what))
        })
        .map(|(p, what)| {
            refusals.push(format!("GNOME OS: {} ({}) has sysupdate's {what} type: an update is under way or was interrupted; let it finish (updatectl update) or reboot, and dump again", p.device, p.partlabel));
            Obj::new()
                .set("device", p.device.as_str())
                .set("partlabel", p.partlabel.as_str())
                .set("type", p.type_guid.as_str())
                .set("state", what)
                .build()
        })
        .collect();
    let jobs = sysupdate_jobs(sys);
    if !jobs.is_empty() {
        refusals.push(format!("GNOME OS: systemd-sysupdate is running (pid {}): an update is under way; let it finish and dump again", jobs.join(", ")));
    }
    // An active systemd-homed home: a LUKS image on a loop device.
    for l in f.loops {
        if let Some(b) =
            s(l, "backing_file").filter(|b| b.trim_end_matches(" (deleted)").ends_with(".home"))
        {
            refusals.push(format!("GNOME OS: {} is an active systemd-homed home ({}, on {}): bko-holt v1 doesn't back one up while it's open; log the user out, or `homectl deactivate`, and dump again", b, s(l, "name").unwrap_or(""), b));
        }
    }
    // One GNOME OS disk only.
    let parts = partitions(f.disks);
    let mut os_disks: Vec<&str> = parts
        .iter()
        .filter(|(p, _)| s(p, "partlabel").is_some_and(|l| l.starts_with("gnomeos_usr")))
        .map(|(_, d)| *d)
        .collect();
    os_disks.sort_unstable();
    os_disks.dedup();
    if os_disks.len() > 1 {
        refusals.push(format!(
            "GNOME OS: {} each hold GNOME OS's usr slots: bko-holt v1 supports one GNOME OS disk",
            os_disks.join(" and ")
        ));
    }
    // The root: GPT name `root`, btrfs, LUKS2 where there's a TPM2.
    let root_disk = os_disks.first().copied();
    let root = parts
        .iter()
        .find(|(p, d)| s(p, "partlabel") == Some("root") && root_disk.is_none_or(|r| r == *d))
        .map(|(p, _)| *p);
    let encrypted = root.is_some_and(|p| p.str_at(&["content", "type"]) == Some("crypto_LUKS"));
    let luks: Vec<String> = root
        .filter(|_| encrypted)
        .and_then(|p| s(p, "name"))
        .map(str::to_string)
        .into_iter()
        .collect();
    let tokens: Vec<String> = root
        .filter(|_| encrypted)
        .and_then(|p| p.at(&["content", "tokens"]))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|t| s(t, "type"))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    if root.is_none() {
        refusals.push(
            "this is GNOME OS, but no partition is named `root`: a layout bko-holt hasn't seen"
                .into(),
        );
    }
    let root_mount = inp.mounts.iter().rev().find(|m| m.target == "/");
    if let Some(m) = root_mount.filter(|m| m.fstype != "btrfs" || m.root != "/") {
        refusals.push(format!("this is GNOME OS, but / ({}, {}, {}) isn't the btrfs top level: a layout bko-holt hasn't seen", m.source, m.fstype, m.root));
    }
    // The ESP gpt-auto mounts at /boot (an automount), with no fstab line.
    let esp = inp.esps.first().cloned();
    if esp.is_none() {
        refusals.push("this is GNOME OS, and no ESP is mounted (gpt-auto's automount puts it at /boot): its shim, systemd-boot and UKIs would not be backed up; ls /boot/ and dump again".into());
    }
    let automount = esp.as_ref().is_some_and(|(_, at)| {
        inp.mounts
            .iter()
            .any(|m| m.target == *at && m.fstype == "autofs")
    });
    let on_esp = |rel: &str| {
        esp.as_ref()
            .is_some_and(|(_, at)| sys.is_file(&format!("{}/{rel}", at.trim_end_matches('/'))))
    };
    let shim = on_esp(SHIM).then(|| SHIM.to_string());
    if esp.is_some() && shim.is_none() {
        warnings.push(format!("GNOME OS: the ESP has no {SHIM}: GNOME's shim isn't where GNOME OS puts it, so load names no loader for it"));
    }
    // A swap file (51.1-66's /swap/default-swap, on a loop device).
    let swap_files: Vec<Value> = sys
        .read("/proc/swaps")
        .map(|t| crate::mounts::parse_swaps(&t))
        .unwrap_or_default()
        .iter()
        .filter_map(|sw| {
            let name = sw.file.strip_prefix("/dev/")?;
            let l = f.loops.iter().find(|l| s(l, "name") == Some(name))?;
            Some(
                Obj::new()
                    .set("device", name)
                    .set("file", s(l, "backing_file"))
                    .set("size_bytes", sw.size_kib * 1024)
                    .build(),
            )
        })
        .collect();
    let slots_json: Vec<Value> = slots
        .iter()
        .enumerate()
        .map(|(k, sl)| {
            Obj::new()
                .set("version", sl.version.clone())
                .set("empty", sl.version.is_none())
                .set("usr", part_json(sl.usr))
                .set("verity", part_json(sl.verity))
                .set("roothash", slot_hash(sl))
                .set("booted", booted_idx == Some(k))
                .build()
        })
        .collect();
    let json = Obj::new()
        .set("layout", refusals.is_empty().then_some("gnomeos-usr-ab"))
        .set("booted_version", booted)
        .set("usrhash", usrhash.clone())
        .set(
            "usr",
            Obj::new()
                .set("device", usr_dev.clone())
                .set("fstype", usr_mount.map(|m| m.fstype.as_str()))
                .set("dm_uuid", dm_uuid)
                .set("verity", verity)
                .set("slaves", slaves.clone()),
        )
        .set("slots", slots_json)
        .set("ukis", uki_json)
        .set("pending", pending)
        .set(
            "root",
            Obj::new()
                .set("device", root.and_then(|p| s(p, "name")))
                .set("partuuid", root.and_then(|p| s(p, "uuid")))
                .set("encrypted", encrypted)
                .set("luks_tokens", tokens)
                .set("restored_marker_present", sys.is_file("/etc/machine-id")),
        )
        .set(
            "esp",
            esp.as_ref().map(|(d, m)| {
                Obj::new()
                    .set("device", d.as_str())
                    .set("mounted_at", m.as_str())
                    .set("automount", automount)
                    .set("fstab", sys.exists("/etc/fstab"))
                    .set("shim", shim.clone())
                    .set("systemd_boot", on_esp(SYSTEMD_BOOT))
                    .build()
            }),
        )
        .set("swap_files", swap_files)
        .set("refusals", refusals.clone())
        .build();
    Some(GnomeOs {
        json,
        refusals,
        warnings,
        luks,
        shim,
    })
}

/// The note on the root's backup source: the physical btrfs root, never
/// the merged view.
pub(crate) const ROOT_NOTE: &str = "GNOME OS: / is the btrfs top level as it is on disk (a non-recursive bind): /etc there is the upper of the confext overlay at /etc, its whiteouts and opaque directories included, never the merged view; /usr is the booted slot, taken raw with the other slot (docs/design/gnome-os.md, \"One tree convention\")";
