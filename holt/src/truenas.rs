//! `TrueNAS` Community Edition 25.10 (docs/design/truenas.md): how to tell a
//! system is one, and what the dump records of its boot environments and
//! ESPs (boot.truenas).
//!
//! To os-release `TrueNAS` is Debian 12.  Its own marks are the
//! middleware's config database and `TrueNAS`'s GRUB helper; the product
//! version is /etc/version.  Every install or update is a boot environment
//! (BE) `boot-pool/ROOT/VERSION` (`crate::zfs_be`'s `TrueNAS` rule): a
//! legacy, read-only root with 15 child datasets.  The bootfs one is booted.
//!
//! Each boot-pool disk has an ESP (partition 2, type EF00) that isn't
//! mounted: `truenas_install` mounts it only to run grub-install.  So dump
//! reads each one through a private read-only mount, as it does Proxmox's
//! (`crate::boot`).

use crate::json::{Obj, Value};
use crate::sys::{RUN_DIR, RoMountWords, Sys, safe_name};
use crate::zfs_be::{BootEnv, Rule, TRUENAS_POOL, ro_options};

/// The middleware's config database and `TrueNAS`'s GRUB helper: a `TrueNAS`
/// system has both.
pub(crate) const MARKS: [&str; 2] = ["/data/freenas-v1.db", "/usr/local/bin/truenas-grub.py"];
/// The file with the booted BE's product version (`25.10.8`).
pub(crate) const VERSION: &str = "/etc/version";
/// The user property of a BE's root that names its kernel, for its GRUB entry.
pub(crate) const KERNEL_PROP: &str = "truenas:kernel_version";
/// The user property of a BE's root that says whether the user keeps it
/// (`True` or `False`).
pub(crate) const KEEP_PROP: &str = "zectl:keep";

/// Whether the running system is `TrueNAS`.
pub(crate) fn detect(sys: &Sys) -> bool {
    MARKS.iter().all(|mark| sys.exists(mark))
}

/// os.product: "`TrueNAS` 25.10.8".
pub(crate) fn product(sys: &Sys) -> Option<String> {
    version_in(sys, VERSION).map(|version| format!("TrueNAS {version}"))
}

/// The version in FILE, an /etc/version: its first line that isn't blank.
/// None when the file is missing or blank.
fn version_in(sys: &Sys, file: &str) -> Option<String> {
    let text = sys.read_trim(file)?;
    text.lines().next().map(|line| line.trim().to_string())
}

/// One ESP of a boot-pool disk: its partition, and what a read of it found
/// (`Value::Null` when it couldn't be read).  Its disk, volume ID and label
/// are in boot.truenas's esps list.
pub(crate) struct Esp {
    pub device: String,
    pub contents: Value,
}

/// boot.truenas, and its ESPs for boot.esps.
pub(crate) struct TrueNas {
    pub json: Value,
    pub esps: Vec<Esp>,
}

/// boot.truenas for a `TrueNAS` system.  BES are the boot environments that
/// `crate::zfs_be::list` found in TOOLS, the dump's record of the ZFS tools'
/// output.  ESPS are the ESPs of the boot-pool disks (device, disk, volume
/// ID, label), and `read_esp` gives a device's contents (`crate::boot`'s
/// private read-only mount).
pub(crate) fn read(
    sys: &Sys,
    tools: &Value,
    bes: &[BootEnv],
    esps: Vec<(String, String, Option<String>, Option<String>)>,
    read_esp: &dyn Fn(&str) -> Option<Value>,
) -> TrueNas {
    // autorewritten
    let bes: Vec<Value> = bes
        .iter()
        .filter(|be| be.rule == Rule::TrueNas)
        .map(|be| be_json(sys, tools, be))
        .collect();
    let mut esps_json = Vec::new();
    let mut esps_read = Vec::new();
    for (device, disk, uuid, label) in esps {
        let contents = read_esp(&device).unwrap_or(Value::Null);
        esps_json.push(
            Obj::new()
                .set("device", device.as_str())
                .set("disk", disk)
                .set("uuid", uuid)
                .set("label", label)
                .set("read", !contents.is_null())
                .build(),
        );
        esps_read.push(Esp { device, contents });
    }
    let json = Obj::new()
        .set("pool", TRUENAS_POOL)
        .set("version", version_in(sys, VERSION))
        .set("bes", bes)
        .set("esps", esps_json)
        .build();
    TrueNas {
        json,
        esps: esps_read,
    }
}

/// BE's entry in boot.truenas's bes list.
fn be_json(sys: &Sys, tools: &Value, be: &BootEnv) -> Value {
    // autorewritten
    // The mounted BE is the booted one.  Where the bootfs is another one,
    // `crate::zfs_be::backup_sources` warns and load refuses.
    let active = be.mounted;
    let version = if active {
        version_in(sys, VERSION)
    } else if be.locked {
        // Its key isn't loaded: nothing of it can be read.
        None
    } else {
        inactive_version(sys, be)
    };
    let clones: Vec<Value> = be
        .children
        .iter()
        .filter_map(|child| {
            let origin = child.origin.as_deref()?;
            let clone = Obj::new()
                .set("dataset", child.dataset.as_str())
                .set("origin", origin);
            Some(clone.build())
        })
        .collect();
    Obj::new()
        .set("name", be.name.as_str())
        .set("dataset", be.dataset.as_str())
        .set("version", version)
        .set("kernel", user_prop(tools, &be.dataset, KERNEL_PROP))
        .set("keep", user_prop(tools, &be.dataset, KEEP_PROP))
        .set("active", active)
        .set("bootfs", be.bootfs)
        .set("origin", be.origin.as_deref())
        .set("clones", clones)
        .set("locked", be.locked)
        .build()
}

/// The version of BE, which isn't mounted: its `etc` dataset is mounted
/// read-only in dump's run directory (`/run/bko-holt/truenas-be-NAME`), read,
/// and unmounted at once.  None without a word where BE has no such dataset,
/// dump isn't root, or BE's name isn't safe in a path; a mount that fails is
/// warned of.
fn inactive_version(sys: &Sys, be: &BootEnv) -> Option<String> {
    // autorewritten
    let etc_dataset = format!("{}/etc", be.dataset);
    let etc = be
        .children
        .iter()
        .find(|child| child.mountpoint == "/etc" || child.dataset == etc_dataset)?;
    if !sys.privileged || !safe_name(&be.name, b"-_.+") {
        return None;
    }
    let (name, dataset) = (&be.name, &etc.dataset);
    let at = format!("{RUN_DIR}/truenas-be-{name}");
    let words = RoMountWords {
        cant_make: format!(
            "TrueNAS: can't make {at} to read boot environment {name}'s /etc/version"
        ),
        mount_failed: format!(
            "TrueNAS: a read-only mount of {dataset} at {at} failed, so boot.truenas doesn't say boot environment {name}'s version"
        ),
        still_mounted: format!(
            "TrueNAS: {dataset} is still mounted read-only at {at}; `umount {at}` when this dump is done"
        ),
    };
    let options = ro_options(etc.legacy());
    sys.with_ro_mount("zfs", &options, dataset, &at, &words, |at| {
        version_in(sys, &format!("{at}/version"))
    })
    .flatten()
}

/// The user property PROP set on DATASET itself, from the dump's
/// tools.datasets.
fn user_prop<'a>(tools: &'a Value, dataset: &str, prop: &str) -> Option<&'a str> {
    tools
        .get_arr("datasets")?
        .iter()
        .find(|d| d.get_str("name") == Some(dataset))?
        .str_at(&["properties", prop, "value"])
}

/// BOOT, the dump's boot section, with boot.truenas (T's) at its end; as it
/// is where the system isn't `TrueNAS`.
pub(crate) fn add_to_boot(mut boot: Value, t: Option<&TrueNas>) -> Value {
    if let (Value::Obj(section), Some(t)) = (&mut boot, t) {
        section.push(("truenas".into(), t.json.clone()));
    }
    boot
}
