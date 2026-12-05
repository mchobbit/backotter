use super::{GENINITRD_DEFAULT, arr, run, s, set_at, slackware_current};
use crate::json::Value;
use crate::sys::FakeRunner;
use crate::testutil::Tree;

/// A Slackware plan of `t`, its disk `from` going to `to`, with load's `args`.
fn slackware_plan_from(
    t: &Tree,
    from: &str,
    to: &str,
    args: &[&str],
) -> (Value, crate::load::commands::Built) {
    let v = run(t, true, FakeRunner::default());
    (v.clone(), slackware_plan_of(v, from, to, args))
}

/// A Slackware plan of the dump `v`, as `slackware_plan_from`'s.
fn slackware_plan_of(
    v: Value,
    from: &str,
    to: &str,
    args: &[&str],
) -> crate::load::commands::Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v).unwrap();
    let mut a = vec!["l.json".to_string()];
    a.extend(args.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![(from.into(), to.into())],
            ..Mapping::default()
        },
    )
}

/// `v`'s storage.KEY array with FROM replaced by TO in its JSON (once).
fn storage_edit(v: &mut Value, key: &str, from: &str, to: &str) {
    let text = v.at(&["storage", key]).unwrap().compact();
    assert_eq!(text.matches(from).count(), 1, "{from} in {text}");
    set_at(
        v,
        &["storage", key],
        crate::json::parse(&text.replace(from, to)).unwrap(),
    );
}

/// The -current Thinkpad read back: os-release's codename, the kernel by
/// its version with its flavor from vmlinuz-generic, geninitrd's image and
/// links, ELILO's copies of /boot's kernel and image.  load remakes the
/// image as geninitrd's setup.01.mkinitrd would (no mkinitrd.conf: the
/// command generator's command, run), copies it over both ESP copies,
/// installs nothing, and makes the NVRAM entries again (the source's
/// Slackware entry among them, so not a second one).
#[test]
fn slackware_current_thinkpad() {
    use crate::load::{Stage, commands::Cmd};
    let (v, b) = slackware_plan_from(&slackware_current(), "nvme0n1", "nvme0n1", &[]);
    assert_eq!(s(&v, &["os", "id"]), "slackware");
    assert_eq!(s(&v, &["os", "version_id"]), "16.0");
    assert_eq!(s(&v, &["os", "version_codename"]), "current");
    assert_eq!(s(&v, &["boot", "loader", "name"]), "elilo");
    let sl = v.at(&["boot", "slackware"]).unwrap();
    assert_eq!(s(sl, &["version"]), "Slackware 15.0+");
    assert_eq!(s(sl, &["init"]), "slackware-rc");
    assert_eq!(arr(sl, &["kernels"]).len(), 1, "{sl:?}");
    assert_eq!(
        (
            s(sl, &["kernels", "0", "file"]),
            s(sl, &["kernels", "0", "flavor"]),
            s(sl, &["kernels", "0", "version"])
        ),
        ("vmlinuz-7.3.5", "generic", "7.3.5")
    );
    assert_eq!(
        sl.at(&["kernels", "0", "modules_installed"]),
        Some(&Value::Bool(true))
    );
    let ini = v.at(&["boot", "initramfs"]).unwrap();
    assert_eq!(s(ini, &["generator"]), "geninitrd");
    assert!(ini.at(&["mkinitrd"]).is_none());
    let ev: Vec<&str> = arr(ini, &["evidence"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for want in [
        "EFI/Slackware/elilo.conf has initrd=initrd.gz",
        "/usr/sbin/geninitrd exists",
        "/etc/default/geninitrd says GENERATOR=mkinitrd",
        "no /etc/mkinitrd.conf, so /var/lib/pkgtools/setup/setup.01.mkinitrd runs /usr/share/mkinitrd/mkinitrd_command_generator.sh's command",
        "/boot/initrd-7.3.5.img is geninitrd's image for kernel 7.3.5",
        "/boot/initrd.gz -> initrd-7.3.5.img",
    ] {
        assert!(ev.contains(&want), "{want}: {ev:?}");
    }
    let g = ini.at(&["geninitrd"]).unwrap();
    assert_eq!(s(g, &["default"]), "/etc/default/geninitrd");
    assert_eq!(s(g, &["kernel"]), "/boot/vmlinuz-generic");
    assert_eq!(s(g, &["generator"]), "mkinitrd");
    assert_eq!(s(g, &["runs"]), "mkinitrd_command_generator.sh");
    assert_eq!(s(g, &["dracut_opts"]), "--force --hostonly --verbose");
    assert!(
        g.at(&["conf"]).unwrap().is_null()
            && g.at(&["override_script"]).unwrap().is_null()
            && g.at(&["post_install_script"]).unwrap().is_null()
    );
    assert_eq!(
        (g.get("named_symlink"), g.get("initrd_gz_symlink")),
        (Some(&Value::Bool(true)), Some(&Value::Bool(true)))
    );
    assert_eq!(arr(g, &["images"]).len(), 1);
    assert_eq!(s(g, &["images", "0", "file"]), "/boot/initrd-7.3.5.img");
    assert_eq!(s(g, &["images", "0", "version"]), "7.3.5");
    assert_eq!(s(g, &["images", "0", "kernel"]), "/boot/vmlinuz-7.3.5");
    assert_eq!(s(g, &["links", "/boot/initrd.gz"]), "initrd-7.3.5.img");
    assert_eq!(
        s(g, &["links", "/boot/initrd-generic.img"]),
        "initrd-7.3.5.img"
    );
    let confs = arr(&v, &["boot", "elilo", "configs"]);
    assert_eq!(confs.len(), 2);
    for c in confs {
        assert_eq!(s(c, &["images", "0", "same_as"]), "/boot/vmlinuz-7.3.5");
        assert_eq!(
            s(c, &["images", "0", "initrd_same_as"]),
            "/boot/initrd-7.3.5.img"
        );
    }
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));

    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    let mk = bt
        .find("chroot /mnt/bko-target /bin/bash -c 'set -o pipefail; /usr/share/mkinitrd/mkinitrd_command_generator.sh -k 7.3.5 -a \"-L -R -o /boot/initrd-7.3.5.img\" | bash'\n")
        .expect(&bt);
    // setup.01.mkinitrd's AUTO_REMOVE_INITRD_TREE=true: the tree mkinitrd
    // built goes, as on the source (whose /boot has none).
    let rm = bt
        .find("rm -rf /mnt/bko-target/boot/initrd-tree\n")
        .expect(&bt);
    let c1 = bt.find("cp /mnt/bko-target/boot/initrd-7.3.5.img /mnt/bko-target/boot/efi/EFI/BOOT/initrd.gz\ntouch -r /mnt/bko-target/boot/initrd-7.3.5.img /mnt/bko-target/boot/efi/EFI/BOOT/initrd.gz\n").expect(&bt);
    let c2 = bt.find("cp /mnt/bko-target/boot/initrd-7.3.5.img /mnt/bko-target/boot/efi/EFI/Slackware/initrd.gz\n").expect(&bt);
    let sl = bt.find("efibootmgr --quiet --create --disk /dev/nvme0n1 --part 1 --label Slackware --loader '\\EFI\\Slackware\\elilo.efi'\n").expect(&bt);
    assert!(mk < rm && rm < c1 && c1 < c2 && c2 < sl, "{bt}");
    assert_eq!(
        bt.matches("rm -rf /mnt/bko-target/boot/initrd-tree")
            .count(),
        1,
        "{bt}"
    );
    assert_eq!(
        (g.get("auto_remove_initrd_tree"), g.get("initrd_tree")),
        (Some(&Value::Bool(true)), Some(&Value::Bool(false)))
    );
    assert_eq!(bt.matches("--label Slackware").count(), 1, "{bt}");
    assert_eq!(
        bt.matches("chroot /mnt/bko-target /bin/bash -c").count(),
        1,
        "{bt}"
    );
    // geninitrd itself (its DKMS and lilo scripts, orphan removal,
    // update-grub) isn't run: only the command it would make the image with.
    let run_lines: String = bt
        .lines()
        .filter(|l| !l.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !run_lines.contains("geninitrd")
            && !run_lines.contains("setup.01")
            && !run_lines.contains("grub-")
            && !run_lines.contains(" lilo")
            && !run_lines.contains("dracut")
            && !run_lines.contains("update-grub")
            && !run_lines.contains("remove-orphaned"),
        "{bt}"
    );
    assert!(
        b.notes.iter().any(|n| n.starts_with(
            "ELILO: elilo.efi, elilo.conf, the kernel and the initrd came back with the ESP"
        )),
        "{:?}",
        b.notes
    );
    assert!(
        b.notes
            .iter()
            .any(|n| n.contains("kernel names (/dev/nvme0n1p2, /dev/nvme0n1p1)")),
        "{:?}",
        b.notes
    );

    // Onto another NVMe controller's disk, the target's only one (it boots
    // as nvme0n1): no problem.  The command generator, run here, probes
    // fstab's / by its name here, so it is given the target's root as the
    // rescue names it (--rootdev), and its mkinitrd's -r is given back as
    // fstab's; a command with no such -r fails the step.
    let (_, b) = slackware_plan_from(&slackware_current(), "nvme0n1", "nvme1n1", &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let gc = b
        .stage(Stage::Boot)
        .iter()
        .find(|c| c.argv.get(2).map(String::as_str) == Some("/bin/bash"))
        .expect("the generator's step")
        .clone();
    let line = gc.argv[4].clone();
    assert_eq!(
        line,
        "set -o pipefail; c=$(/usr/share/mkinitrd/mkinitrd_command_generator.sh -k 7.3.5 --rootdev /dev/nvme1n1p2 -a \"-L -R -o /boot/initrd-7.3.5.img\") || exit; grep -Eq -- ' -r /dev/nvme1n1p2( |$)' <<<\"$c\" || { echo '/usr/share/mkinitrd/mkinitrd_command_generator.sh printed no mkinitrd -r /dev/nvme1n1p2' >&2; exit 1; }; sed -E 's# -r /dev/nvme1n1p2( |$)# -r /dev/nvme0n1p2\\1#' <<<\"$c\" | bash"
    );
    let why = gc.shell();
    assert!(
        why.contains("given --rootdev /dev/nvme1n1p2, the target's / as the rescue names it"),
        "{why}"
    );
    // The line with a stand-in generator, and cat for bash.
    let dir = std::env::temp_dir().join(format!("bko-gen-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let fake = dir.join("gen");
    let try_with = |printed: &str| {
        std::fs::write(&fake, format!("#!/bin/sh\ncat <<'X'\n{printed}X\n")).unwrap();
        std::fs::set_permissions(&fake, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        let l = line
            .replace(
                "/usr/share/mkinitrd/mkinitrd_command_generator.sh",
                &fake.to_string_lossy(),
            )
            .replace("| bash", "| cat");
        std::process::Command::new("bash")
            .args(["-c", &l])
            .output()
            .unwrap()
    };
    let o = try_with(
        "#\n# A suitable 'mkinitrd' command will be:\n\nmkinitrd -c -k 7.3.5 -f ext4 -r /dev/nvme1n1p2 -m nvme:ext4 -L -R -o /boot/initrd-7.3.5.img\n",
    );
    assert!(o.status.success(), "{o:?}");
    assert!(String::from_utf8_lossy(&o.stdout).contains("\nmkinitrd -c -k 7.3.5 -f ext4 -r /dev/nvme0n1p2 -m nvme:ext4 -L -R -o /boot/initrd-7.3.5.img\n"), "{o:?}");
    let o = try_with("mkinitrd -c -k 7.3.5 -f ext4 -r /dev/nvme1n1p22 -o /boot/initrd-7.3.5.img\n");
    assert!(!o.status.success() && o.stdout.is_empty(), "{o:?}");
    std::fs::remove_dir_all(&dir).unwrap();

    // With an /etc/mkinitrd.conf, setup.01.mkinitrd runs mkinitrd -F.
    let t = slackware_current();
    t.file(
        "/etc/mkinitrd.conf",
        "MODULE_LIST=\"ext4:nvme\"\nROOTDEV=\"/dev/nvme0n1p2\"\n",
    );
    let (v, b) = slackware_plan_from(&t, "nvme0n1", "nvme0n1", &[]);
    assert_eq!(
        s(&v, &["boot", "initramfs", "geninitrd", "runs"]),
        "mkinitrd"
    );
    assert_eq!(
        s(&v, &["boot", "initramfs", "geninitrd", "rootdev"]),
        "/dev/nvme0n1p2"
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(bt.contains("chroot /mnt/bko-target /sbin/mkinitrd -F /etc/mkinitrd.conf -k 7.3.5 -o /boot/initrd-7.3.5.img\n") && bt.contains("EFI/Slackware/initrd.gz"), "{bt}");
    assert!(!bt.contains("mkinitrd_command_generator"), "{bt}");
    assert!(
        bt.find("/sbin/mkinitrd -F").unwrap()
            < bt.find("rm -rf /mnt/bko-target/boot/initrd-tree\n")
                .expect(&bt),
        "{bt}"
    );
    // ... onto a disk named otherwise, mkinitrd.conf's ROOTDEV and
    // RESUMEDEV are problems too (the remade initrd would have them).
    t.file(
        "/etc/mkinitrd.conf",
        "MODULE_LIST=\"ext4:nvme\"\nROOTDEV=\"/dev/nvme0n1p2\"\nRESUMEDEV=\"/dev/nvme0n1p1\"\n",
    );
    let (v, b) = slackware_plan_from(&t, "nvme0n1", "sda", &[]);
    assert_eq!(
        s(&v, &["boot", "initramfs", "geninitrd", "resumedev"]),
        "/dev/nvme0n1p1"
    );
    for want in [
        "Slackware: /etc/mkinitrd.conf's ROOTDEV (the initrd's root) names /dev/nvme0n1p2, which is /dev/sda2 here, on a disk of the sd class, where the source's was of the nvme class, so the restored kernel will call it /dev/sda2, not /dev/nvme0n1p2; the restored initrd mounts / by the name it was made with (mkinitrd's -r, or the kernel's root=)",
        "Slackware: /etc/mkinitrd.conf's RESUMEDEV (the initrd's resume device) names /dev/nvme0n1p1, which is /dev/sda1 here",
    ] {
        assert!(
            b.problems.iter().any(|p| p.starts_with(want)),
            "{want}: {:?}",
            b.problems
        );
    }
    // ... and with LUKSDEV in it, the restore is refused (out of scope).
    t.file(
        "/etc/mkinitrd.conf",
        "LUKSDEV=\"/dev/nvme0n1p2\"\nROOTDEV=\"/dev/mapper/cryptroot\"\n",
    );
    let (_, b) = slackware_plan_from(&t, "nvme0n1", "nvme0n1", &[]);
    assert!(b.problems.iter().any(|p| p.starts_with("Slackware: geninitrd's initrd unlocks LUKS (/etc/mkinitrd.conf has LUKSDEV=/dev/nvme0n1p2)")), "{:?}", b.problems);

    // README_CRYPT's LVM on LUKS with no mkinitrd.conf: fstab's
    // /dev/cryptvg/root is an LV on a dm-crypt PV, which the command
    // generator would find and give -C for: refused by the stack under /.
    let mut v = run(&slackware_current(), true, FakeRunner::default());
    storage_edit(
        &mut v,
        "fstab",
        r#""spec":"/dev/nvme0n1p2","file":"/""#,
        r#""spec":"/dev/cryptvg/root","file":"/""#,
    );
    storage_edit(
        &mut v,
        "fstab",
        r#""resolves_to":"nvme0n1p2""#,
        r#""resolves_to":"dm-1""#,
    );
    storage_edit(
        &mut v,
        "dm_devices",
        "[]",
        r#"[{"name":"dm-0","kind":"dm","slaves":["nvme0n1p2"],"dm":{"dm_name":"luksnvme0n1p2","target":"crypt"}},{"name":"dm-1","kind":"dm","slaves":["dm-0"],"dm":{"dm_name":"cryptvg-root","target":"linear"}}]"#,
    );
    let b = slackware_plan_of(v.clone(), "nvme0n1", "nvme0n1", &[]);
    assert!(b.problems.iter().any(|p| p.starts_with("Slackware: geninitrd's initrd unlocks LUKS (fstab's / (/dev/cryptvg/root) is on dm-crypt luksnvme0n1p2)")), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(!bt.contains("mkinitrd_command_generator"), "{bt}");
    // ... the same stack on 15.0's mkinitrd arm (no -C recorded) too.
    let mut w = v.clone();
    set_at(
        &mut w,
        &["boot", "initramfs", "generator"],
        Value::from("mkinitrd"),
    );
    let b = slackware_plan_of(w, "nvme0n1", "nvme0n1", &[]);
    assert!(b.problems.iter().any(|p| p.starts_with("Slackware: mkinitrd's initrd unlocks LUKS (fstab's / (/dev/cryptvg/root) is on dm-crypt luksnvme0n1p2)")), "{:?}", b.problems);
    // An LV with no dm-crypt under it isn't LUKS.
    storage_edit(
        &mut v,
        "dm_devices",
        r#""target":"crypt""#,
        r#""target":"linear""#,
    );
    let b = slackware_plan_of(v, "nvme0n1", "nvme0n1", &[]);
    assert!(
        !b.problems.iter().any(|p| p.contains("LUKS")),
        "{:?}",
        b.problems
    );
    // fstab's / on /dev/mapper with nothing resolving it (no device in
    // fstab's line or the mounts): refused by the name.
    let mut v = run(&slackware_current(), true, FakeRunner::default());
    storage_edit(
        &mut v,
        "fstab",
        r#""spec":"/dev/nvme0n1p2","file":"/""#,
        r#""spec":"/dev/mapper/cryptroot","file":"/""#,
    );
    storage_edit(
        &mut v,
        "fstab",
        r#""resolves_to":"nvme0n1p2""#,
        r#""resolves_to":null"#,
    );
    set_at(&mut v, &["storage", "mounts"], Value::Arr(Vec::new()));
    let b = slackware_plan_of(v, "nvme0n1", "nvme0n1", &[]);
    assert!(b.problems.iter().any(|p| p.starts_with("Slackware: geninitrd's initrd unlocks LUKS (fstab's / is /dev/mapper/cryptroot, on /dev/mapper)")), "{:?}", b.problems);

    // AUTO_REMOVE_INITRD_TREE=false, or a source that kept a tree: not
    // removed.
    let t = slackware_current();
    t.file(
        "/etc/default/geninitrd",
        GENINITRD_DEFAULT.replace(
            "AUTO_REMOVE_INITRD_TREE=true",
            "AUTO_REMOVE_INITRD_TREE=false",
        ),
    );
    let (_, b) = slackware_plan_from(&t, "nvme0n1", "nvme0n1", &[]);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        bt.contains("mkinitrd_command_generator.sh -k 7.3.5")
            && !bt.contains("rm -rf /mnt/bko-target/boot/initrd-tree"),
        "{bt}"
    );
    let t = slackware_current();
    t.file(
        "/boot/initrd-tree/command_line",
        "mkinitrd -c -k 7.3.5 -o /boot/initrd-7.3.5.img\n",
    );
    let (v, b) = slackware_plan_from(&t, "nvme0n1", "nvme0n1", &[]);
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "geninitrd");
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        bt.contains("mkinitrd_command_generator.sh -k 7.3.5")
            && !bt.contains("rm -rf /mnt/bko-target/boot/initrd-tree"),
        "{bt}"
    );

    // GENERATOR=dracut: not run; the restored images stay, and so do the
    // ESP's copies.
    let t = slackware_current();
    t.file(
        "/etc/default/geninitrd",
        GENINITRD_DEFAULT.replace("GENERATOR=mkinitrd", "GENERATOR=dracut"),
    );
    let (v, b) = slackware_plan_from(&t, "nvme0n1", "nvme0n1", &[]);
    assert_eq!(s(&v, &["boot", "initramfs", "geninitrd", "runs"]), "dracut");
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        !bt.contains("dracut")
            && !bt.contains("mkinitrd")
            && !bt.contains("EFI/Slackware/initrd.gz"),
        "{bt}"
    );
    assert!(b.notes.iter().any(|n| n.starts_with("Slackware: geninitrd's GENERATOR=dracut (/var/lib/pkgtools/setup/setup.01.mkinitrd runs dracut) isn't one bko-holt load runs")), "{:?}", b.notes);

    // An executable override script runs in setup.01.mkinitrd's place: not
    // run here either.
    let t = slackware_current();
    t.file(
        "/etc/default/geninitrd",
        format!("{GENINITRD_DEFAULT}GENINITRD_OVERRIDE_SCRIPT=/usr/local/sbin/geninitrd-custom\n"),
    )
    .file("/usr/local/sbin/geninitrd-custom", "#!/bin/sh\n");
    std::fs::set_permissions(
        t.p("/usr/local/sbin/geninitrd-custom"),
        <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o755),
    )
    .unwrap();
    let (v, b) = slackware_plan_from(&t, "nvme0n1", "nvme0n1", &[]);
    assert_eq!(
        s(&v, &["boot", "initramfs", "geninitrd", "runs"]),
        "override"
    );
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        !bt.contains("mkinitrd") && !bt.contains("EFI/BOOT/initrd.gz"),
        "{bt}"
    );
    assert!(
        b.notes.iter().any(|n| n.starts_with(
            "Slackware: geninitrd runs GENINITRD_OVERRIDE_SCRIPT=/usr/local/sbin/geninitrd-custom"
        )),
        "{:?}",
        b.notes
    );

    // A kernel whose modules are gone: its image stays.
    let t = slackware_current();
    std::fs::remove_dir_all(t.p("/lib/modules/7.3.5")).unwrap();
    let (_, b) = slackware_plan_from(&t, "nvme0n1", "nvme0n1", &[]);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        !bt.contains("mkinitrd") && !bt.contains("EFI/BOOT/initrd.gz"),
        "{bt}"
    );
    assert!(b.notes.iter().any(|n| n == "Slackware: /boot/initrd-7.3.5.img is for kernel 7.3.5, which has no /lib/modules/7.3.5, so it stays as restored"), "{:?}", b.notes);

    // Without geninitrd's image (a 15.0-style /boot/initrd.gz only), the
    // mkinitrd arm reads it, as on 15.0.
    let t = slackware_current();
    std::fs::remove_file(t.p("/boot/initrd.gz")).unwrap();
    std::fs::rename(t.p("/boot/initrd-7.3.5.img"), t.p("/boot/initrd.gz")).unwrap();
    std::fs::remove_file(t.p("/boot/initrd-generic.img")).unwrap();
    let (v, _) = slackware_plan_from(&t, "nvme0n1", "nvme0n1", &[]);
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "mkinitrd");
    let ev: Vec<&str> = arr(&v, &["boot", "initramfs", "evidence"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        ev.contains(&"/usr/sbin/geninitrd exists, but /boot has no initrd-VERSION.img it made"),
        "{ev:?}"
    );

    // Onto a disk named otherwise: elilo.conf's root= and fstab's names
    // are problems, as on 15.0 (Decision 5).
    let (_, b) = slackware_plan_from(&slackware_current(), "nvme0n1", "sda", &[]);
    for want in [
        "EFI/Slackware/elilo.conf's root= in append= names /dev/nvme0n1p2, which is /dev/sda2 here",
        "fstab's /boot/efi names /dev/nvme0n1p1, which is /dev/sda1 here",
    ] {
        assert!(
            b.problems.iter().any(|p| p.contains(want)),
            "{want}: {:?}",
            b.problems
        );
    }
    // -current boots with geninitrd's initrd, which mounts / by the name
    // it was made with: the problem says so, not "no initrd".
    assert!(
        b.problems.iter().all(|p| !p.contains("it has no initrd"))
            && b.problems
                .iter()
                .any(|p| p.contains("the restored initrd mounts / by the name it was made with")),
        "{:?}",
        b.problems
    );
}
