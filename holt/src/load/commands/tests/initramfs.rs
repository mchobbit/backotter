//! Tests of commands/initramfs.rs.

use super::{built_from, corpus_value, luks_swap, text};
use crate::json::Value;
use crate::load::commands::scripts::{
    CRYPT_SWAPS_VIEW, DRACUT_REBUILD_RESUME, UPDATE_INITRAMFS_RESUME,
};
use crate::load::commands::{Built, build};
use crate::load::layout::{Layout, sample};
use crate::load::target::Mapping;
use crate::load::{Stage, shell_quote};

/// The resume device kept where the boot stage remakes the initramfs
/// with a generator that picks it from this machine's swap: an
/// initramfs-tools source with RESUME unset or auto and a swap device,
/// and `EndeavourOS`'s dracut-rebuild with one.
#[test]
fn initramfs_resume_kept() {
    let it = |extra: &str| {
        sample::bios_mbr().replace(
            r#""efi": null,"#,
            &format!(r#""efi": null, "initramfs": {{"generator": "initramfs-tools"{extra}}},"#),
        )
    };
    let wrapped = format!(
        "chroot /mnt/bko-target sh -c {}\n",
        shell_quote(UPDATE_INITRAMFS_RESUME)
    );
    let plain = "chroot /mnt/bko-target update-initramfs -u -k all\n";
    for (extra, want) in [
        ("", &wrapped),
        (r#", "resume": null"#, &wrapped),
        (r#", "resume": "auto""#, &wrapped),
        (
            r#", "resume": "UUID=5e5e5e5e-0000-4000-8000-000000000002""#,
            &plain.to_string(),
        ),
        (r#", "resume": "none""#, &plain.to_string()),
    ] {
        let bt = text(built_from(&it(extra), &[]).stage(Stage::Boot));
        assert!(bt.contains(want.as_str()), "{extra}: {bt}");
    }
    // A swap file, or no swap: nothing for the hook to pick.
    let file = it("").replace(
        r#""spec": "UUID=5e5e5e5e-0000-4000-8000-000000000002", "file": "none""#,
        r#""spec": "/swap.img", "file": "none""#,
    );
    assert!(text(built_from(&file, &[]).stage(Stage::Boot)).contains(plain));
    let eos = sample::bios_mbr()
        .replace(r#""id": "debian", "version_id": "13""#, r#""id": "endeavouros""#)
        .replace(r#""efi": null,"#, r#""efi": null, "initramfs": {"generator": "dracut"}, "packages": {"eos-dracut": "1.7-1"},"#);
    assert!(
        text(built_from(&eos, &[]).stage(Stage::Boot)).contains(&format!(
            "chroot /mnt/bko-target sh -c {}\n",
            shell_quote(DRACUT_REBUILD_RESUME)
        ))
    );
    let eos = eos.replace(
        r#""spec": "UUID=5e5e5e5e-0000-4000-8000-000000000002", "file": "none""#,
        r#""spec": "/swap/swapfile", "file": "none""#,
    );
    assert!(
        text(built_from(&eos, &[]).stage(Stage::Boot))
            .contains("chroot /mnt/bko-target dracut-rebuild\n")
    );
}

/// An initramfs-tools source whose swap is in a LUKS container of its own
/// (Linux Lite 8.2 on g3, 2026-12-19): the boot stage's update-initramfs
/// runs inside `CRYPT_SWAPS_VIEW`, given the container's crypttab name,
/// with or without `UPDATE_INITRAMFS_RESUME`; the plan says why.  No such
/// container, or another generator: the command as it was.
#[test]
fn initramfs_tools_keeps_a_luks_swaps_line() {
    let name = "luks-c5c5c5c5-0000-4000-8000-000000000005";
    let view = |inner: &str| {
        format!(
            "sh -c {} sh /mnt/bko-target {name} -- {inner}\n",
            shell_quote(CRYPT_SWAPS_VIEW)
        )
    };
    let resume = format!(
        "chroot /mnt/bko-target sh -c {}",
        shell_quote(UPDATE_INITRAMFS_RESUME)
    );
    let plain = "chroot /mnt/bko-target update-initramfs -u -k all";
    for (extra, inner) in [
        ("", resume.as_str()),
        (r#", "resume": "auto""#, resume.as_str()),
        (r#", "resume": "none""#, plain),
        (
            r#", "resume": "UUID=5e5e5e5e-0000-4000-8000-000000000002""#,
            plain,
        ),
    ] {
        let b = built_from(&luks_swap("initramfs-tools", extra), &[]);
        let bt = text(b.stage(Stage::Boot));
        let want = view(inner);
        let at = bt.find(&want).unwrap_or_else(|| panic!("{extra}: {bt}"));
        assert!(
            bt[..at].ends_with("# a remade image set without that line is a warning\n"),
            "{extra}: {bt}"
        );
        assert!(
            bt.contains(&format!("# initramfs-tools: {name} (LUKS, a swap, in crypttab): cryptsetup's hook gives an image the resume device's line in cryptroot/crypttab, from RESUME, else from /proc/swaps")),
            "{bt}"
        );
        // Once, and its warnings reach the terminal.
        assert_eq!(bt.matches("update-initramfs -u -k all").count(), 1, "{bt}");
        let c = b
            .stage(Stage::Boot)
            .iter()
            .find(|c| c.argv.get(2).is_some_and(|a| a == CRYPT_SWAPS_VIEW))
            .unwrap();
        assert!(c.warns);
        assert!(!c.key_step);
    }
    // No LUKS swap: the commands are today's (initramfs_resume_kept).
    let keyfile = sample::luks_keyfile().replacen(
        r#""efi": null,"#,
        r#""efi": null, "initramfs": {"generator": "initramfs-tools"},"#,
        1,
    );
    let bt = text(built_from(&keyfile, &[]).stage(Stage::Boot));
    assert!(bt.contains(&format!("{resume}\n")), "{bt}");
    assert!(!bt.contains("CRYPT") && !bt.contains("/proc/swaps"), "{bt}");
    // The swap LV of LVM on LUKS: its container is the PV's, not a swap.
    let lvm = sample::fittable_lvm(true).replacen(
        r#""efi": null,"#,
        r#""efi": null, "initramfs": {"generator": "initramfs-tools"},"#,
        1,
    );
    assert!(!text(built_from(&lvm, &[]).stage(Stage::Boot)).contains("/proc/swaps"));
    // dracut's hosts don't run cryptsetup's hook.
    for g in ["dracut", "booster", "mkinitcpio"] {
        let bt = text(built_from(&luks_swap(g, ""), &[]).stage(Stage::Boot));
        assert!(!bt.contains("/proc/swaps"), "{g}: {bt}");
    }
}

#[test]
fn arch_and_fedora_boot_tools() {
    let arch = sample::bios_mbr()
        .replace(r#""id": "debian", "version_id": "13""#, r#""id": "arch""#)
        .replace(
            r#""efi": null,"#,
            r#""efi": null, "initramfs": {"generator": "mkinitcpio"},"#,
        );
    let bt = text(built_from(&arch, &[]).stage(Stage::Boot));
    assert!(
        bt.contains("chroot /mnt/bko-target mkinitcpio -P\n"),
        "{bt}"
    );
    assert!(
        bt.contains("chroot /mnt/bko-target grub-install --target=i386-pc /dev/vdb\n"),
        "{bt}"
    );
    assert!(
        bt.contains("chroot /mnt/bko-target env LANG=C grub-mkconfig -o /boot/grub/grub.cfg\n"),
        "{bt}"
    );
    let fedora = sample::bios_mbr()
        .replace(
            r#""id": "debian", "version_id": "13""#,
            r#""id": "fedora", "version_id": "44""#,
        )
        // This bko-holt's dump: its package list is the source's own
        // (`foreign_package_list`).
        .replace(r#""boot": {"#, r#""boot": {"package_db": "rpm", "#)
        .replace(
            r#""efi": null,"#,
            r#""efi": null, "initramfs": {"generator": "dracut"},"#,
        )
        .replace(
            r#""grub": {"debconf""#,
            r#""grub": {"dir": "/boot/grub2", "debconf""#,
        );
    let bt = text(built_from(&fedora, &[]).stage(Stage::Boot));
    assert!(bt.contains("dracut --force --kver"), "{bt}");
    assert!(!bt.contains("--regenerate-all"), "{bt}");
    assert!(bt.contains("[ -d \"$k/kernel\" ] || continue"), "{bt}");
    assert!(
        bt.contains("chroot /mnt/bko-target grub2-install --target=i386-pc /dev/vdb\n"),
        "{bt}"
    );
    assert!(
        bt.contains("chroot /mnt/bko-target env LANG=C grub2-mkconfig -o /boot/grub2/grub.cfg\n"),
        "{bt}"
    );
    assert!(bt.contains("setfiles \"$f\" /boot"), "{bt}");
    assert!(
        bt.contains("mount --bind /mnt/bko-target/usr/bin/true /mnt/bko-target/usr/bin/os-prober"),
        "{bt}"
    );
    let eos = sample::bios_mbr()
        .replace(r#""id": "debian", "version_id": "13""#, r#""id": "endeavouros""#)
        .replace(r#""efi": null,"#, r#""efi": null, "initramfs": {"generator": "dracut"}, "packages": {"eos-dracut": "1.7-1"},"#);
    let bt = text(built_from(&eos, &[]).stage(Stage::Boot));
    assert!(
        bt.contains(&format!(
            "chroot /mnt/bko-target sh -c {}\n",
            shell_quote(DRACUT_REBUILD_RESUME)
        )) && !bt.contains("--regenerate-all"),
        "{bt}"
    );
    let garuda = sample::bios_mbr()
        .replace(r#""id": "debian", "version_id": "13""#, r#""id": "garuda""#)
        .replace(r#""efi": null,"#, r#""efi": null, "initramfs": {"generator": "dracut"}, "packages": {"garuda-dracut-support": "1.6.0-2"},"#);
    let bt = text(built_from(&garuda, &[]).stage(Stage::Boot));
    assert!(
        bt.contains(&format!(
            "chroot /mnt/bko-target sh -c {}\n",
            shell_quote(DRACUT_REBUILD_RESUME)
        )) && !bt.contains("--regenerate-all")
            && !bt.contains("--kver"),
        "{bt}"
    );
    let alpine = sample::bios_mbr()
        .replace(
            r#""id": "debian", "version_id": "13""#,
            r#""id": "alpine", "version_id": "3.24.3""#,
        )
        .replace(
            r#""efi": null,"#,
            r#""efi": null, "initramfs": {"generator": "mkinitfs"},"#,
        );
    let bt = text(built_from(&alpine, &[]).stage(Stage::Boot));
    assert!(bt.contains("mkinitfs"), "{bt}");
    assert!(
        bt.contains("chroot /mnt/bko-target env LANG=C grub-mkconfig -o /boot/grub/grub.cfg\n"),
        "{bt}"
    );
    let prebuilt = arch.replace(r#""generator": "mkinitcpio""#, r#""generator": "prebuilt""#);
    let bt = text(built_from(&prebuilt, &[]).stage(Stage::Boot));
    assert!(
        !bt.contains("mkinitcpio") && !bt.contains("update-initramfs"),
        "{bt}"
    );
}

/// Host-only dracut records the root's mount options (rootflags=), so
/// the boot stage remounts the target's / with the source's atime
/// options first: atime with relatime or strictatime (which undoes a
/// ZFS dataset's noatime too), noatime as it was.  Not for another
/// generator, nor without the source's / in the dump's mounts.
#[test]
fn dracut_root_gets_the_source_atime_options() {
    let with = |opts: &str, generator: &str| {
        sample::bios_mbr()
            .replace(r#""id": "debian", "version_id": "13""#, r#""id": "fedora", "version_id": "44""#)
            // This bko-holt's dump: its package list is the source's own
            // (`foreign_package_list`).
            .replace(r#""boot": {"#, r#""boot": {"package_db": "rpm", "#)
            .replace(r#""efi": null,"#, &format!(r#""efi": null, "initramfs": {{"generator": "{generator}"}},"#))
            .replace(r#""grub": {"debconf""#, r#""grub": {"dir": "/boot/grub2", "debconf""#)
            .replace(r#""mounts": [],"#, &format!(r#""mounts": [{{"target": "/", "source": "/dev/vda3", "fstype": "btrfs", "root": "/@rootfs", "options": "{opts}", "super_options": "rw,space_cache=v2,subvolid=256,subvol=/@rootfs"}}],"#))
    };
    for (opts, want) in [
        ("rw,nodev,relatime", "remount,atime,relatime"),
        ("rw,noatime", "remount,noatime"),
        ("rw", "remount,atime,strictatime"),
        (
            "rw,relatime,nodiratime",
            "remount,atime,relatime,nodiratime",
        ),
    ] {
        let bt = text(built_from(&with(opts, "dracut"), &[]).stage(Stage::Boot));
        let remount = bt
            .find(&format!("mount -o {want} /mnt/bko-target\n"))
            .unwrap_or_else(|| panic!("{opts}: {bt}"));
        let dracut = bt.find("dracut --force --kver").expect(&bt);
        let rbind = bt.find("mount --rbind").expect(&bt);
        assert!(remount < rbind && rbind < dracut, "{bt}");
    }
    let bt = text(built_from(&with("rw,noatime", "mkinitcpio"), &[]).stage(Stage::Boot));
    assert!(!bt.contains("remount"), "{bt}");
    let bt = text(
        built_from(
            &sample::bios_mbr().replace(
                r#""efi": null,"#,
                r#""efi": null, "initramfs": {"generator": "dracut"},"#,
            ),
            &[],
        )
        .stage(Stage::Boot),
    );
    assert!(!bt.contains("remount"), "{bt}");
}

/// Chimera: Debian's initramfs-tools, without debconf or update-grub's
/// Debian side; GRUB by grub-PLATFORM packages and grub-mkconfig.  What
/// runs in the chroot runs on FreeBSD's userland (chimerautils).
#[test]
fn chimera_boot_tools() {
    let initramfs = &format!(
        "chroot /mnt/bko-target sh -c {}\n",
        shell_quote(UPDATE_INITRAMFS_RESUME)
    );
    let bios = sample::bios_mbr()
        .replace(r#""id": "debian", "version_id": "13""#, r#""id": "chimera""#)
        .replace(r#""efi": null,"#, r#""efi": null, "initramfs": {"generator": "initramfs-tools"}, "packages": {"grub": "2.14-r1", "grub-i386-pc": "2.14-r1", "initramfs-tools": "0.148.3-r2"},"#)
        .replace(r#""grub": {"debconf": {"grub-pc/install_devices": "/dev/disk/by-id/virtio-x"}}"#, r#""grub": {"dir": "/boot/grub", "debconf": null}"#);
    let b = built_from(&bios, &[]);
    let bt = text(b.stage(Stage::Boot));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(bt.contains(initramfs.as_str()), "{bt}");
    // The disk whose MBR holds GRUB, with no debconf to name it.
    assert!(
        bt.contains("chroot /mnt/bko-target grub-install --target=i386-pc /dev/vdb\n"),
        "{bt}"
    );
    assert!(
        bt.contains("chroot /mnt/bko-target env LANG=C grub-mkconfig -o /boot/grub/grub.cfg\n"),
        "{bt}"
    );
    assert!(!bt.contains("update-grub") && !bt.contains("dpkg"), "{bt}");
    // No debconf, so no note sends the user to dpkg-reconfigure.
    assert!(
        !b.notes
            .iter()
            .any(|n| n.contains("debconf") || n.contains("dpkg")),
        "{:?}",
        b.notes
    );
    let uefi = bios
        .replace(r#""firmware": {"mode": "bios"}"#, r#""firmware": {"mode": "uefi"}"#)
        .replace(r#""loader": {"name": "grub", "firmware": "bios", "via_shim": false}"#, r#""loader": {"name": "grub", "firmware": "uefi", "via_shim": false, "package": "grub-x86_64-efi"}"#)
        .replace(r#""efi": null,"#, r#""efi": {"entries": [], "boot_order": []}, "esps": [{"device": "vda1", "mounted_at": "/boot/efi", "contents": {"files": [{"path": "EFI/chimera/grubx64.efi"}]}}],"#);
    let b = built_from(&uefi, &[]);
    let ut = text(b.stage(Stage::Boot));
    assert!(ut.contains("chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=chimera --no-nvram\n"), "{ut}");
    assert!(
        ut.contains("chroot /mnt/bko-target env LANG=C grub-mkconfig -o /boot/grub/grub.cfg\n"),
        "{ut}"
    );
    assert!(ut.contains(initramfs.as_str()), "{ut}");
    assert!(!ut.contains("gen-systemd-boot"), "{ut}");
    // UEFI with systemd-boot (chimera-uefi): the ESP as /boot; bootctl
    // reinstalls it, and gen-systemd-boot remakes the entries after the
    // initramfs, as Chimera's kernel hook does.
    let sd = bios
        .replace(r#""firmware": {"mode": "bios"}"#, r#""firmware": {"mode": "uefi"}"#)
        .replace(r#""loader": {"name": "grub", "firmware": "bios", "via_shim": false}"#, r#""loader": {"name": "systemd-boot", "firmware": "uefi", "via_shim": false, "package": "systemd-boot"}"#)
        .replace(r#""grub": "2.14-r1", "grub-i386-pc": "2.14-r1""#, r#""systemd-boot": "256.11-r5", "systemd-boot-efi": "256.11-r5""#)
        .replace(r#""efi": null,"#, r#""efi": {"entries": [], "boot_order": []}, "esps": [{"device": "vda1", "mounted_at": "/boot", "contents": {"files": [{"path": "EFI/systemd/systemd-bootx64.efi"}, {"path": "EFI/BOOT/BOOTX64.EFI"}]}}],"#);
    let b = built_from(&sd, &[]);
    let st = text(b.stage(Stage::Boot));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let gen_sd = "chroot /mnt/bko-target sh -c 'gen-systemd-boot; r=$?; [ \"$r\" -ne 1 ] || { echo '\\''gen-systemd-boot: warning: it made no entries (disabled, or bootctl says systemd-boot is not installed); the restored ones stay'\\'' >&2; r=0; }; exit \"$r\"'\n";
    let initramfs = st.find(initramfs.as_str()).expect(&st);
    let bootctl = st
        .find("chroot /mnt/bko-target bootctl install --no-variables\n")
        .expect(&st);
    let made = st.find(gen_sd).expect(&st);
    assert!(initramfs < made && bootctl < made, "{st}");
    assert_eq!(st.matches("gen-systemd-boot;").count(), 1, "{st}");
    assert!(!st.contains("grub"), "{st}");
    // gen-systemd-boot's exit status: 0 and 1 (made nothing) succeed,
    // with a warning for 1; the rest fail, with their own status.
    let c = b
        .stage(Stage::Boot)
        .iter()
        .find(|c| c.argv.iter().any(|a| a.starts_with("gen-systemd-boot;")))
        .unwrap()
        .clone();
    assert!(c.warns);
    let script = c.argv[4].replace("gen-systemd-boot;", "f() { return \"$1\"; }; f \"$0\";");
    for (rc, want) in [(0, 0), (1, 0), (2, 2), (69, 69), (127, 127)] {
        let o = std::process::Command::new("sh")
            .args(["-c", &script, &rc.to_string()])
            .output()
            .unwrap();
        assert_eq!(o.status.code(), Some(want), "{rc}");
        assert_eq!(
            String::from_utf8_lossy(&o.stderr).contains("warning: it made no entries"),
            rc == 1,
            "{rc}"
        );
    }
    // Only Chimera's: not without its systemd-boot package, and not on
    // another system whose systemd-boot package has no gen-systemd-boot
    // (Pop!_OS's, Debian's).
    let no_pkg = sd.replace(r#""systemd-boot": "256.11-r5", "#, "");
    assert!(!text(built_from(&no_pkg, &[]).stage(Stage::Boot)).contains("gen-systemd-boot"));
    let pop = sd.replace(
        r#""id": "chimera""#,
        r#""id": "pop", "version_id": "24.04""#,
    );
    let pt = text(built_from(&pop, &[]).stage(Stage::Boot));
    assert!(
        pt.contains("chroot /mnt/bko-target bootctl install --no-variables\n")
            && !pt.contains("gen-systemd-boot"),
        "{pt}"
    );
    // No GNU-only option in what runs on the target's own tools.
    for l in bt
        .lines()
        .chain(ut.lines())
        .chain(st.lines())
        .filter(|l| l.starts_with("chroot "))
    {
        for gnu in [
            "stat -c",
            "sed -i",
            "df --output",
            "df -B",
            "date -d",
            "cp --",
            "sort -V",
            "readlink -e",
            "tac ",
        ] {
            assert!(!l.contains(gnu), "{gnu} in {l}");
        }
    }
}

/// Alpine onto NVMe or an SD card: the boot stage adds the disk's mkinitfs
/// feature (load/mkinitfs.rs), on the disks restored onto, not the source's;
/// any other target keeps the step as it was, and no other distribution has
/// it.
#[test]
fn mkinitfs_feature_only_for_the_target_disk() {
    let alpine = sample::bios_mbr()
        .replace(
            r#""id": "debian", "version_id": "13""#,
            r#""id": "alpine", "version_id": "3.24.3""#,
        )
        .replace(
            r#""efi": null,"#,
            r#""efi": null, "initramfs": {"generator": "mkinitfs"},"#,
        );
    let boot = |json: &str, target: &str| {
        let l = Layout::from_json(crate::json::parse(json).unwrap()).unwrap();
        let o = match crate::load::parse_args(&["l.json".to_string()]).unwrap() {
            crate::load::Parsed::Run(o) => o,
            _ => unreachable!(),
        };
        let m = Mapping {
            pairs: vec![("vda".into(), target.into())],
            ..Mapping::default()
        };
        text(build(&l, &o, &m).stage(Stage::Boot))
    };
    let plain = "chroot /mnt/bko-target sh -c 'for k in /lib/modules/*; do mkinitfs \"${k##*/}\" || exit; done'\n";
    for t in ["vdb", "sda"] {
        let b = boot(&alpine, t);
        assert!(
            b.contains(plain) && !b.contains("add nvme") && !b.contains("add mmc"),
            "{b}"
        );
    }
    let b = boot(&alpine, "nvme0n1");
    assert!(
        b.contains("add nvme; for k in") && !b.contains(plain) && !b.contains("add mmc"),
        "{b}"
    );
    let b = boot(&alpine, "mmcblk0");
    assert!(
        b.contains("add mmc; for k in") && !b.contains("add nvme"),
        "{b}"
    );
    assert!(!boot(&sample::bios_mbr(), "nvme0n1").contains("mkinitfs"));
}

/// The hibernation note is for a swap file with resume_offset= only: a
/// swap file without it (neon24's /swapfile) says nothing (audit rewrite-5).
#[test]
fn no_hibernation_note_without_resume_offset() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/neon24/src.json"
    ))
    .unwrap();
    assert!(j.contains(r#""file": "/swapfile""#));
    let b = built_from(&j, &["--repo", "/r", "--snapshot", "latest:/mnt/src"]);
    assert!(
        !b.notes.iter().any(|n| n.contains("resume_offset")),
        "{:?}",
        b.notes
    );
    let omarchy = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/omarchy/src.json"
    ))
    .unwrap();
    let b = built_from(&omarchy, &["--repo", "/r", "--snapshot", "latest:/mnt/src"]);
    assert!(
        b.notes.iter().any(|n| n.starts_with(
            "hibernation: the source hibernates into its swap file (/swap/swapfile; resume_offset=1625636 on its kernel command line)"
        ) && n.contains("btrfs inspect-internal map-swapfile -r /swap/swapfile")),
        "{:?}",
        b.notes
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
}

/// A dump by older holt kept /proc/cmdline's trailing newline on its last
/// word, so `storage.resume_offset` could read "1625636\n": the hibernation
/// note trims it and reads as it does for a fresh dump, with no line break.
#[test]
fn hibernation_note_trims_an_old_dumps_resume_offset_newline() {
    let omarchy = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/omarchy/src.json"
    ))
    .unwrap();
    let fresh = r#""resume_offset": "1625636""#;
    assert!(omarchy.contains(fresh));
    let old = omarchy.replace(fresh, r#""resume_offset": "1625636\n""#);
    assert_ne!(old, omarchy);
    let note = |j: &str| {
        let b = built_from(j, &["--repo", "/r", "--snapshot", "latest:/mnt/src"]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        b.notes
            .into_iter()
            .find(|n| n.starts_with("hibernation:"))
            .expect("a hibernation note")
    };
    let (old_note, fresh_note) = (note(&old), note(&omarchy));
    assert!(!old_note.contains('\n'), "{old_note:?}");
    assert!(
        old_note.contains("(/swap/swapfile; resume_offset=1625636 on its kernel command line)"),
        "{old_note:?}"
    );
    assert_eq!(old_note, fresh_note);
}

/// Audit rewrite-5: the restore writes the swap file anew, so it is at
/// another offset, and the restored command line's `resume_offset`= (omarchy
/// hibernates into /swap/swapfile) points at the old one.  Load must write
/// the new offset or say that it didn't; --reformat refuses for this reason.
#[test]
fn audit_rewrite5_a_moved_swap_files_resume_offset_is_not_ignored() {
    use crate::json::Value;
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/omarchy/src.json"
    ))
    .unwrap();
    let v = crate::json::parse(&j).unwrap();
    assert_eq!(
        v.at(&["boot", "cmdline", "storage", "resume_offset"])
            .and_then(Value::as_str),
        Some("1625636")
    );
    assert_eq!(
        (
            v.at(&["storage", "swaps", "0", "file"])
                .and_then(Value::as_str),
            v.at(&["storage", "swaps", "0", "type"])
                .and_then(Value::as_str)
        ),
        (Some("/swap/swapfile"), Some("file"))
    );
    let b = built_from(&j, &["--repo", "/r", "--snapshot", "latest:/mnt/src"]);
    assert!(
        !b.stage(Stage::Restore).is_empty() && !b.stage(Stage::Boot).is_empty(),
        "{:?}",
        b.problems
    );
    let cmds: String = Stage::ALL.iter().map(|s| text(b.stage(*s))).collect();
    let said =
        format!("{}\n{}\n{cmds}", b.notes.join("\n"), b.problems.join("\n")).to_ascii_lowercase();
    assert!(
        [
            "resume_offset",
            "resume-offset",
            "resume offset",
            "hibernat"
        ]
        .iter()
        .any(|w| said.contains(w)),
        "no command, note or problem speaks of resume_offset=1625636\nproblems: {:?}\nnotes:\n{}\nboot stage:\n{}",
        b.problems,
        b.notes.join("\n"),
        text(b.stage(Stage::Boot))
    );
}

/// r2bugreport-4: an old dump (no `boot.package_db`) of an rpm-family
/// system whose package list has none of the names an rpm database of the
/// family records (read from dpkg's or pacman's database, installed beside
/// rpm's) is refused before anything is written.  The corpus's own dumps,
/// an old dump of a machine whose kernel flavour the list didn't record
/// then (openSUSE's kernel-default-base or kernel-longterm, EL's
/// kernel-64k-core, Mageia's kernel-linus-latest), the same dump made by
/// this bko-holt, and PCLinuxOS's are not.
#[test]
fn an_old_dumps_foreign_package_list_is_refused() {
    const WHY: &str = "the dump's package list (boot.packages) has none of the packages ";
    let read = |g: &str| {
        crate::json::parse(
            &std::fs::read_to_string(format!(
                "{}/tests/corpus/{g}/src.json",
                env!("CARGO_MANIFEST_DIR")
            ))
            .unwrap(),
        )
        .unwrap()
    };
    let why = |v: &Value| {
        built_from(&v.compact(), &[])
            .problems
            .into_iter()
            .filter(|p| p.starts_with(WHY))
            .collect::<Vec<_>>()
    };
    let with = |v: &Value, names: &[&str]| {
        let mut v = v.clone();
        let mut o = crate::json::Obj::new();
        for n in names {
            o = o.set(n, "1-1");
        }
        v.at_mut(&["boot"]).unwrap().put("packages", o.build());
        v
    };
    let without = |v: &Value, names: &[&str]| {
        let mut v = v.clone();
        if let Some(Value::Obj(o)) = v.at_mut(&["boot", "packages"]) {
            o.retain(|(k, _)| !names.contains(&k.as_str()));
        }
        v
    };
    let kernels = [
        "kernel-core",
        "kernel-modules",
        "kernel-default",
        "kernel-desktop-latest",
    ];
    for (g, flavour) in [
        ("fedora44-uefi", "kernel-rt-core"),
        ("rocky10", "kernel-64k-core"),
        ("leap16", "kernel-default-base"),
        ("tumbleweed", "kernel-longterm"),
        ("mageia10", "kernel-linus-latest"),
    ] {
        let v = read(g);
        assert_eq!(why(&v), Vec::<String>::new(), "{g}");
        // No name, under a generator still named (no dump wrote that: the
        // next test has the empty list as they did), or pacman's (Arch's
        // names): none of rpm's.
        for foreign in [&[][..], &["grub", "linux", "mkinitcpio", "e2fsprogs"][..]] {
            let w = why(&with(&v, foreign));
            assert_eq!(w.len(), 1, "{g} {foreign:?}: {w:?}");
            assert!(w[0].contains("dracut"), "{g}: {w:?}");
        }
        // An old dump of a machine with another kernel flavour: its list,
        // which didn't record that kernel then, is rpm's all the same.
        assert_eq!(why(&without(&v, &kernels)), Vec::<String>::new(), "{g}");
        let mut other = without(&v, &kernels);
        other
            .at_mut(&["boot", "packages"])
            .unwrap()
            .put(flavour, "1-1");
        assert_eq!(why(&other), Vec::<String>::new(), "{g} {flavour}");
        assert_eq!(
            why(&with(&v, &[flavour])),
            Vec::<String>::new(),
            "{g} {flavour}"
        );
        // The same empty list from this bko-holt's dump, which says where
        // it came from: the source's own.
        let mut new = with(&v, &[]);
        new.at_mut(&["boot"]).unwrap().put("package_db", "rpm");
        assert_eq!(why(&new), Vec::<String>::new(), "{g}");
    }
    // Every kernel flavour of the family is a name the list records now.
    for k in [
        "kernel-core",
        "kernel-64k-core",
        "kernel-rt-core",
        "kernel-debug-core",
        "kernel-modules",
        "kernel-default",
        "kernel-default-base",
        "kernel-longterm",
        "kernel-64kb",
        "kernel-rt",
        "kernel-kvmsmall",
        "kernel-desktop-latest",
        "kernel-server-latest",
        "kernel-linus-latest",
    ] {
        assert!(crate::boot::PACKAGES.contains(&k), "{k}");
    }
    // PCLinuxOS's old dumps are left out; ostree and transactional systems
    // remake no initramfs.
    for g in ["pclinuxos", "kinoite44", "microos"] {
        let v = read(g);
        assert_eq!(why(&with(&v, &[])), Vec::<String>::new(), "{g}");
    }
}

/// 06.4 (the user, 2026-12-22) for the dumps r2bugreport-4 guards: an old
/// dump (no `boot.package_db`) whose package list is empty, because `rpm -qa`
/// failed or an empty dpkg database was read before rpm's, plans as with its
/// list, with dracut assumed and a note that says so.  Still refused, with
/// nothing assumed: the empty list of a source that had an update-initramfs
/// (Debian's tool would remake the images), another package manager's names
/// with the generator they gave, and a new dump that couldn't read rpm's
/// database and found no generator's program.
#[test]
fn an_old_dumps_empty_package_list_gets_dracut() {
    const NOTE: &str = "WARNING: the backup's package list is empty: the initramfs is made again with dracut, this system's own tool; if the source had no dracut, the boot stage fails";
    const FOREIGN: &str = "the dump's package list (boot.packages) has none of the packages ";
    let plan = |v: &Value| built_from(&v.compact(), &[]);
    let stages = |b: &Built| {
        b.stages
            .iter()
            .map(|(s, c)| format!("{s:?}\n{}", text(c)))
            .collect::<Vec<_>>()
    };
    let sorted = |mut n: Vec<String>| {
        n.sort();
        n
    };
    // V's dump as one of then with the package names NAMES, which gave it
    // GENERATOR; its loader is known without a package.
    let old = |v: &Value, names: &[&str], generator: Option<&str>| {
        let mut v = v.clone();
        let mut list = crate::json::Obj::new();
        for n in names {
            list = list.set(n, "1-1");
        }
        let boot = v.at_mut(&["boot"]).unwrap();
        if let Value::Obj(o) = &mut *boot {
            o.retain(|(k, _)| k != "package_db");
        }
        boot.put("packages", list.build());
        boot.at_mut(&["initramfs"])
            .unwrap()
            .put("generator", generator.map_or(Value::Null, Value::from));
        boot.at_mut(&["loader"])
            .unwrap()
            .put("package", Value::Null);
        v
    };
    for g in [
        "fedora44-uefi",
        "rocky10",
        "leap16",
        "tumbleweed",
        "mageia10",
    ] {
        let v = corpus_value(g);
        let listed = plan(&v);
        assert_eq!(listed.problems, Vec::<String>::new(), "{g}");
        assert!(
            text(listed.stage(Stage::Boot)).contains("dracut --force"),
            "{g}"
        );
        let mut notes = listed.notes.clone();
        notes.push(NOTE.to_string());

        let empty = old(&v, &[], None);
        // The same from a dump that has `package_db`, made before a failed
        // `rpm -qa` left the list out.
        let mut with_db = empty.clone();
        with_db.at_mut(&["boot"]).unwrap().put("package_db", "rpm");
        for (what, v) in [("old", &empty), ("with package_db", &with_db)] {
            let b = plan(v);
            assert_eq!(b.problems, Vec::<String>::new(), "{g}, {what}");
            assert_eq!(stages(&b), stages(&listed), "{g}, {what}");
            assert_eq!(
                sorted(b.notes.clone()),
                sorted(notes.clone()),
                "{g}, {what}"
            );
        }

        let refused = |v: &Value, why: &str| {
            let b = plan(v);
            assert_eq!(b.problems.len(), 1, "{g}: {:?}", b.problems);
            assert!(b.problems[0].contains(why), "{g}: {:?}", b.problems);
            assert!(!b.notes.iter().any(|n| n == NOTE), "{g}: {:?}", b.notes);
            let boot = text(b.stage(Stage::Boot));
            for tool in ["dracut --force", "update-initramfs", "mkinitcpio"] {
                assert!(!boot.contains(tool), "{g}, {why}: {tool} in {boot}");
            }
        };
        let mut debians_tool = empty.clone();
        debians_tool
            .at_mut(&["boot", "initramfs"])
            .unwrap()
            .put("update_initramfs", true);
        refused(&debians_tool, FOREIGN);
        for (names, generator) in [
            (&["e2fsprogs"][..], None),
            (
                &["grub-common", "initramfs-tools", "linux-image-amd64"][..],
                Some("initramfs-tools"),
            ),
            (
                &["grub", "linux", "mkinitcpio", "e2fsprogs"][..],
                Some("mkinitcpio"),
            ),
        ] {
            refused(&old(&v, names, generator), FOREIGN);
        }
        let mut unread = with_db.clone();
        let boot = unread.at_mut(&["boot"]).unwrap();
        if let Value::Obj(o) = &mut *boot {
            o.retain(|(k, _)| k != "packages");
        }
        boot.put("packages_error", "`rpm -qa` failed");
        refused(
            &unread,
            "(the dump couldn't read the package list: `rpm -qa` failed)",
        );
    }
}
