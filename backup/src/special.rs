//! The systems refused in v1 (`docs/design/bko-backup.md`, "Distro special
//! cases", "Refused in v1"): each needs bs1-backup's logic for it ported, a
//! later step, and until then a backup of it could restore wrong.  Told by
//! the dump's own sections where it has one, else by the running system.
//! Each refusal is exit 3, named.

use crate::exit::{Exit, Stop};
use bko_holt::json::Value;

/// What the running system shows that the dump doesn't.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Live {
    /// `/run/ostree-booted` is there.
    pub ostree_booted: bool,
    /// `/etc/kernel/proxmox-boot-uuids` is there.
    pub proxmox_boot_uuids: bool,
    /// `systemd-detect-virt --container`'s answer, or `/run/.containerenv`
    /// (`podman`) and `/.dockerenv` (`docker`); None outside one.
    pub container: Option<String>,
}

fn present(layout: &Value, path: &[&str]) -> bool {
    layout
        .at(path)
        .is_some_and(|v| !matches!(v, Value::Null | Value::Bool(false)))
}

/// Every device of the layout with KEY set (`raw_volume`,
/// `raw_partition`), by name.
fn devices_with(layout: &Value, key: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut look = |d: &Value| {
        if present(d, &[key]) {
            out.extend(d.get_str("name").map(str::to_string));
        }
    };
    for disk in layout.arr_at(&["storage", "disks"]) {
        look(disk);
        disk.arr_at(&["partitions"]).iter().for_each(&mut look);
    }
    for k in ["md_arrays", "dm_devices", "loop_devices", "other_devices"] {
        layout.arr_at(&["storage", k]).iter().for_each(&mut look);
    }
    out
}

/// The first reason the system is refused, as (code, system, why).
pub fn refused(layout: &Value, live: &Live) -> Option<(&'static str, String, &'static str)> {
    let id = layout.str_at(&["os", "id"]).unwrap_or("");
    let deepin = present(layout, &["boot", "deepin"]);
    if let Some(c) = &live.container {
        return Some(("container", format!("a container ({c})"), "not a machine"));
    }
    // DECISION(unusual-systems-refused): containers, ostree, SteamOS, deepin's immutable system and
    // the like are refused at setup. Alternative: back up their files, with a warning.
    // User, 2026-12-14.
    let named: Option<(&'static str, &str, &'static str)> = if deepin {
        Some((
            "deepin",
            "deepin 25 immutable",
            "its layers and cleanup job, and an ostree fsck, aren't ported yet",
        ))
    } else if present(layout, &["boot", "ostree"]) || live.ostree_booted {
        Some((
            "ostree",
            "an ostree system (Fedora Atomic, Bazzite, ...)",
            "its deployments, staged ones too, and the /boot/loader checks aren't ported yet",
        ))
    } else if present(layout, &["boot", "abroot"]) {
        Some((
            "abroot",
            "ABRoot (Vanilla OS)",
            "the other root, the init LV and the pending upgrade checks aren't ported yet",
        ))
    } else if present(layout, &["boot", "steamos"]) || id == "steamos" {
        Some((
            "steamos",
            "SteamOS 3",
            "the other slot, atomupd's and rauc's state aren't ported yet",
        ))
    } else if present(layout, &["boot", "sysupdate"]) {
        Some((
            "sysupdate",
            "a systemd-sysupdate system (GNOME OS)",
            "its raw /usr slots and verity partitions aren't ported yet",
        ))
    } else if present(layout, &["boot", "puppy"])
        || present(layout, &["boot", "easyos"])
        || id == "puppy"
        || id == "easyos"
    {
        Some((
            "puppy",
            "Puppy or EasyOS",
            "its save layer, and /run on disk, aren't ported yet",
        ))
    } else if present(layout, &["boot", "proxmox_boot"]) || live.proxmox_boot_uuids {
        Some((
            "proxmox_boot",
            "Proxmox with proxmox-boot-tool",
            "its ESPs' checks and pmxcfs's config.db aren't ported yet",
        ))
    } else if present(layout, &["boot", "truenas"]) {
        Some((
            "truenas",
            "TrueNAS",
            "its middleware database and ESP checks aren't ported yet",
        ))
    } else if present(layout, &["boot", "snapcore"]) || id == "ubuntu-core" {
        Some((
            "snapcore",
            "Ubuntu Core",
            "there is no classic install path for the bundle",
        ))
    } else if id == "nixos" {
        Some((
            "nixos",
            "NixOS",
            "its /etc/systemd/system comes from the store and /usr/local/sbin isn't on PATH: it needs a NixOS module",
        ))
    } else if id == "guix" {
        Some((
            "guix",
            "Guix System",
            "it has Shepherd and mcron, no systemd units or /etc/cron.d: it needs a Guix service",
        ))
    } else {
        None
    };
    if let Some((code, what, why)) = named {
        return Some((code, what.to_string(), why));
    }
    let raw: Vec<String> = devices_with(layout, "raw_volume")
        .into_iter()
        .chain(devices_with(layout, "raw_partition"))
        .collect();
    if !raw.is_empty() {
        let what = if id == "qubes" {
            format!("Qubes OS ({} raw volumes, its qubes' disks)", raw.len())
        } else {
            format!("a system with raw volumes ({})", raw.join(", "))
        };
        return Some((
            "raw_volume",
            what,
            "streaming and merging them isn't ported yet",
        ));
    }
    None
}

/// Refused, exit 3, when the system is one of v1's refused ones.
///
/// # Errors
///
/// It is.
pub fn check(layout: &Value, live: &Live) -> Result<(), Stop> {
    match refused(layout, live) {
        None => Ok(()),
        Some((code, what, why)) => Err(Stop::new(
            Exit::Refused,
            code,
            format!("{what} isn't backed up by this bko-backup: {why}"),
        )),
    }
}

/// The running system's side, read now (Linux).
#[cfg(target_os = "linux")]
pub fn live() -> Live {
    use std::path::Path;
    let detect = crate::tool::system(
        "systemd-detect-virt",
        &["--container"],
        std::time::Duration::from_secs(20),
    )
    .ok()
    .filter(crate::tool::Out::ok)
    .map(|o| o.stdout.trim().to_string())
    .filter(|s| !s.is_empty() && s != "none");
    let container = detect.or_else(|| {
        if Path::new("/run/.containerenv").exists() {
            Some("podman".to_string())
        } else if Path::new("/.dockerenv").exists() {
            Some("docker".to_string())
        } else {
            None
        }
    });
    Live {
        ostree_booted: Path::new("/run/ostree-booted").exists(),
        proxmox_boot_uuids: Path::new("/etc/kernel/proxmox-boot-uuids").exists(),
        container,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn corpus(name: &str) -> Value {
        let p = format!(
            "{}/../holt/tests/corpus/{name}/src.json",
            env!("CARGO_MANIFEST_DIR")
        );
        bko_holt::json::parse(&std::fs::read_to_string(&p).unwrap()).unwrap()
    }

    #[test]
    fn corpus_systems() {
        let none = Live::default();
        for (name, code) in [
            ("vanilla3", Some("abroot")),
            ("steamos3", Some("steamos")),
            ("deepin25", Some("deepin")),
            ("truenas25", Some("truenas")),
            ("uc24", Some("snapcore")),
            ("nixos2605", Some("nixos")),
            ("guix15", Some("guix")),
            ("kinoite44", Some("ostree")),
            ("gnomeos51", Some("sysupdate")),
            ("proxmox9", Some("proxmox_boot")),
            ("qubes43", Some("raw_volume")),
            ("debian13", None),
            ("void-zbm-enc", None),
            ("solus49", None),
            ("ubuntu26-zfs", None),
            ("fedora44-raid", None),
        ] {
            let got = refused(&corpus(name), &none).map(|r| r.0);
            assert_eq!(got, code, "{name}");
        }
        let s = check(&corpus("guix15"), &none).unwrap_err();
        assert_eq!((s.exit, s.code), (Exit::Refused, "guix"));
        assert!(
            s.text
                .starts_with("Guix System isn't backed up by this bko-backup: "),
            "{}",
            s.text
        );
    }

    #[test]
    fn live_signs() {
        let l = corpus("debian13");
        let ostree = Live {
            ostree_booted: true,
            ..Live::default()
        };
        assert_eq!(refused(&l, &ostree).map(|r| r.0), Some("ostree"));
        // deepin has /run/ostree-booted too: refused as deepin.
        assert_eq!(
            refused(&corpus("deepin25"), &ostree).map(|r| r.0),
            Some("deepin")
        );
        let pve = Live {
            proxmox_boot_uuids: true,
            ..Live::default()
        };
        assert_eq!(refused(&l, &pve).map(|r| r.0), Some("proxmox_boot"));
        let c = Live {
            container: Some("lxc".into()),
            ..Live::default()
        };
        let r = refused(&l, &c).unwrap();
        assert_eq!((r.0, r.1.as_str()), ("container", "a container (lxc)"));
    }

    #[test]
    fn raw_volumes() {
        let l = bko_holt::json::parse(
            r#"{"os": {"id": "fedora"}, "storage": {"disks": [{"name": "vda", "partitions": [{"name": "vda3", "raw_partition": null}]}],
                "dm_devices": [{"name": "dm-4", "raw_volume": {"why": "x"}}]}}"#,
        )
        .unwrap();
        let r = refused(&l, &Live::default()).unwrap();
        assert_eq!(
            (r.0, r.1.as_str()),
            ("raw_volume", "a system with raw volumes (dm-4)")
        );
        // Qubes OS by its name: its 23 dm-N say nothing to its user.
        assert_eq!(
            check(&corpus("qubes43"), &Live::default())
                .unwrap_err()
                .text,
            "Qubes OS (23 raw volumes, its qubes' disks) isn't backed up by this bko-backup: streaming and merging them isn't ported yet"
        );
    }
}
