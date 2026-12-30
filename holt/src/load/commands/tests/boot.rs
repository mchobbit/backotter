//! Tests of commands/boot.rs.

use super::{
    ARGON2_SLOT0, age, built_from, corpus_json, data_luks, every_step, fakes, mtime, run_script,
    run_steps, shells, stopped_anywhere_and_run_again, text,
};
use crate::json::Value;
use crate::load::commands::boot::SELINUX_SETFILES_GATE;
use crate::load::commands::cmd::Cmd;
use crate::load::layout::sample;
use crate::load::{RUN_DIR, Stage};

#[test]
fn systemd_boot_through_shim_keeps_the_esp() {
    let boot = |via_shim: bool| {
        let j = sample::bios_mbr()
            .replace(r#""firmware": {"mode": "bios"}"#, r#""firmware": {"mode": "uefi"}"#)
            .replace(r#""loader": {"name": "grub", "firmware": "bios", "via_shim": false}"#, &format!(r#""loader": {{"name": "systemd-boot", "firmware": "uefi", "via_shim": {via_shim}}}"#));
        let b = built_from(&j, &[]);
        (text(b.stage(Stage::Boot)), b.notes.join("\n"))
    };
    let (t, n) = boot(true);
    assert!(!t.contains("bootctl"), "{t}");
    assert!(n.contains("systemd-boot through shim"), "{n}");
    let (t, _) = boot(false);
    assert!(
        t.contains("chroot /mnt/bko-target bootctl install --no-variables\n"),
        "{t}"
    );
    // bootctl writes /etc/kernel/entry-token: relabelled, when it's there.
    assert!(t.contains(r#"[ ! -d /etc/kernel ] || set -- /etc/kernel; setfiles "$f" /boot /var/log/bko-holt "$@";"#), "{t}");
}

/// Pop!_OS (systemd-boot and kernelstub, no shim): its loader.conf's `default
/// Pop_OS-current` came back with the ESP, and only `bootctl install`, which
/// leaves a loader.conf that's there alone (systemd's `install_loader_config`),
/// is run on it.  No other command from the boot stage on names loader.conf,
/// the loader directory or kernelstub, nor /boot/efi but for the `SELinux`
/// label of its mount point.  (What runs inside a command isn't seen here:
/// `bko-holt rewrite` with `--reformat`, which edits the entries and not
/// loader.conf, and the restored system's own initramfs hooks, kernelstub's.)
#[test]
fn pop_boot_stage_leaves_loader_conf_alone() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/pop24/src.json"
    ))
    .unwrap();
    let v = crate::json::parse(&j).unwrap();
    assert_eq!(
        v.at(&["boot", "systemd_boot", "loader_conf", "default"])
            .and_then(Value::as_str),
        Some("Pop_OS-current"),
        "the corpus changed"
    );
    for extra in [
        &[][..],
        &["--removable"],
        &["--no-nvram"],
        &["--reformat", "/=xfs"],
    ] {
        let b = built_from(&j, extra);
        assert!(b.problems.is_empty(), "{extra:?}: {:?}", b.problems);
        let cmds: Vec<&Cmd> = b
            .stage(Stage::Boot)
            .iter()
            .chain(b.stage(Stage::Close))
            .collect();
        let bootctl: Vec<&[String]> = cmds
            .iter()
            .filter(|c| c.shell().contains("bootctl"))
            .map(|c| c.argv.as_slice())
            .collect();
        assert_eq!(
            bootctl,
            [[
                "chroot",
                "/mnt/bko-target",
                "bootctl",
                "install",
                "--no-variables"
            ]],
            "{extra:?}"
        );
        let mut named: Vec<&Cmd> = Vec::new();
        for c in cmds {
            let s = c.shell().to_ascii_lowercase();
            assert!(
                !["loader.conf", "loader/", "/loader", "kernelstub"]
                    .iter()
                    .any(|x| s.contains(x)),
                "{extra:?}: {s}"
            );
            assert!(c.write.is_none(), "{extra:?}: {s}");
            if s.contains("boot/efi") {
                named.push(c);
            }
        }
        assert!(
            named.len() == 1
                && named[0].argv[4].starts_with(SELINUX_SETFILES_GATE)
                && named[0].argv[4].contains(r#"setfiles -r "$r" "$f" "$r"/boot/efi; "#),
            "{extra:?}: {}",
            named.iter().map(|c| c.shell()).collect::<String>()
        );
    }
}

/// The mount points the mount stage made, hidden from the restore under
/// their mounts (`BackShot1`, Leap 16: `unlabeled_t` /usr/local and /var at
/// early boot): each filesystem holding some is bound alone under
/// RUN_DIR/mount-points, and setfiles -r labels them at their logical
/// paths, nested ones (/var/lib/x on /var) from /var's bind; none on a
/// filesystem without xattrs, nor under the chroot's own /run.
#[test]
fn mount_points_under_mounts_are_labelled() {
    let script = |boot_ty: &str| {
        let sub = |file: &str, vol: &str| {
            format!(
                r#"{{"spec": "UUID=b7b7b7b7-0000-4000-8000-000000000003", "file": "{file}", "type": "btrfs", "options": "subvol={vol}", "freq": 0, "passno": 0, "resolves_to": "vda3"}},"#
            )
        };
        let extra = [
            sub("/var/lib/x", "@x"),
            sub("/usr/local", "@usr_local"),
            sub("/var", "@var"),
            sub("/boot/grub", "@grub"),
            sub("/run/x", "@run_x"),
        ]
        .concat();
        let j = sample::bios_mbr()
            .replace(
                r#""file": "/boot", "type": "ext4""#,
                &format!(r#""file": "/boot", "type": "{boot_ty}""#),
            )
            .replace(r#""fstab": ["#, &format!(r#""fstab": [{extra}"#));
        let b = built_from(&j, &[]);
        let c = b
            .stage(Stage::Boot)
            .iter()
            .find(|c| c.argv.last().is_some_and(|a| a.contains("/mount-points")))
            .cloned();
        let umount = b.stage(Stage::Boot).iter().position(|c| {
            c.argv
                .starts_with(&["umount".to_string(), "--recursive".to_string()])
        });
        let at = b
            .stage(Stage::Boot)
            .iter()
            .position(|c| c.argv.last().is_some_and(|a| a.contains("/mount-points")));
        assert!(at < umount, "labelled while /proc and /run are still bound");
        let c = c.expect("a mount point label command");
        assert_eq!(c.argv[..4], ["chroot", "/mnt/bko-target", "sh", "-c"]);
        c.argv[4].clone()
    };
    let s = script("ext4");
    assert!(s.starts_with(SELINUX_SETFILES_GATE), "{s}");
    let want = format!(
        "r={RUN_DIR}/mount-points; {}",
        concat!(
            r#"mkdir -p "$r" && mount --bind / "$r" || exit 1; setfiles -r "$r" "$f" "$r"/boot "$r"/usr/local "$r"/var; s=$?; umount "$r"; [ $s = 0 ] || exit $s"#,
            r#"; mkdir -p "$r"/boot && mount --bind /boot "$r"/boot || exit 1; setfiles -r "$r" "$f" "$r"/boot/grub; s=$?; umount "$r"/boot; [ $s = 0 ] || exit $s"#,
            r#"; mkdir -p "$r"/var && mount --bind /var "$r"/var || exit 1; setfiles -r "$r" "$f" "$r"/var/lib/x; s=$?; umount "$r"/var; [ $s = 0 ] || exit $s"#,
        )
    );
    assert!(s.ends_with(&want), "{s}");
    assert!(
        !s.contains("--rbind") && !s.contains(" -R") && !s.contains("/run/x"),
        "{s}"
    );
    // /boot an ESP (vfat): /boot itself is labelled on /, nothing under it.
    let s = script("vfat");
    assert!(
        s.contains(r#"setfiles -r "$r" "$f" "$r"/boot "$r"/usr/local "$r"/var;"#)
            && !s.contains("/boot/grub")
            && !s.contains("mount --bind /boot"),
        "{s}"
    );
}

/// `PikaOS` (docs/design/pikaos.md): booster's image remade for each
/// kernel; rEFInd kept as restored, with only its boot entry made, and
/// `refind_linux.conf`'s UUIDs checked against the layout.
#[test]
fn pikaos_booster_and_refind() {
    let plan = |via_shim: bool, options: &str| {
        let j = sample::bios_mbr()
            .replace(r#""id": "debian", "version_id": "13""#, r#""id": "pika", "version_id": "4""#)
            .replace(r#""firmware": {"mode": "bios"}"#, r#""firmware": {"mode": "uefi"}"#)
            .replace(r#""loader": {"name": "grub", "firmware": "bios", "via_shim": false}"#, &format!(r#""loader": {{"name": "refind", "firmware": "uefi", "via_shim": {via_shim}, "package": "refind"}}"#))
            .replace(
                r#""efi": null,"#,
                &format!(
                    r#""efi": {{"boot_current": "0001", "boot_order": ["0001"], "entries": [{{"number": "0001", "description": "rEFInd Boot Manager", "file": "\\EFI\\refind\\refind_x64.efi", "partition": {{"device": "vda1"}}}}]}},
                           "esps": [{{"device": "vda1", "mounted_at": "/boot/efi", "contents": {{"files": [{{"path": "EFI/refind/refind_x64.efi"}}, {{"path": "EFI/BOOT/bootx64.efi"}}]}}}}],
                           "initramfs": {{"generator": "booster", "booster": {{"conf": "/etc/booster.yaml", "universal": false}}}}, "packages": {{"booster": "0.12.1", "refind": "0.14.2"}},
                           "refind": {{"linux_conf": {{"path": "/boot/refind_linux.conf", "lines": [{{"title": "Boot with standard options", "options": "{options}"}}]}}}},"#
                ),
            );
        let b = built_from(&j, &[]);
        (
            text(b.stage(Stage::Boot)),
            b.notes.join("\n"),
            b.problems.clone(),
        )
    };
    let good = "nowatchdog rootflags=rw,relatime root=UUID=b7b7b7b7-0000-4000-8000-000000000003 quiet splash ---";
    let (t, n, p) = plan(false, good);
    assert!(p.is_empty(), "{p:?}");
    assert_eq!(t.matches("booster build").count(), 1, "{t}");
    assert!(t.contains(r#"chroot /mnt/bko-target sh -c 'n=0; for k in /lib/modules/*; do [ -d "$k/kernel" ] || continue; k=${k##*/}; booster build --force --kernel-version "$k" "/boot/booster.img-$k" || exit; n=$((n + 1)); done; [ "$n" -gt 0 ]'"#), "{t}");
    assert!(
        !t.contains("update-initramfs") && !t.contains("refind-install") && !t.contains("grub"),
        "{t}"
    );
    assert!(t.contains("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'rEFInd Boot Manager' --loader '\\EFI\\refind\\refind_x64.efi'\n"), "{t}");
    assert!(n.contains("rEFInd: its EFI files, drivers, theme and refind.conf came back with the ESP, and refind_linux.conf with /boot; nothing to install"), "{n}");
    // A UUID the layout doesn't make, as root= and as the LUKS one.
    let (_, _, p) = plan(
        false,
        "rd.luks.name=1111aaaa-2222-4333-8444-555566667777=crypt_root rd.luks.options=discard root=UUID=DEADBEEF-0000-4000-8000-000000000009 quiet",
    );
    assert_eq!(
        p,
        vec![
            "rEFInd: /boot/refind_linux.conf has rd.luks.name=1111aaaa-2222-4333-8444-555566667777, which no filesystem or LUKS container in the layout has; the restored system couldn't find it at boot",
            "rEFInd: /boot/refind_linux.conf has root=DEADBEEF-0000-4000-8000-000000000009, which no filesystem or LUKS container in the layout has; the restored system couldn't find it at boot",
        ]
    );
    // The same UUID in another case is the same UUID; LUKS's by UUID= too.
    let (_, _, p) = plan(
        false,
        "rd.luks.name=UUID=5E5E5E5E-0000-4000-8000-000000000002=crypt_root root=UUID=B7B7B7B7-0000-4000-8000-000000000003",
    );
    assert!(p.is_empty(), "{p:?}");
    // Through shim: refused by name, nothing kept quietly.
    let (_, n, p) = plan(true, good);
    assert_eq!(
        p,
        vec![
            "rEFInd through shim (Secure Boot): bko-holt load keeps only an unsigned rEFInd's files, and doesn't support it"
        ]
    );
    assert!(!n.contains("rEFInd: its EFI files"), "{n}");
}

/// NixOS on UEFI (`BackShot1`'s Thinkpad, NixOS 26.05): bootctl and
/// grub-install are only on PATH through /run/current-system, which the
/// chroot hasn't; the ESP came back with the loader, its entries and
/// every generation's files.  Only the NVRAM entry is made.
#[test]
fn nixos_uefi_runs_nothing_in_the_chroot() {
    let plan = |loader: &str, file: &str, esp_files: &str, extra: &[&str]| {
        let j = sample::bios_mbr()
            .replace(r#""id": "debian", "version_id": "13""#, r#""id": "nixos", "version_id": "26.05""#)
            .replace(r#""firmware": {"mode": "bios"}"#, r#""firmware": {"mode": "uefi"}"#)
            .replace(r#""loader": {"name": "grub", "firmware": "bios", "via_shim": false}"#, &format!(r#""loader": {{"name": "{loader}", "firmware": "uefi", "via_shim": false}}"#))
            .replace(r#""grub": {"debconf": {"grub-pc/install_devices": "/dev/disk/by-id/virtio-x"}}"#, r#""grub": {"dir": "/boot/grub", "debconf": null}"#)
            .replace(
                r#""efi": null,"#,
                &format!(
                    r#""efi": {{"boot_current": "0001", "boot_order": ["0001"], "entries": [{{"number": "0001", "description": "Linux Boot Manager", "file": "{}", "partition": {{"device": "vda1"}}}}]}},
                           "esps": [{{"device": "vda1", "mounted_at": "/boot", "contents": {{"files": [{esp_files}]}}}}],"#,
                    file.replace('\\', "\\\\")
                ),
            );
        let b = built_from(&j, extra);
        (
            text(b.stage(Stage::Boot)),
            b.notes.join("\n"),
            b.problems.clone(),
        )
    };
    let sd_files = r#"{"path": "EFI/systemd/systemd-bootx64.efi"}, {"path": "EFI/BOOT/BOOTX64.EFI"}, {"path": "loader/loader.conf"}, {"path": "loader/entries/nixos-generation-1.conf"}"#;
    let (t, n, p) = plan(
        "systemd-boot",
        r"\EFI\systemd\systemd-bootx64.efi",
        sd_files,
        &[],
    );
    assert!(p.is_empty(), "{p:?}");
    assert!(
        !t.contains("bootctl") && !t.contains("gen-systemd-boot") && !t.contains("kernel-install"),
        "{t}"
    );
    assert!(
        !t.lines()
            .any(|l| l.starts_with("chroot ") || l.contains("; chroot ")),
        "{t}"
    );
    assert!(t.contains("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'Linux Boot Manager' --loader '\\EFI\\systemd\\systemd-bootx64.efi'\n"), "{t}");
    assert!(n.contains("NixOS: systemd-boot, its loader entries and every generation's kernel and initrd came back with the ESP; only the boot entry is made"), "{n}");
    assert!(!n.contains("/boot/kernels"), "{n}");
    assert!(!t.contains("BOOTX64"), "{t}");
    // --removable: the fallback copy, made outside the chroot unless there.
    let (t, _, _) = plan(
        "systemd-boot",
        r"\EFI\systemd\systemd-bootx64.efi",
        sd_files,
        &["--removable"],
    );
    assert!(t.contains("[ -e /mnt/bko-target/boot/EFI/BOOT/BOOTX64.EFI ] || { mkdir -p /mnt/bko-target/boot/EFI/BOOT && cp /mnt/bko-target/boot/EFI/systemd/systemd-bootx64.efi /mnt/bko-target/boot/EFI/BOOT/BOOTX64.EFI; }"), "{t}");
    // --no-nvram: no entry either.
    let (t, _, _) = plan(
        "systemd-boot",
        r"\EFI\systemd\systemd-bootx64.efi",
        sd_files,
        &["--no-nvram"],
    );
    assert!(!t.contains("efibootmgr"), "{t}");
    // UEFI GRUB: neither grub-install nor grub-mkconfig.
    let grub_files = r#"{"path": "EFI/NixOS-boot/grubx64.efi"}"#;
    let (t, n, p) = plan(
        "grub",
        r"\EFI\NixOS-boot\grubx64.efi",
        grub_files,
        &["--removable"],
    );
    assert!(p.is_empty(), "{p:?}");
    assert!(
        !t.contains("grub-install") && !t.contains("grub-mkconfig") && !t.contains("update-grub"),
        "{t}"
    );
    assert!(
        !t.lines()
            .any(|l| l.starts_with("chroot ") || l.contains("; chroot ")),
        "{t}"
    );
    assert!(
        t.contains("--label 'Linux Boot Manager' --loader '\\EFI\\NixOS-boot\\grubx64.efi'\n"),
        "{t}"
    );
    assert!(t.contains("cp /mnt/bko-target/boot/EFI/NixOS-boot/grubx64.efi /mnt/bko-target/boot/EFI/BOOT/BOOTX64.EFI"), "{t}");
    assert!(
        n.contains("NixOS: UEFI GRUB's EFI image and grub.cfg came back"),
        "{n}"
    );
}

/// cmds2-4: the source's grub.cfg had an entry os-prober made (Windows on
/// another disk, `GRUB_DISABLE_OS_PROBER=false`).  The boot stage's grub.cfg
/// commands, run over a fake target whose grub-mkconfig adds what os-prober
/// finds: the entry must still be there afterwards, or a note must say it
/// is gone.
#[test]
#[ignore = "cmds2-4: an os-prober grub.cfg entry is lost unsaid"]
fn an_os_prober_entry_is_kept_or_its_loss_is_said() {
    let t = crate::testutil::TempDir::new("grub-other-system");
    let (root, tmp) = (t.path().join("target"), t.path().join("tmp"));
    let grub = r#""grub": {"debconf""#;
    let j = sample::bios_mbr();
    assert!(j.contains(grub));
    let j = j
        .replace(
            r#""id": "debian", "version_id": "13""#,
            r#""id": "ubuntu", "version_id": "24.04""#,
        )
        .replace(
            grub,
            r#""grub": {"default_grub": {"GRUB_DISABLE_OS_PROBER": "false"}, "grub_cfg": {"entries": ["Ubuntu", "Windows 10 (on /dev/sdb1)"]}, "debconf""#,
        );
    let b = built_from(&j, &["--target", root.to_str().unwrap()]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);

    // The restored tree.  os-prober finds the Windows disk, which is intact.
    std::fs::create_dir_all(root.join("boot/grub")).unwrap();
    let cfg = root.join("boot/grub/grub.cfg");
    std::fs::write(
        &cfg,
        "menuentry 'Ubuntu' {}\nmenuentry 'Windows 10 (on /dev/sdb1)' {}\n",
    )
    .unwrap();
    // Run by sh (below), so plain files do.
    std::fs::create_dir_all(root.join("usr/bin")).unwrap();
    std::fs::write(
        root.join("usr/bin/os-prober"),
        "echo '/dev/sdb1:Windows 10:Windows:chain'\n",
    )
    .unwrap();
    std::fs::write(root.join("usr/bin/true"), "exit 0\n").unwrap();
    // mount --bind and umount as a copy over and back; chroot runs only
    // grub.cfg's maker, which lists what the tree's os-prober prints.
    let bin = fakes(
        t.path(),
        &[
            (
                "mount",
                "[ \"$1\" = --bind ] || exit 0\nmv \"$3\" \"$3.covered\" && cp -p \"$2\" \"$3\"".into(),
            ),
            (
                "umount",
                "[ ! -e \"$1.covered\" ] || mv \"$1.covered\" \"$1\"".into(),
            ),
            (
                "grep",
                "[ \"$3\" = /proc/self/mountinfo ] || PATH=/usr/bin:/bin exec grep \"$@\"\np=${2# }; [ -e \"${p% }.covered\" ]".into(),
            ),
            (
                "chroot",
                "r=$1; shift\ncase \"$*\" in *update-grub*|*grub-mkconfig*) ;; *) exit 0 ;; esac\n{ echo \"menuentry 'Ubuntu' {}\"; sh \"$r/usr/bin/os-prober\" | while IFS=: read -r dev name rest; do echo \"menuentry '$name (on $dev)' {}\"; done; } >\"$r/boot/grub/grub.cfg\"".into(),
            ),
        ],
    );
    let sh = |script: &str| {
        let o = run_script(script, &bin, &root, &tmp, None);
        assert!(
            o.status.success(),
            "{script}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    };
    // The fake's control: with os-prober in place the entry is made.
    sh("chroot \"$R\" env LANG=C update-grub");
    assert!(
        std::fs::read_to_string(&cfg)
            .unwrap()
            .contains("Windows 10")
    );

    let cmds: Vec<String> = b
        .stage(Stage::Boot)
        .iter()
        .map(Cmd::shell)
        .filter(|c| {
            ["os-prober", "update-grub", "grub-mkconfig", "grub.cfg"]
                .iter()
                .any(|w| c.contains(w))
        })
        .collect();
    assert!(!cmds.is_empty());
    for c in &cmds {
        sh(c);
    }
    let got = std::fs::read_to_string(&cfg).unwrap();
    let said = b
        .notes
        .iter()
        .any(|n| n.contains("os-prober") || n.contains("Windows"));
    assert!(
        got.contains("Windows 10") || said,
        "the Windows entry is gone from grub.cfg and no note says so\ngrub.cfg:\n{got}commands:\n{}notes: {:?}",
        cmds.concat(),
        b.notes
    );
}

/// cmds2-5: a boot stage that failed after the chroot's LVM rewrote
/// system.devices (grub2-mkconfig, efibootmgr) is run again whole (exec.rs
/// skips only key steps): the file put back at its end must still be the
/// restored one, not the rewritten one saved by the second run.
#[test]
fn lvm_devices_file_is_the_restored_one_after_a_boot_stage_run_again() {
    let t = crate::testutil::TempDir::new("lvm-again");
    let (root, run, tmp) = (
        t.path().join("target"),
        t.path().join("run"),
        t.path().join("tmp"),
    );
    let b = built_from(
        &corpus_json("rocky10-lvm"),
        &["--target", root.to_str().unwrap()],
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    // The boot stage's scripts over the saved copy, RUN_DIR under the test's.
    let saved = format!("{}/lvm-devices", RUN_DIR);
    let cmds: Vec<String> = b
        .stage(Stage::Boot)
        .iter()
        .filter(|c| c.argv.len() == 3 && c.argv[2].contains(&saved))
        .map(|c| c.argv[2].replace(RUN_DIR, run.to_str().unwrap()))
        .collect();
    // The save (first) and the put-back (last).
    assert!(cmds.len() >= 2, "{cmds:?}");
    let (back, before) = cmds.split_last().unwrap();

    std::fs::create_dir_all(root.join("etc/lvm/devices")).unwrap();
    std::fs::create_dir_all(&run).unwrap();
    let devices = root.join("etc/lvm/devices/system.devices");
    let bin = fakes(t.path(), &[]);
    let sh = |script: &str| {
        let o = run_script(script, &bin, &root, &tmp, None);
        assert!(
            o.status.success(),
            "{script}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    };
    let restored = "IDTYPE=sys_wwid IDNAME=source-disk DEVNAME=/dev/vda3\n";
    let rescue = "IDTYPE=devname IDNAME=/dev/vdb3 DEVNAME=/dev/vdb3\n";
    // The chroot's LVM, between the save and the put-back.
    let lvm = || std::fs::write(&devices, rescue).unwrap();

    // The control: a run that goes through.
    std::fs::write(&devices, restored).unwrap();
    before.iter().for_each(|c| sh(c));
    lvm();
    sh(back);
    assert_eq!(std::fs::read_to_string(&devices).unwrap(), restored);

    // A run that fails before the put-back, then Try again.
    std::fs::remove_dir_all(&run).unwrap();
    std::fs::create_dir_all(&run).unwrap();
    before.iter().for_each(|c| sh(c));
    lvm();
    before.iter().for_each(|c| sh(c));
    lvm();
    sh(back);
    assert_eq!(
        std::fs::read_to_string(&devices).unwrap(),
        restored,
        "the second run saved the rewritten system.devices and put it back"
    );
}

/// The boot stage's save and put-back of LVM's devices file, killed after
/// each of their steps, `cp` and `rm` half way too, and the stage run again:
/// the tree ends with the restored file and its directories' times.
#[test]
fn the_lvm_devices_file_survives_a_kill_at_every_step() {
    if std::process::Command::new("bash")
        .args(["-c", "true"])
        .output()
        .is_err()
    {
        eprintln!("skipped: no bash");
        return;
    }
    let t = crate::testutil::TempDir::new("lvm-kill");
    let (root, run) = (t.path().join("target"), t.path().join("run"));
    let b = built_from(
        &corpus_json("rocky10-lvm"),
        &["--target", root.to_str().unwrap()],
    );
    let saved = format!("{RUN_DIR}/lvm-devices");
    let cmds: Vec<String> = b
        .stage(Stage::Boot)
        .iter()
        .filter(|c| c.argv.len() == 3 && c.argv[2].contains(&saved))
        .map(|c| c.argv[2].replace(RUN_DIR, run.to_str().unwrap()))
        .collect();
    let [save, back] = &cmds[..] else {
        panic!("{cmds:?}")
    };
    // `cp` makes the directory, then what is in it; `rm` takes each operand
    // by itself, a directory's contents first.  Killed at the Nth command.
    let killed_at = |script: &str, n: usize| {
        let prelude = "set -T; n=0; \
            cp() { mkdir -p \"$3\"; command cp -a \"$2/.\" \"$3\"; }; \
            rm() { shift; for i; do [ ! -d \"$i\" ] || command rm -rf \"$i\"/*; command rm -rf \"$i\"; done; }; ";
        let trap = format!("trap 'n=$((n+1)); [ $n -le {n} ] || kill -9 $$' DEBUG; ");
        let o = std::process::Command::new("bash")
            .args(["-c", &format!("{prelude}{trap}{script}")])
            .output()
            .unwrap();
        let ended = o.status.code().is_some();
        assert!(!ended || o.status.success(), "{o:?}");
        !ended
    };
    let sh = |script: &str| {
        let o = std::process::Command::new("sh")
            .args(["-c", script])
            .output()
            .unwrap();
        assert!(o.status.success(), "{script}: {o:?}");
    };
    let (etc, devices) = (
        root.join("etc/lvm"),
        root.join("etc/lvm/devices/system.devices"),
    );
    let restored = "IDTYPE=sys_wwid IDNAME=source-disk DEVNAME=/dev/vda3\n";
    let fresh = || {
        let _ = std::fs::remove_dir_all(&root);
        let _ = std::fs::remove_dir_all(&run);
        std::fs::create_dir_all(devices.parent().unwrap()).unwrap();
        std::fs::create_dir_all(&run).unwrap();
        std::fs::write(&devices, restored).unwrap();
        age(devices.parent().unwrap());
        age(&etc)
    };
    let lvm = || {
        // LVM writes a new file and renames it.
        std::fs::remove_file(&devices).unwrap_or(());
        std::fs::create_dir_all(devices.parent().unwrap()).unwrap();
        std::fs::write(&devices, "the rescue system's").unwrap();
    };
    for in_back in [false, true] {
        let mut kills = 0;
        loop {
            let was = fresh();
            let killed = if in_back {
                sh(save);
                lvm();
                killed_at(back, kills)
            } else {
                killed_at(save, kills)
            };
            if !killed {
                break;
            }
            sh(save);
            lvm();
            sh(back);
            assert_eq!(
                std::fs::read_to_string(&devices).ok().as_deref(),
                Some(restored),
                "killed in the {} after {kills} steps",
                if in_back { "put-back" } else { "save" }
            );
            assert_eq!(mtime(&etc), was);
            assert_eq!(std::fs::read_dir(&run).unwrap().count(), 0);
            kills += 1;
        }
        assert!(kills > 5, "{kills}");
    }
}

/// A restored tree with health-checker's state file, and the step that sets
/// its ID (`transactional::hc_script`).
struct HealthChecker {
    t: crate::testutil::TempDir,
    bin: String,
    step: String,
}

impl HealthChecker {
    /// The backup's, and what one run without a stop makes of it.
    const WAS: &'static str = "A=1\nLAST_WORKING_BTRFS_ID=269\nLAST_WORKING_SNAPSHOT=\"@/.snapshots/2/snapshot\"\nB=\u{e9} &\\/\nC=y";
    const THEN: &'static str = "A=1\nLAST_WORKING_BTRFS_ID=281\nLAST_WORKING_SNAPSHOT=\"@/.snapshots/2/snapshot\"\nB=\u{e9} &\\/\nC=y";

    fn new(name: &str) -> Self {
        let t = crate::testutil::TempDir::new(name);
        let (root, top) = (t.path().join("target"), t.path().join("top"));
        std::fs::create_dir_all(top.join("@/.snapshots/2/snapshot")).unwrap();
        let btrfs =
            r#"[ -d "$3" ] && printf '@\n\tSubvolume ID: \t\t%s\n' "$(cat "${0%/*}/../id")""#;
        let bin = fakes(t.path(), &[("btrfs", btrfs.into())]);
        let step =
            crate::load::transactional::hc_script(root.to_str().unwrap(), top.to_str().unwrap())
                .replace(RUN_DIR, t.path().join("run").to_str().unwrap());
        let h = Self { t, bin, step };
        h.id("281");
        h.fresh(Self::WAS);
        h
    }

    fn p(&self, p: &str) -> std::path::PathBuf {
        self.t.path().join(p)
    }

    fn file(&self) -> std::path::PathBuf {
        self.p(&format!("target{}", crate::transactional::HC_STATE))
    }

    /// The ID that the path has here.
    fn id(&self, id: &str) {
        std::fs::write(self.p("id"), id).unwrap();
    }

    /// The file restored with TEXT, a mode of its own and a hard link to it,
    /// and nothing kept.
    fn fresh(&self, text: &str) {
        for d in ["target", "run"] {
            let _ = std::fs::remove_dir_all(self.p(d));
        }
        std::fs::create_dir_all(self.p("run")).unwrap();
        std::fs::create_dir_all(self.file().parent().unwrap()).unwrap();
        std::fs::write(self.file(), text).unwrap();
        std::fs::hard_link(self.file(), self.p("target/link")).unwrap();
        std::fs::set_permissions(
            self.file(),
            std::os::unix::fs::PermissionsExt::from_mode(0o642),
        )
        .unwrap();
        let st = std::process::Command::new("touch")
            .args(["-d", "2020-01-02 03:04:05.123456789"])
            .arg(self.file())
            .status();
        assert!(st.unwrap().success());
    }

    /// What is in the file, by its other link too (so the inode is the
    /// same), its mode, owner and time.
    fn state(&self) -> String {
        use std::os::unix::fs::MetadataExt;
        let read = |p| String::from_utf8_lossy(&std::fs::read(p).unwrap()).into_owned();
        let (a, b) = (read(self.file()), read(self.p("target/link")));
        let m = std::fs::metadata(self.file()).unwrap();
        format!(
            "{a:?} {} {:o} {}:{} {:?}",
            a == b,
            m.mode(),
            m.uid(),
            m.gid(),
            mtime(&self.file())
        )
    }

    /// What a run without a stop makes of the file restored with TEXT.
    fn once(&self, text: &str) -> String {
        self.fresh(text);
        assert!(!run_steps(&[self.step.clone()], &self.bin, None));
        self.state()
    }

    fn left(&self) -> usize {
        std::fs::read_dir(self.p("run")).unwrap().count()
    }

    /// The step run by SH: whether it succeeded, and what it said.
    fn run(&self, sh: &[&str]) -> (bool, String) {
        let o = std::process::Command::new(sh[0])
            .args(&sh[1..])
            .args(["-c", &self.step])
            .env("PATH", format!("{}:/usr/bin:/bin", self.bin))
            .output()
            .unwrap();
        let said = [o.stdout, o.stderr].concat();
        (
            o.status.success(),
            String::from_utf8_lossy(&said).into_owned(),
        )
    }
}

/// health-checker's state file, its ID set in place: stopped anywhere, as
/// often as it may be, and run again, the file is as after one run: the ID
/// alone changed, the same inode and time.
#[test]
fn health_checkers_state_survives_a_stop_anywhere() {
    if std::process::Command::new("bash")
        .args(["-c", "true"])
        .output()
        .is_err()
    {
        eprintln!("skipped: no bash");
        return;
    }
    let h = HealthChecker::new("hc-again");
    let was = h.state();
    let right = h.once(HealthChecker::WAS);
    assert_eq!(right, was.replace("=269", "=281"));
    let steps = [h.step.clone()];
    // The ID last, or right already.
    let id_last = "LAST_WORKING_SNAPSHOT=@/.snapshots/2/snapshot\nLAST_WORKING_BTRFS_ID=1\n";
    for text in [id_last, HealthChecker::THEN] {
        stopped_anywhere_and_run_again(
            text,
            &steps,
            &h.bin,
            &h.p("run"),
            &|| h.fresh(text),
            &|| h.state(),
        );
    }
    // Every state that stops leave, whatever number of them, each saved and
    // stopped from again.
    let disk = || {
        let old = |p: &std::path::Path| mtime(p).elapsed().unwrap().as_secs() > 86400;
        let kept = ["health-check.state", "health-check.state.new"].map(|f| {
            let p = h.p("run").join(f);
            p.exists()
                .then(|| (std::fs::read_to_string(&p).unwrap(), old(&p)))
        });
        (
            std::fs::read_to_string(h.file()).unwrap(),
            old(&h.file()),
            kept,
        )
    };
    let copy = |from: &str, to: &str| {
        let _ = std::fs::remove_dir_all(h.p(to));
        std::fs::create_dir(h.p(to)).unwrap();
        let st = std::process::Command::new("cp")
            .arg("-a")
            .args([h.p(from).join("target"), h.p(from).join("run"), h.p(to)])
            .status();
        assert!(st.unwrap().success());
    };
    let back = |i: usize| {
        for d in ["target", "run"] {
            std::fs::remove_dir_all(h.p(d)).unwrap();
        }
        let st = std::process::Command::new("cp")
            .arg("-a")
            .args([
                h.p(&format!("saved{i}/target")),
                h.p(&format!("saved{i}/run")),
                h.p(""),
            ])
            .status();
        assert!(st.unwrap().success());
    };
    h.fresh(HealthChecker::WAS);
    let mut seen = vec![disk()];
    copy("", "saved0");
    let mut from = 0;
    while from < seen.len() {
        for n in 0.. {
            back(from);
            if !run_steps(&steps, &h.bin, Some((0, n))) {
                break;
            }
            let now = disk();
            if seen.contains(&now) {
                continue;
            }
            copy("", &format!("saved{}", seen.len()));
            assert!(!run_steps(&steps, &h.bin, None));
            assert_eq!(
                h.state(),
                right,
                "{:?}, stopped after {n}: {now:?}",
                seen[from]
            );
            assert_eq!(h.left(), 0);
            seen.push(now);
        }
        from += 1;
    }
    // As restored, with half a copy, a whole one without its time or name,
    // and with the copy: the file as it was, half written, written, and with
    // its time; then without the copy.
    assert!(seen.len() >= 9, "{seen:#?}");
}

/// The file cut at any byte by a stop, in every shell, also where the path
/// has another ID by the next run.
#[test]
fn health_checkers_state_cut_anywhere_is_made_whole() {
    let h = HealthChecker::new("hc-cut");
    let was = h.state();
    for sh in shells() {
        for n in 0..=HealthChecker::THEN.len() {
            for id in if n % 9 == 0 {
                &["281", "290"][..]
            } else {
                &["281"]
            } {
                h.fresh(HealthChecker::WAS);
                h.id("281");
                let kept = h.p("run/health-check.state");
                std::fs::write(&kept, HealthChecker::WAS).unwrap();
                let st = std::process::Command::new("touch")
                    .arg("-r")
                    .args([h.file(), kept])
                    .status();
                assert!(st.unwrap().success());
                std::fs::write(h.file(), &HealthChecker::THEN.as_bytes()[..n]).unwrap();
                h.id(id);
                let (ok, said) = h.run(&sh);
                assert!(ok, "{sh:?} {n}: {said}");
                assert_eq!(
                    h.state(),
                    was.replace("=269", &format!("={id}")),
                    "{sh:?} {n}: {said}"
                );
                assert_eq!(h.left(), 0, "{sh:?} {n}");
            }
        }
    }
}

/// The file's mode, owner and xattrs are the source's after a stop too, the
/// last two where the user can set them.
#[test]
fn health_checkers_state_keeps_its_mode_owner_and_xattrs() {
    let h = HealthChecker::new("hc-meta");
    let py = |script: &str| {
        let o = std::process::Command::new("python3")
            .args(["-c", script])
            .arg(h.file())
            .output();
        o.ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8(o.stdout).unwrap())
    };
    let set = "import os, sys
f = sys.argv[1]; root = os.geteuid() == 0; done = []
gid = 2 if root else next((g for g in os.getgroups() if g != os.getegid()), None)
if gid is not None: os.chown(f, 1 if root else -1, gid); done.append('owner')
try: os.setxattr(f, 'user.bko', b'a\\0b'); done.append('xattr')
except OSError: pass
os.chmod(f, 0o604); os.utime(f, ns=(1577934245123456789,) * 2); print(*done)";
    let look = "import os, sys
f = sys.argv[1]; s = os.stat(f); print(oct(s.st_mode), s.st_uid, s.st_gid, s.st_ino, s.st_mtime_ns, [(n, os.getxattr(f, n)) for n in sorted(os.listxattr(f))])";
    let Some(done) = py(set) else {
        eprintln!("skipped: no python3");
        return;
    };
    eprintln!("set: {done}");
    let was = py(look).unwrap();
    // As one run, then as a stop with the file half written.
    assert!(h.run(&["/bin/sh"]).0);
    assert_eq!(
        std::fs::read_to_string(h.file()).unwrap(),
        HealthChecker::THEN
    );
    assert_eq!(py(look).unwrap(), was);
    let kept = h.p("run/health-check.state");
    std::fs::write(&kept, HealthChecker::WAS).unwrap();
    let st = std::process::Command::new("touch")
        .arg("-r")
        .args([h.file(), kept])
        .status();
    assert!(st.unwrap().success());
    std::fs::write(h.file(), &HealthChecker::THEN[..50]).unwrap();
    assert!(h.run(&["/bin/sh"]).0);
    assert_eq!(
        std::fs::read_to_string(h.file()).unwrap(),
        HealthChecker::THEN
    );
    assert_eq!(py(look).unwrap(), was);
}

/// What is kept is used only for the file it is of: nothing is kept where
/// /var wasn't mounted, it stays where /var isn't mounted later, and where
/// another file is there, neither is changed, and the step fails.
#[test]
fn health_checkers_kept_state_is_only_for_its_own_file() {
    let h = HealthChecker::new("hc-own");
    let right = h.once(HealthChecker::WAS);
    let (var, away) = (h.p("target/var"), h.p("target/var.fs"));
    let mounted = |yes: bool| {
        if yes {
            std::fs::remove_dir(&var).unwrap();
            std::fs::rename(&away, &var).unwrap();
        } else {
            std::fs::rename(&var, &away).unwrap();
            std::fs::create_dir(&var).unwrap();
        }
    };
    let kept = h.p("run/health-check.state");
    // As a stop with the file half written leaves it.
    let stop = || {
        h.fresh(HealthChecker::WAS);
        std::fs::write(&kept, HealthChecker::WAS).unwrap();
        let st = std::process::Command::new("touch")
            .arg("-r")
            .args([&h.file(), &kept])
            .status();
        assert!(st.unwrap().success());
        std::fs::write(h.file(), &HealthChecker::THEN[..50]).unwrap();
    };
    for sh in shells() {
        h.fresh(HealthChecker::WAS);
        mounted(false);
        let (ok, said) = h.run(&sh);
        assert!(!ok && said.contains("isn't in the restored /var"), "{said}");
        assert_eq!(h.left(), 0);
        mounted(true);
        assert!(h.run(&sh).0);
        assert_eq!(h.state(), right);

        stop();
        mounted(false);
        assert!(!h.run(&sh).0);
        assert!(kept.exists());
        mounted(true);
        let (ok, said) = h.run(&sh);
        assert!(ok && said.contains("an earlier run stopped"), "{said}");
        assert_eq!(h.state(), right);

        // Restored again by hand: the same file.
        stop();
        let copy = std::fs::read(&kept).unwrap();
        h.fresh(HealthChecker::WAS);
        std::fs::write(&kept, copy).unwrap();
        let st = std::process::Command::new("touch")
            .arg("-r")
            .args([&h.file(), &kept])
            .status();
        assert!(st.unwrap().success());
        assert!(h.run(&sh).0);
        assert_eq!(h.state(), right);

        // Another /var is mounted, with a file of its own, its ID right or
        // not: both stay, and the right one is made whole once it's back.
        for id in ["269", "281"] {
            stop();
            let half = h.state();
            mounted(false);
            let text = format!(
                "LAST_WORKING_BTRFS_ID={id}\nLAST_WORKING_SNAPSHOT=@/.snapshots/2/snapshot\nnew=1\n"
            );
            std::fs::create_dir_all(h.file().parent().unwrap()).unwrap();
            std::fs::write(h.file(), &text).unwrap();
            let (ok, said) = h.run(&sh);
            assert!(
                !ok && said.contains("another /var is mounted")
                    && said.contains(kept.to_str().unwrap()),
                "{said}"
            );
            assert_eq!(std::fs::read_to_string(h.file()).unwrap(), text);
            assert_eq!(std::fs::read_to_string(&kept).unwrap(), HealthChecker::WAS);
            std::fs::remove_dir_all(var.join("lib")).unwrap();
            mounted(true);
            assert_eq!(h.state(), half);
            assert!(h.run(&sh).0);
            assert_eq!(h.state(), right);
        }

        // Changed since, and the copy removed as the message says.
        stop();
        std::fs::write(h.file(), HealthChecker::WAS.replace("C=y", "C=z")).unwrap();
        age(&h.file());
        let was = h.state();
        assert!(!h.run(&sh).0);
        assert_eq!(h.state(), was);
        std::fs::remove_file(&kept).unwrap();
        assert!(h.run(&sh).0);
        assert_eq!(h.state(), was.replace("=269", "=281"));

        // A copy that isn't whole, or no file, is never used.
        for bad in ["empty", "cut", "link", "gone", "directory"] {
            stop();
            let half = h.state();
            let whole = h.p("whole");
            std::fs::rename(&kept, &whole).unwrap();
            match bad {
                "empty" => std::fs::write(&kept, "").unwrap(),
                "cut" => std::fs::write(&kept, "A=1\nLAST_WORKING_SNAPSHOT=").unwrap(),
                "link" => std::os::unix::fs::symlink(&whole, &kept).unwrap(),
                "gone" => std::os::unix::fs::symlink("nothing", &kept).unwrap(),
                _ => std::fs::create_dir(&kept).unwrap(),
            }
            let (ok, said) = h.run(&sh);
            assert!(!ok && said.contains("isn't whole"), "{sh:?} {bad}: {said}");
            assert_eq!(h.state(), half, "{bad}");
        }

        // Half a copy goes where the ID is right by the next run.
        h.fresh(HealthChecker::WAS);
        std::fs::write(h.p("run/health-check.state.new"), "A=").unwrap();
        h.id("269");
        let was = h.state();
        assert!(h.run(&sh).0);
        h.id("281");
        assert_eq!((h.state(), h.left()), (was, 0));
    }
}

/// crypto-7: a LUKS2 container with a passphrase and a systemd-tpm2 token,
/// no kept header: the new header has no token, and the text-mode load must
/// say so.
#[test]
#[ignore = "crypto-7: a dropped systemd-tpm2 token is not said in the text plan"]
fn a_dropped_tpm2_token_is_said_in_the_text_plan() {
    let header = format!(
        r#", "keyslots": [{ARGON2_SLOT0}, {{"id": "1", "type": "luks2", "key_bits": 512, "kdf": "pbkdf2", "kdf_hash": "sha512", "kdf_iterations": 1000}}], "tokens": [{{"id": "0", "type": "systemd-tpm2", "keyslots": ["1"]}}]"#
    );
    let b = built_from(&data_luks(&header, None, &["luks"]), &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let steps = every_step(&b);
    assert!(steps.contains("cryptsetup luksFormat "), "{steps}");
    let all = format!("{steps}{}{}", b.problems.join("\n"), b.notes.join("\n")).to_lowercase();
    assert!(
        all.contains("tpm2") || all.contains("token"),
        "nothing says the TPM2 token doesn't come back: notes {:?}\n{steps}",
        b.notes
    );
}

/// The generic UKIs' check fails for a UKI that is missing, short or long,
/// and passes when every one has the dump's size.
#[test]
fn uki_size_check_fails_on_a_wrong_size() {
    let t = crate::testutil::TempDir::new("uki-sizes");
    std::fs::write(t.path().join("a.efi"), [0u8; 10]).unwrap();
    std::fs::write(t.path().join("b.efi"), [0u8; 20]).unwrap();
    let (a, b) = (t.path().join("a.efi"), t.path().join("b.efi"));
    let gone = t.path().join("gone.efi");
    let run = |pairs: &[(&std::path::Path, &str)]| {
        let mut c = std::process::Command::new("sh");
        c.args(["-c", crate::load::gentoo_bls::UKI_SIZES, "sh"]);
        for (p, n) in pairs {
            c.arg(p).arg(n);
        }
        c.output().unwrap().status.success()
    };
    assert!(run(&[(&a, "10"), (&b, "20")]));
    assert!(!run(&[(&a, "11"), (&b, "20")]), "a short UKI passed");
    assert!(!run(&[(&a, "9"), (&b, "20")]), "a long UKI passed");
    // Whichever pair it is: a later good one doesn't hide an earlier bad one.
    assert!(!run(&[(&gone, "10"), (&b, "20")]), "a missing UKI passed");
}

/// Where the boot stage runs grub-install or grub-mkconfig, the metadata of
/// the files in GRUB's directory is kept before anything of it runs in the
/// chroot, and put back after the last step that writes there (setfiles
/// too), before the atimes (load/grubmeta.rs); nowhere else.
#[test]
fn grubs_files_get_their_metadata_back_after_grub_install() {
    let corpus = |name: &str| {
        std::fs::read_to_string(format!(
            "{}/tests/corpus/{name}/src.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap()
    };
    for (name, dir) in [
        ("mx25", "/boot/grub"),
        ("debian13", "/boot/grub"),
        ("arch", "/boot/grub"),
        ("endeavouros-grub", "/boot/grub"),
        ("nixos2605", "/boot/grub"),
        ("fedora44", "/boot/grub2"),
        ("fedora44-uefi", "/boot/grub2"),
        ("tumbleweed", "/boot/grub2"),
        ("mageia10", "/boot/grub2"),
        // Nothing there runs GRUB's programs.
        ("aerynos", ""),
        ("omarchy", ""),
        ("solus49", ""),
        ("kinoite44", ""),
        ("microos", ""),
        ("deepin25", ""),
        ("guix15", ""),
        ("freebsd15", ""),
        ("omnios58", ""),
    ] {
        let b = built_from(&corpus(name), &[]);
        let bt: Vec<String> = b
            .stage(Stage::Boot)
            .iter()
            .filter(|c| !c.is_note())
            .map(|c| c.argv.join(" "))
            .collect();
        let at = |what: &str| -> Vec<usize> {
            (0..bt.len()).filter(|&i| bt[i].contains(what)).collect()
        };
        if dir.is_empty() {
            assert!(at("grub-meta").is_empty(), "{name}: {bt:#?}");
            continue;
        }
        let (keep, back) = (
            at(&format!(" grub-meta keep /mnt/bko-target {dir}")),
            at(&format!(" grub-meta back /mnt/bko-target {dir}")),
        );
        assert_eq!((keep.len(), back.len()), (1, 1), "{name}: {bt:#?}");
        let (keep, back) = (keep[0], back[0]);
        let in_chroot = at("chroot /mnt/bko-target");
        assert!(
            keep < in_chroot[0] && *in_chroot.last().unwrap() < back,
            "{name}: {bt:#?}"
        );
        let atimes = at("atimes.before");
        assert_eq!(
            (atimes[0] + 1, back + 1),
            (keep, atimes[1]),
            "{name}: {bt:#?}"
        );
    }
}
