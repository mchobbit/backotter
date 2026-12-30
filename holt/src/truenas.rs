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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;
    use crate::zfs_be::BeDataset;

    const AT: &str = "/run/bko-holt/truenas-be-old";
    const MOUNT: &str = "mount -t zfs -o ro,zfsutil,nodev,nosuid,noexec boot-pool/ROOT/old/etc /run/bko-holt/truenas-be-old";
    const UMOUNT: &str = "umount /run/bko-holt/truenas-be-old";

    fn dataset(name: &str, mountpoint: &str, origin: Option<&str>) -> BeDataset {
        BeDataset {
            dataset: format!("boot-pool/ROOT/{name}"),
            mountpoint: mountpoint.into(),
            origin: origin.map(str::to_string),
            path: None,
        }
    }

    /// An inactive BE with an `etc` dataset.
    fn be(name: &str) -> BootEnv {
        // autorewritten
        BootEnv {
            pool: "boot-pool".into(),
            name: name.into(),
            dataset: format!("boot-pool/ROOT/{name}"),
            mountpoint: "legacy".into(),
            origin: None,
            bootfs: false,
            mounted: false,
            rule: Rule::TrueNas,
            locked: false,
            busy: None,
            path: format!("/run/bko-be/{name}"),
            children: vec![
                dataset(&format!("{name}/usr"), "/usr", None),
                dataset(&format!("{name}/etc"), "/etc", None),
            ],
        }
    }

    /// The one BE's version that boot.truenas has, the commands run for it,
    /// and the warnings.
    fn version_of(
        be: BootEnv,
        t: &Tree,
        runner: FakeRunner,
        root: bool,
    ) -> (Option<String>, Vec<String>, Vec<String>) {
        // autorewritten
        let calls = runner.calls.clone();
        let sys = Sys::new(t.root(), Box::new(runner), root);
        let tn = read(&sys, &Value::Null, &[be], vec![], &|_| None);
        let version = tn.json.str_at(&["bes", "0", "version"]);
        let calls = calls.borrow().clone();
        (version.map(str::to_string), calls, sys.warnings())
    }

    /// A runner whose mount of `old`'s etc shows a version file with TEXT.
    fn mounts(t: &Tree, text: &'static str) -> FakeRunner {
        // autorewritten
        let file = t.p(&format!("{AT}/version"));
        let mut runner = FakeRunner::default().with(MOUNT, "").with(UMOUNT, "");
        runner.act = Some(std::rc::Rc::new(move |cmd, _| {
            if cmd.starts_with("mount ") {
                std::fs::write(&file, text).unwrap();
            } else {
                std::fs::remove_file(&file).unwrap();
            }
        }));
        runner
    }

    /// A mark counts by its name alone: here each is a link to nothing.
    #[test]
    fn truenas_has_both_marks() {
        // autorewritten
        for (marks, want) in [
            (&[][..], false),
            (&MARKS[..1], false),
            (&MARKS[1..], false),
            (&MARKS[..], true),
        ] {
            let t = Tree::new("truenas-marks");
            for mark in marks {
                t.symlink(mark, "/gone");
            }
            let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
            assert_eq!(detect(&sys), want, "{marks:?}");
        }
    }

    #[test]
    fn the_product_is_the_version_files_first_line() {
        // autorewritten
        let t = Tree::new("truenas-product");
        let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        assert_eq!(product(&sys), None);
        for (text, want) in [
            ("25.10.8", Some("TrueNAS 25.10.8")),
            ("\n 25.10.8 \r\nbuilt today\n", Some("TrueNAS 25.10.8")),
            (" \n\n", None),
        ] {
            t.file("/etc/version", text);
            assert_eq!(product(&sys).as_deref(), want, "{text:?}");
        }
    }

    /// Every key in its order, and each look in its turn: the booted BE's
    /// version, an inactive one's, the ESPs, then the system's version again.
    #[test]
    fn the_whole_record() {
        // autorewritten
        let t = Tree::new("truenas-record");
        t.file(VERSION, "25.10.8\n");
        let tools = parse(
            r#"{"datasets": [
                {"name": "boot-pool/ROOT", "properties": {"zectl:keep": {"value": "the parent's"}}},
                {"name": "boot-pool/ROOT/new", "properties": {
                    "truenas:kernel_version": {"value": "6.12"}, "zectl:keep": {"value": "True"}}},
                {"name": "boot-pool/ROOT/new", "properties": {"zectl:keep": {"value": "a second one's"}}},
                {"name": "boot-pool/ROOT/old", "properties": {"truenas:kernel_version": {"value": 6}}}]}"#,
        )
        .unwrap();
        let mut booted = be("new");
        booted.mounted = true;
        booted.origin = Some("boot-pool/ROOT/old@update".into());
        booted.children.push(dataset(
            "new/data",
            "/data",
            Some("boot-pool/ROOT/old/data@update"),
        ));
        // An update awaiting its reboot, say: the booted BE isn't the bootfs.
        let mut old = be("old");
        old.bootfs = true;
        let mut void = be("void");
        void.rule = Rule::ZfsBootMenu;
        let runner = mounts(&t, "25.10.7\n");
        let calls = runner.calls.clone();
        let sys = Sys::new(t.root(), Box::new(runner), true);
        let esp = |device: &str, label: Option<&str>| {
            (
                device.to_string(),
                format!("disk of {device}"),
                label.map(|_| "7E57-0001".to_string()),
                label.map(str::to_string),
            )
        };
        let read_esp = |device: &str| {
            calls.borrow_mut().push(format!("read {device}"));
            t.file(VERSION, format!("after {device}\n"));
            match device {
                "sda2" => Some(Value::from("its files")),
                "sdb2" => None,
                _ => Some(Value::Null),
            }
        };
        let esps = vec![
            esp("sda2", Some("EFI")),
            esp("sdb2", None),
            esp("sdc2", None),
        ];
        let tn = read(&sys, &tools, &[booted, void, old], esps, &read_esp);
        let want = parse(
            r#"{"pool": "boot-pool", "version": "after sdc2", "bes": [
                {"name": "new", "dataset": "boot-pool/ROOT/new", "version": "25.10.8", "kernel": "6.12",
                 "keep": "True", "active": true, "bootfs": false, "origin": "boot-pool/ROOT/old@update",
                 "clones": [{"dataset": "boot-pool/ROOT/new/data", "origin": "boot-pool/ROOT/old/data@update"}],
                 "locked": false},
                {"name": "old", "dataset": "boot-pool/ROOT/old", "version": "25.10.7", "kernel": null,
                 "keep": null, "active": false, "bootfs": true, "origin": null, "clones": [], "locked": false}],
             "esps": [
                {"device": "sda2", "disk": "disk of sda2", "uuid": "7E57-0001", "label": "EFI", "read": true},
                {"device": "sdb2", "disk": "disk of sdb2", "uuid": null, "label": null, "read": false},
                {"device": "sdc2", "disk": "disk of sdc2", "uuid": null, "label": null, "read": false}]}"#,
        )
        .unwrap();
        assert_eq!(tn.json.compact(), want.compact());
        let got: Vec<(&str, &Value)> = tn
            .esps
            .iter()
            .map(|e| (e.device.as_str(), &e.contents))
            .collect();
        assert_eq!(
            got,
            [
                ("sda2", &Value::from("its files")),
                ("sdb2", &Value::Null),
                ("sdc2", &Value::Null)
            ]
        );
        assert_eq!(
            *calls.borrow(),
            [MOUNT, UMOUNT, "read sda2", "read sdb2", "read sdc2"]
        );
        assert!(!t.p(AT).exists());
        assert!(sys.warnings().is_empty(), "{:?}", sys.warnings());
    }

    /// No mount is tried, and nothing said, where it can't be or needn't be.
    #[test]
    fn a_version_not_looked_for() {
        // autorewritten
        let locked = BootEnv {
            locked: true,
            ..be("old")
        };
        let mut without_etc = be("old");
        without_etc.children.pop();
        for (what, be, root) in [
            ("locked", locked, true),
            ("no etc dataset", without_etc, true),
            ("not root", be("old"), false),
            ("a name with a space", be("my old"), true),
            ("a name with a slash", be("a/b"), true),
        ] {
            let t = Tree::new("truenas-not-looked");
            t.file(VERSION, "25.10.8\n");
            let got = version_of(be, &t, FakeRunner::default(), root);
            assert_eq!(got, (None, vec![], vec![]), "{what}");
            assert!(!t.p("/run").exists(), "{what}");
        }
        // The booted BE needs no mount: locked or not, by root or not.
        let t = Tree::new("truenas-booted");
        t.file(VERSION, "25.10.8\n");
        let booted = BootEnv {
            mounted: true,
            locked: true,
            ..be("a b")
        };
        let got = version_of(booted, &t, FakeRunner::default(), false);
        assert_eq!(got, (Some("25.10.8".into()), vec![], vec![]));
    }

    /// The etc dataset by its mountpoint or by its name, the first that is
    /// either; mount.zfs refuses `zfsutil` for a legacy one.
    #[test]
    fn the_etc_dataset_and_its_options() {
        // autorewritten
        let at = "/run/bko-holt/truenas-be-A-1_b.c+d";
        for (first, second, want) in [
            (
                ("conf", "/etc"),
                ("etc", "legacy"),
                "ro,zfsutil,nodev,nosuid,noexec boot-pool/ROOT/A-1_b.c+d/conf",
            ),
            (
                ("etc", "legacy"),
                ("conf", "/etc"),
                "ro,nodev,nosuid,noexec boot-pool/ROOT/A-1_b.c+d/etc",
            ),
        ] {
            let mut be = be("A-1_b.c+d");
            be.children = [("var/etc", "/var/etc"), first, second]
                .map(|(name, mountpoint)| dataset(&format!("A-1_b.c+d/{name}"), mountpoint, None))
                .to_vec();
            let (_, calls, _) =
                version_of(be, &Tree::new("truenas-etc"), FakeRunner::default(), true);
            assert_eq!(calls, [format!("mount -t zfs -o {want} {at}")]);
        }
    }

    #[test]
    fn a_mount_that_fails_is_said() {
        // autorewritten
        // The run directory can't be made: a file is in its place.
        let t = Tree::new("truenas-cant-make");
        t.file("/run/bko-holt", "");
        let (version, calls, warnings) = version_of(be("old"), &t, FakeRunner::default(), true);
        assert_eq!((version, calls.len(), warnings.len()), (None, 0, 1));
        let want =
            format!("TrueNAS: can't make {AT} to read boot environment old's /etc/version: ");
        assert!(warnings[0].starts_with(&want), "{warnings:?}");

        let t = Tree::new("truenas-mount-fails");
        let got = version_of(be("old"), &t, FakeRunner::default(), true);
        let want = format!(
            "TrueNAS: a read-only mount of boot-pool/ROOT/old/etc at {AT} failed, so boot.truenas doesn't say boot environment old's version"
        );
        assert_eq!(got, (None, vec![MOUNT.into()], vec![want]));
    }

    /// One that stays mounted was read all the same.
    #[test]
    fn an_unmount_that_fails_is_said() {
        // autorewritten
        let t = Tree::new("truenas-umount-fails");
        let mut runner = mounts(&t, " 25.10.7\nmore\n");
        runner.answers.remove(UMOUNT);
        // `mounts` takes the version file away at the umount.  This umount
        // fails, so the file must stay.
        runner.act = runner
            .act
            .map(|act| -> std::rc::Rc<dyn Fn(&str, &[(&str, &str)])> {
                std::rc::Rc::new(move |cmd, env| {
                    if cmd == MOUNT {
                        act(cmd, env)
                    }
                })
            });
        let (version, _, warnings) = version_of(be("old"), &t, runner, true);
        assert_eq!(version.as_deref(), Some("25.10.7"));
        let want = format!(
            "TrueNAS: boot-pool/ROOT/old/etc is still mounted read-only at {AT}; `umount {AT}` when this dump is done"
        );
        assert_eq!(warnings, [want]);
    }

    /// A blank version file is no version, and no warning.
    #[test]
    fn a_blank_version_is_none() {
        let t = Tree::new("truenas-blank");
        let (version, calls, warnings) = version_of(be("old"), &t, mounts(&t, " \n"), true);
        assert_eq!((version, calls.len(), warnings.len()), (None, 2, 0));
    }

    #[test]
    fn the_boot_section_gets_it_last() {
        // autorewritten
        let tn = TrueNas {
            json: Value::from("T"),
            esps: vec![],
        };
        let boot = parse(r#"{"loader": 1, "esps": []}"#).unwrap();
        let with = add_to_boot(boot.clone(), Some(&tn));
        assert_eq!(
            with.compact(),
            parse(r#"{"loader": 1, "esps": [], "truenas": "T"}"#)
                .unwrap()
                .compact()
        );
        assert_eq!(add_to_boot(boot.clone(), None), boot);
        assert_eq!(add_to_boot(Value::Null, Some(&tn)), Value::Null);
    }
}
