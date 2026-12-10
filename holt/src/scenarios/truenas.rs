use super::{LINUX, TN_CHILDREN, TN_KV, TN_UUID, arr, member, run, s, truenas};
use crate::json::Value;
use crate::load::RUN_DIR;

/// `TrueNAS`'s dump and plan: the source disks going to sda (sdb, sdc);
/// `extra`, more of load's arguments; `pool_names`, the mapping's renames.
fn truenas_plan(
    mirror: bool,
    extra: &[&str],
    pool_names: &[(&str, &str)],
) -> (Value, crate::load::commands::Built) {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let (t, runner) = truenas(mirror);
    let v = run(&t, true, runner);
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a = vec!["l.json".to_string()];
    a.extend(extra.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    let only = (!o.pools.is_empty()).then(|| l.only_pools(&o.pools));
    let l = only.map_or(l, |x| x.layout);
    let mut pairs: Vec<(String, String)> = vec![("vda".into(), "sda".into())];
    if mirror {
        pairs.push(("vdb".into(), "sdb".into()));
        if l.disk("vdc").is_some() {
            pairs.push(("vdc".into(), "sdc".into()));
        }
    }
    let m = Mapping {
        pairs,
        pool_names: pool_names
            .iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect(),
        ..Mapping::default()
    };
    (v, commands::build(&l, &o, &m))
}

/// `TrueNAS` 25.10, one UEFI disk, three BEs: the inactive BEs in
/// `backup_sources` with their read-only mounts, boot.truenas, the ESP read
/// though nothing mounts it, os.product; the plan makes every BE's
/// datasets writable, mounts each inactive BE under run/bko-be and takes
/// it away again, holds readonly=on until the boot stage's end, and
/// reinstalls GRUB both ways with one update-grub and no initramfs.
#[test]
fn truenas_guest() {
    use crate::load::{Stage, commands::Cmd};
    let (v, b) = truenas_plan(false, &[], &[]);
    assert_eq!(s(&v, &["os", "id"]), "debian");
    assert_eq!(s(&v, &["os", "version_id"]), "12");
    assert_eq!(s(&v, &["os", "product"]), "TrueNAS 25.10.8");
    for (p, ver) in [
        ("grub-pc", "2.06-13+deb12u1"),
        ("grub-efi-amd64-bin", "2.06-13+deb12u1"),
        ("middlewared", "25.10.8"),
        ("truenas", "25.10.8"),
    ] {
        assert_eq!(s(&v, &["boot", "packages", p]), ver, "{p}");
    }
    // The inactive BEs' sources: no `from`, their read-only mount.
    let src = arr(&v, &["storage", "backup_sources"]);
    let hinted: Vec<(&str, &str, &str)> = src
        .iter()
        .filter(|b| b.get("from").unwrap().is_null())
        .map(|b| {
            (
                s(b, &["path"]),
                s(b, &["mount", "device"]),
                s(b, &["mount", "options"]),
            )
        })
        .collect();
    assert_eq!(hinted.len(), 2 * 16, "{hinted:?}");
    assert!(
        hinted.contains(&(
            "/run/bko-be/25.10.6",
            "boot-pool/ROOT/25.10.6",
            "ro,nodev,nosuid,noexec"
        )),
        "{hinted:?}"
    );
    assert!(
        hinted.contains(&(
            "/run/bko-be/25.10.6/usr",
            "boot-pool/ROOT/25.10.6/usr",
            "ro,zfsutil,nodev,nosuid,noexec"
        )),
        "{hinted:?}"
    );
    assert!(
        hinted.contains(&(
            "/run/bko-be/25.10.7/var/local/ca-certificates",
            "boot-pool/ROOT/25.10.7/var/ca-certificates",
            "ro,zfsutil,nodev,nosuid,noexec"
        )),
        "{hinted:?}"
    );
    assert!(
        !hinted.iter().any(|h| h.0.contains("25.10.8")),
        "{hinted:?}"
    );
    let first = src
        .iter()
        .find(|b| s(b, &["path"]) == "/run/bko-be/25.10.6")
        .unwrap();
    assert_eq!(
        s(first, &["note"]),
        "ZFS boot environment 25.10.6 (not booted): a backup mounts it read-only here"
    );
    assert_eq!(s(first, &["fstype"]), "zfs");
    // The legacy datasets mounted on the source: sources at their paths.
    let netdata = format!("boot-pool/.system/netdata-{TN_UUID}");
    for (p, ds) in [
        ("/boot/grub", "boot-pool/grub"),
        ("/var/db/system", "boot-pool/.system"),
        ("/var/db/system/cores", "boot-pool/.system/cores"),
        ("/var/db/system/netdata", netdata.as_str()),
        ("/", "boot-pool/ROOT/25.10.8"),
        ("/usr", "boot-pool/ROOT/25.10.8/usr"),
    ] {
        assert!(
            src.iter()
                .any(|b| s(b, &["path"]) == p && s(b, &["source"]) == ds && s(b, &["from"]) == p),
            "{p}"
        );
    }
    // .system/cores, mounted twice: backed up once, at its first path.
    assert_eq!(
        src.iter()
            .filter(|b| s(b, &["source"]) == "boot-pool/.system/cores")
            .count(),
        1
    );
    assert!(
        !src.iter()
            .any(|b| s(b, &["path"]) == "/var/lib/systemd/coredump")
    );
    let cores = src
        .iter()
        .find(|b| s(b, &["path"]) == "/var/db/system/cores")
        .unwrap();
    assert_eq!(
        s(cores, &["note"]),
        "ZFS dataset boot-pool/.system/cores is also mounted at /var/lib/systemd/coredump: backed up here only, once"
    );
    // boot.truenas: every BE, its version (read from its own etc), kernel,
    // keep and clones.
    let tn = v.at(&["boot", "truenas"]).unwrap();
    let bes = arr(tn, &["bes"]);
    let got: Vec<(&str, &str, &str, bool)> = bes
        .iter()
        .map(|b| {
            (
                s(b, &["name"]),
                s(b, &["version"]),
                s(b, &["keep"]),
                b.get("active").unwrap().as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        got,
        vec![
            ("25.10.6", "25.10.6", "True", false),
            ("25.10.7", "25.10.7", "False", false),
            ("25.10.8", "25.10.8", "False", true)
        ]
    );
    assert!(bes.iter().all(|b| s(b, &["kernel"]) == TN_KV));
    assert_eq!(arr(&bes[2], &["clones"]).len(), 5);
    assert_eq!(
        s(&bes[2], &["clones", "1", "origin"]),
        "boot-pool/ROOT/25.10.7/data@install-2026-09-02"
    );
    assert_eq!(s(tn, &["esps", "0", "device"]), "vda2");
    assert_eq!(s(tn, &["esps", "0", "label"]), "EFI");
    // The ESP in boot.esps, mounted nowhere, with its files.
    let esps = arr(&v, &["boot", "esps"]);
    assert_eq!(esps.len(), 1);
    assert_eq!(s(&esps[0], &["device"]), "vda2");
    assert!(esps[0].get("mounted_at").unwrap().is_null());
    let files: Vec<&str> = arr(&esps[0], &["contents", "files"])
        .iter()
        .map(|f| s(f, &["path"]))
        .collect();
    assert!(
        files.contains(&"EFI/debian/grubx64.efi") && files.contains(&"EFI/boot/bootx64.efi"),
        "{files:?}"
    );
    let w: Vec<&str> = arr(&v, &["warnings"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(w.is_empty(), "{w:?}");

    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let text = |st: Stage| -> String { b.stage(st).iter().map(Cmd::shell).collect() };
    // readonly=on nowhere before the boot stage; there, once for each of
    // the 4 read-only datasets of each BE, after everything else.
    for st in [
        Stage::Partition,
        Stage::Assemble,
        Stage::Format,
        Stage::Mount,
        Stage::Restore,
    ] {
        assert!(!text(st).contains("readonly=on"), "{st:?}: {}", text(st));
    }
    let fmt = text(Stage::Format);
    assert!(
        !fmt.contains(" -t ") || !fmt.contains("zpool create -f -d -o cachefile=none -t"),
        "{fmt}"
    );
    let asm = text(Stage::Assemble);
    assert!(
        asm.lines().any(|l| l.starts_with("zpool create ")
            && l.contains("-o compatibility=grub2")
            && l.contains(" boot-pool /dev/sda3")
            && !l.contains(" -t ")),
        "{asm}"
    );
    for be in ["25.10.6", "25.10.7", "25.10.8"] {
        assert!(
            fmt.lines().any(|l| l.starts_with("zfs create -u ")
                && l.ends_with(&format!(" boot-pool/ROOT/{be}"))
                && l.contains("truenas:kernel_version=")
                && l.contains("zectl:keep=")),
            "{be}: {fmt}"
        );
        for (c, _) in TN_CHILDREN {
            assert!(
                fmt.lines().any(|l| l.starts_with("zfs create -u ")
                    && l.ends_with(&format!(" boot-pool/ROOT/{be}/{c}"))),
                "{be}/{c}: {fmt}"
            );
        }
    }
    assert!(
        fmt.contains("zpool set bootfs=boot-pool/ROOT/25.10.8 boot-pool\n"),
        "{fmt}"
    );
    assert!(
        fmt.lines().any(|l| l.starts_with("mkfs.fat ")
            && l.contains("-i 7E570001")
            && l.contains("-n EFI")
            && l.ends_with("/dev/sda2")),
        "{fmt}"
    );
    let bt = text(Stage::Boot);
    let ro: Vec<&str> = bt
        .lines()
        .filter(|l| l.starts_with("zfs set readonly=on "))
        .collect();
    assert_eq!(ro.len(), 3 * 4, "{bt}");
    assert!(
        ro.contains(&"zfs set readonly=on boot-pool/ROOT/25.10.6")
            && ro.contains(&"zfs set readonly=on boot-pool/ROOT/25.10.8/usr"),
        "{ro:?}"
    );
    let last_ro = bt.rfind("zfs set readonly=on").unwrap();
    assert!(
        bt[last_ro..].lines().count() == 1,
        "readonly=on comes last: {bt}"
    );
    assert!(
        bt.find("zfs set readonly=on").unwrap() > bt.find("update-grub").unwrap()
            && bt.find("zfs set readonly=on").unwrap() > bt.find("efibootmgr").unwrap(),
        "{bt}"
    );
    // Mounts: the booted BE at /, its children by zfs mount, the legacy
    // datasets by mount, each inactive BE at run/bko-be.
    let mt = text(Stage::Mount);
    assert!(
        mt.contains("mount -t zfs boot-pool/ROOT/25.10.8 /mnt/bko-target\n"),
        "{mt}"
    );
    assert!(
        mt.contains("zfs mount boot-pool/ROOT/25.10.8/usr\n"),
        "{mt}"
    );
    assert!(
        mt.contains("mount -t zfs boot-pool/grub /mnt/bko-target/boot/grub\n")
            && mt.contains("mount -t zfs boot-pool/.system /mnt/bko-target/var/db/system\n")
            && mt.contains(
                "mount -t zfs boot-pool/.system/cores /mnt/bko-target/var/db/system/cores\n"
            ),
        "{mt}"
    );
    assert!(
        mt.contains(&format!(
            "mount -t zfs {netdata} /mnt/bko-target/var/db/system/netdata\n"
        )),
        "{mt}"
    );
    assert_eq!(mt.matches("boot-pool/grub /mnt").count(), 1, "{mt}");
    assert_eq!(
        mt.matches("mount -t zfs boot-pool/.system/cores ").count(),
        1,
        "{mt}"
    );
    assert!(!mt.contains("coredump"), "{mt}");
    assert!(b.notes.iter().any(|n| n == "ZFS dataset boot-pool/.system/cores was also mounted at /var/lib/systemd/coredump on the source: mounted at /var/db/system/cores only here (its files are restored once; the restored system mounts it again)"), "{:?}", b.notes);
    assert!(
        !b.notes.iter().any(|n| n.contains("/boot/grub")),
        "{:?}",
        b.notes
    );
    for be in ["25.10.6", "25.10.7"] {
        let root = mt
            .find(&format!(
                "mount -t zfs boot-pool/ROOT/{be} /mnt/bko-target/run/bko-be/{be}\n"
            ))
            .expect(&mt);
        let usr = mt.find(&format!("mount -t zfs -o zfsutil boot-pool/ROOT/{be}/usr /mnt/bko-target/run/bko-be/{be}/usr\n")).expect(&mt);
        let ca = mt.find(&format!("mount -t zfs -o zfsutil boot-pool/ROOT/{be}/var/ca-certificates /mnt/bko-target/run/bko-be/{be}/var/local/ca-certificates\n")).expect(&mt);
        assert!(
            mt.find(&format!("mkdir -p /mnt/bko-target/run/bko-be/{be}\n"))
                .unwrap()
                < root
                && root < usr
                && usr < ca,
            "{mt}"
        );
        assert!(
            !mt.contains(&format!("zfs mount boot-pool/ROOT/{be}")),
            "{mt}"
        );
        // Unmounted at the boot stage's start, deepest first, then rmdir.
        let u_ca = bt
            .find(&format!(
                "umount /mnt/bko-target/run/bko-be/{be}/var/local/ca-certificates'\n"
            ))
            .expect(&bt);
        let u_root = bt
            .find(&format!("umount /mnt/bko-target/run/bko-be/{be}'\n"))
            .expect(&bt);
        let rm = bt
            .find(&format!("rmdir /mnt/bko-target/run/bko-be/{be}; }}"))
            .expect(&bt);
        assert!(u_ca < u_root && u_root < rm, "{bt}");
    }
    // In one script, the restored /run's times kept (stick-stacks.md N3).
    let rm_all = bt
        .find("{ [ ! -d /mnt/bko-target/run/bko-be ] || rmdir /mnt/bko-target/run/bko-be; }; s=$?; [ -z \"$r\" ] || { touch -c -r \"$r\" /mnt/bko-target/run; rm -f \"$r\"; }; exit $s'\n")
        .expect(&bt);
    assert!(
        rm_all
            < bt.find("mount --rbind --make-rslave /run /mnt/bko-target/run")
                .unwrap(),
        "{bt}"
    );
    assert!(!bt.contains("rm -rf /mnt/bko-target/run"), "{bt}");
    // The truenas arm: no initramfs, i386-pc on the disk, x86_64-efi on
    // its ESP with the fallback copy, one update-grub, the NVRAM entry.
    assert!(
        !bt.contains("update-initramfs") && !bt.contains("truenas-initrd"),
        "{bt}"
    );
    assert_eq!(
        bt.matches("grub-install --target=i386-pc /dev/sda\n")
            .count(),
        1,
        "{bt}"
    );
    assert_eq!(bt.matches("grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=debian --recheck --no-floppy --no-nvram\n").count(), 1, "{bt}");
    let m = bt
        .find("mount -t vfat /dev/sda2 /mnt/bko-target/boot/efi\n")
        .expect(&bt);
    let cp = bt.find("cp /mnt/bko-target/boot/efi/EFI/debian/grubx64.efi /mnt/bko-target/boot/efi/EFI/boot/bootx64.efi\n").expect(&bt);
    let um = bt.find("umount /mnt/bko-target/boot/efi\n").expect(&bt);
    assert!(
        m < cp && cp < um && um < bt.find("update-grub").unwrap(),
        "{bt}"
    );
    assert_eq!(bt.matches("update-grub").count(), 1, "{bt}");
    assert!(bt.contains("efibootmgr --quiet --create --disk /dev/sda --part 2 --label TrueNAS-0 --loader '\\EFI\\debian\\grubx64.efi'\n"), "{bt}");
    assert!(b.notes.iter().any(|n| n == "TrueNAS: 3 boot environments restored (active 25.10.8); GRUB reinstalled on 1 disk and 1 ESP, its menu rebuilt"), "{:?}", b.notes);
    assert!(b.notes.iter().any(|n| n == "ZFS: 25.10.8's datasets audit, data, home, root, var/log were clones of 25.10.7's snapshots; they come back as full copies (no snapshot is remade)"), "{:?}", b.notes);
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("ZFS: 25.10.7's datasets audit, data")),
        "{:?}",
        b.notes
    );
    assert!(
        !b.notes.iter().any(|n| n.starts_with("ZFS: 25.10.6's")),
        "{:?}",
        b.notes
    );
    assert!(
        !text(Stage::Format).contains("@"),
        "no snapshot or clone is made"
    );
    assert!(text(Stage::Close).contains("zpool export boot-pool"));
    // --no-nvram: no entry.
    let (_, b) = truenas_plan(false, &["--no-nvram"], &[]);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        !bt.contains("efibootmgr") && bt.contains("--target=x86_64-efi"),
        "{bt}"
    );
}

/// What load refuses on `TrueNAS`: a release other than 25.10, and
/// boot-pool under another name here.
#[test]
fn truenas_refusals() {
    let (_, b) = truenas_plan(false, &[], &[("boot-pool", "boot-pool_bko")]);
    assert!(
        b.problems.iter().any(
            |p| p.starts_with("TrueNAS: boot-pool can't be renamed (its GRUB script names it)")
        ),
        "{:?}",
        b.problems
    );
    let (t, runner) = truenas(false);
    t.file("/etc/version", "24.10.2\n");
    let v = run(&t, true, runner);
    assert_eq!(s(&v, &["os", "product"]), "TrueNAS 24.10.2");
    let l = crate::load::layout::Layout::from_json(v).unwrap();
    let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let b = crate::load::commands::build(
        &l,
        &o,
        &crate::load::target::Mapping {
            pairs: vec![("vda".into(), "sda".into())],
            ..Default::default()
        },
    );
    assert_eq!(
        b.problems,
        vec![
            "TrueNAS: the source is TrueNAS 24.10.2; bko-holt load supports TrueNAS 25.10 only"
                .to_string()
        ]
    );
    // Without the middleware's marks it's plain Debian 12: no boot.truenas,
    // no product; its inactive BEs are still sources (crate::zfs_be).
    let (t, runner) = truenas(false);
    std::fs::remove_file(t.p("/data/freenas-v1.db")).unwrap();
    let v = run(&t, true, runner);
    assert!(v.at(&["boot", "truenas"]).is_none() && v.at(&["os", "product"]).is_none());
    assert!(
        arr(&v, &["storage", "backup_sources"])
            .iter()
            .any(|b| s(b, &["path"]) == "/run/bko-be/25.10.6")
    );
    // boot-pool/grub in fstab: mounted once, as the source had it, and
    // no note that it isn't on the layout's disks.
    let (t, runner) = truenas(false);
    t.file(
        "/etc/fstab",
        "boot-pool/grub	/boot/grub	zfs	relatime,defaults	0	0
",
    );
    let l = crate::load::layout::Layout::from_json(run(&t, true, runner)).unwrap();
    let b = crate::load::commands::build(
        &l,
        &o,
        &crate::load::target::Mapping {
            pairs: vec![("vda".into(), "sda".into())],
            ..Default::default()
        },
    );
    let mt: String = b
        .stage(crate::load::Stage::Mount)
        .iter()
        .map(crate::load::commands::Cmd::shell)
        .collect();
    assert_eq!(
        mt.matches("mount -t zfs boot-pool/grub /mnt/bko-target/boot/grub\n")
            .count(),
        1,
        "{mt}"
    );
    assert!(
        !b.notes.iter().any(|n| n.contains("/boot/grub")),
        "{:?}",
        b.notes
    );
}

/// `TrueNAS` on a BIOS boot mirror with the data pool tank on vdc: GRUB on
/// both disks both ways, no NVRAM; tank restored as any pool by default,
/// left alone with --pools boot-pool, and a --map of its disk refused.
#[test]
fn truenas_mirror_guest() {
    use crate::load::{Stage, commands::Cmd};
    let (v, b) = truenas_plan(true, &[], &[]);
    assert_eq!(s(&v, &["firmware", "mode"]), "bios");
    let bes = arr(&v, &["boot", "truenas", "bes"]);
    assert_eq!(bes.len(), 2);
    assert_eq!(arr(&v, &["boot", "esps"]).len(), 2);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let text = |b: &crate::load::commands::Built, st: Stage| -> String {
        b.stage(st).iter().map(Cmd::shell).collect()
    };
    let asm = text(&b, Stage::Assemble);
    assert!(
        asm.lines().any(|l| l.starts_with("zpool create ")
            && l.contains("boot-pool mirror /dev/sda3 /dev/sdb3")),
        "{asm}"
    );
    assert!(
        asm.lines()
            .any(|l| l.starts_with("zpool create ") && l.contains(" tank /dev/sdc1")),
        "{asm}"
    );
    let bt = text(&b, Stage::Boot);
    for d in ["sda", "sdb"] {
        assert_eq!(
            bt.matches(&format!("grub-install --target=i386-pc /dev/{d}\n"))
                .count(),
            1,
            "{bt}"
        );
        assert!(
            bt.contains(&format!(
                "mount -t vfat /dev/{d}2 /mnt/bko-target/boot/efi\n"
            )),
            "{bt}"
        );
    }
    assert_eq!(bt.matches("--target=x86_64-efi").count(), 2, "{bt}");
    assert_eq!(bt.matches("update-grub").count(), 1, "{bt}");
    assert!(
        !bt.contains("efibootmgr") && !bt.contains("update-initramfs"),
        "{bt}"
    );
    assert!(b.notes.iter().any(|n| n == "TrueNAS: 2 boot environments restored (active 25.10.8); GRUB reinstalled on 2 disks and 2 ESPs, its menu rebuilt"), "{:?}", b.notes);
    assert!(
        text(&b, Stage::Mount)
            .contains("mount -t zfs tank/.system /mnt/bko-target/var/db/system\n")
    );
    // --pools boot-pool: nothing touches vdc's target, tank isn't made,
    // its files aren't restored.
    let (_, b) = truenas_plan(true, &["--pools", "boot-pool", "--repo", "/r"], &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let all: String = b
        .stages
        .iter()
        .flat_map(|(_, c)| c.iter().map(Cmd::shell))
        .collect();
    assert!(!all.contains("sdc") && !all.contains("zpool create -f -d -o cachefile=none -o ashift=12 -o feature@async_destroy=enabled -R /mnt/bko-target tank"), "{all}");
    assert!(
        !all.lines()
            .any(|l| l.starts_with("zfs create") && l.contains(" tank")),
        "{all}"
    );
    assert!(!all.contains("mount -t zfs tank/.system"), "{all}");
    let rs = text(&b, Stage::Restore);
    assert!(
        rs.contains("!/mnt/tank/**\n")
            && rs.contains("!/var/db/system/**\n")
            && rs.contains(&format!("--glob-file {RUN_DIR}/restore.globs")),
        "{rs}"
    );
    let (tr, runner) = truenas(true);
    let l = crate::load::layout::Layout::from_json(run(&tr, true, runner)).unwrap();
    let only = l.only_pools(&["boot-pool".to_string()]);
    assert_eq!(only.disks, vec!["vdc".to_string()]);
    assert!(only.layout.disk("vdc").is_none() && only.problems.is_empty());
    assert_eq!(only.notes, vec!["--pools: pool tank on vdc left untouched (not partitioned, made or restored); its files under /mnt/tank, /mnt/tank/share, /var/db/system, /var/db/system/cores, /var/db/system/netdata aren't restored".to_string()]);
    assert_eq!(only.guids, vec![("tank".to_string(), "888".to_string())]);
    let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(
        &["l.json", "--pools", "boot-pool", "--map", "vdc=/dev/sdc"].map(String::from),
    ) else {
        unreachable!()
    };
    let sys = crate::load::target::System {
        disks: vec![],
        mounts: vec![],
        pools: vec![],
        pvs: vec![],
        devs: vec![],
        swaps: vec![],
    };
    let p = crate::load::target::left_out_pool_problems(
        &o,
        &only,
        &crate::load::target::Mapping::default(),
        &sys,
    );
    assert_eq!(
        p,
        vec![
            "--map vdc=/dev/sdc: vdc holds a pool --pools leaves untouched, so it has no target"
                .to_string()
        ]
    );
    // pool_left_out, about vdc; which pool isn't known here: null.
    assert_eq!(
        (
            p[0].code,
            p[0].str_field("disk"),
            p[0].field("pool").map(Value::is_null)
        ),
        (
            crate::load::codes::ProblemCode::PoolLeftOut,
            Some("vdc"),
            Some(true)
        )
    );
    // A name the layout hasn't.
    assert_eq!(
        l.only_pools(&["boot".to_string()]).problems[0],
        "--pools boot: the layout has no ZFS pool boot (it has boot-pool, tank)"
    );
}

/// --pools with more on a left-out disk than the pool (an ext4 /srv), a
/// left-out pool on no disk of the layout, one with no GUID.
#[test]
fn truenas_pools_refusals() {
    use crate::load::{Stage, commands::Cmd};
    let (t, runner) = truenas(true);
    let v = run(&t, true, runner);
    let keep = ["boot-pool".to_string()];
    // vdc2, ext4 at /srv, beside tank's vdc1.
    let mut w = v.clone();
    {
        let st = member(&mut w, "storage");
        let Value::Arr(disks) = member(st, "disks") else {
            unreachable!()
        };
        let vdc = disks
            .iter_mut()
            .find(|d| d.get("name").and_then(Value::as_str) == Some("vdc"))
            .unwrap();
        let Value::Arr(parts) = member(vdc, "partitions") else {
            unreachable!()
        };
        parts.push(crate::json::parse(&format!(r#"{{"name": "vdc2", "number": 2, "start_lba": 194560, "sectors": 1024, "type": "{LINUX}", "content": {{"type": "ext4", "uuid": "5e5e0000-0000-4000-8000-000000000099"}}}}"#)).unwrap());
        let Value::Arr(src) = member(st, "backup_sources") else {
            unreachable!()
        };
        src.push(crate::json::parse(r#"{"path": "/srv", "from": "/srv", "device": "vdc2", "fstype": "ext4", "source": "/dev/vdc2", "subvol": null}"#).unwrap());
    }
    let l = crate::load::layout::Layout::from_json(w).unwrap();
    let only = l.only_pools(&keep);
    assert!(only.problems.is_empty(), "{:?}", only.problems);
    assert!(only.notes.iter().any(|n| n == "--pools: the left-out disks also hold /srv (vdc2), which aren't made or restored either"), "{:?}", only.notes);
    let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(
        &["l.json", "--pools", "boot-pool", "--repo", "/r"].map(String::from),
    ) else {
        unreachable!()
    };
    let b = crate::load::commands::build(
        &only.layout,
        &o,
        &crate::load::target::Mapping {
            pairs: vec![("vda".into(), "sda".into()), ("vdb".into(), "sdb".into())],
            ..Default::default()
        },
    );
    let rs: String = b.stage(Stage::Restore).iter().map(Cmd::shell).collect();
    assert!(
        rs.contains("!/srv/**\n") && rs.contains("!/mnt/tank/**\n"),
        "{rs}"
    );
    assert!(
        !b.stage(Stage::Format)
            .iter()
            .map(Cmd::shell)
            .collect::<String>()
            .contains("5e5e0000")
    );
    // tank on no disk of the layout (its label unread).
    let mut w = v.clone();
    {
        let Value::Arr(disks) = member(member(&mut w, "storage"), "disks") else {
            unreachable!()
        };
        disks.retain(|d| d.get("name").and_then(Value::as_str) != Some("vdc"));
    }
    let only = crate::load::layout::Layout::from_json(w)
        .unwrap()
        .only_pools(&keep);
    assert!(only.problems.iter().any(|p| p.starts_with("--pools: pool tank is to be left untouched, but no disk of the layout holds a vdev of it")), "{:?}", only.problems);
    // tank with no GUID in the dump.
    let mut w = v.clone();
    {
        let Value::Arr(labels) = member(
            member(member(&mut w, "storage"), "zfs"),
            "pools_from_labels",
        ) else {
            unreachable!()
        };
        labels.retain(|p| p.get("name").and_then(Value::as_str) != Some("tank"));
    }
    let only = crate::load::layout::Layout::from_json(w)
        .unwrap()
        .only_pools(&keep);
    assert!(
        only.problems
            .iter()
            .any(|p| p.starts_with("--pools: pool tank has no GUID in the dump")),
        "{:?}",
        only.problems
    );
    assert!(only.guids.is_empty());
}

/// A `TrueNAS` bootfs that isn't the booted BE: dump warns, load refuses,
/// naming both; a boot-pool disk with no target is refused too.
#[test]
fn truenas_bootfs_and_targets() {
    let (t, runner) = truenas(false);
    let runner = runner.with(
        "zpool get -H -p -o property,value,source all boot-pool",
        "size\t31138512896\t-\nashift\t12\tlocal\ncachefile\tnone\tlocal\ncompatibility\tgrub2\tlocal\nbootfs\tboot-pool/ROOT/25.10.7\tlocal\nfeature@async_destroy\tenabled\tlocal\n",
    );
    let v = run(&t, true, runner);
    let w: Vec<&str> = arr(&v, &["warnings"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(w.iter().any(|x| x.starts_with("ZFS pool boot-pool: its bootfs is boot-pool/ROOT/25.10.7, but the booted boot environment is boot-pool/ROOT/25.10.8")), "{w:?}");
    assert!(
        !arr(&v, &["storage", "backup_sources"])
            .iter()
            .any(|b| s(b, &["path"]).starts_with("/run/bko-be/25.10.7"))
    );
    let l = crate::load::layout::Layout::from_json(v).unwrap();
    let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    let b = crate::load::commands::build(
        &l,
        &o,
        &crate::load::target::Mapping {
            pairs: vec![("vda".into(), "sda".into())],
            ..Default::default()
        },
    );
    assert!(b.problems.iter().any(|p| p.starts_with("ZFS: the pool's bootfs is boot-pool/ROOT/25.10.7, but the dump was made on boot environment boot-pool/ROOT/25.10.8")), "{:?}", b.problems);
    // The mirror with vdb unmapped.
    let (t, runner) = truenas(true);
    let l = crate::load::layout::Layout::from_json(run(&t, true, runner)).unwrap();
    let b = crate::load::commands::build(
        &l,
        &o,
        &crate::load::target::Mapping {
            pairs: vec![("vda".into(), "sda".into()), ("vdc".into(), "sdc".into())],
            ..Default::default()
        },
    );
    assert!(b.problems.iter().any(|p| p == "TrueNAS: vdb holds a boot-pool vdev but has no target, so GRUB can't be installed on it"), "{:?}", b.problems);
}
