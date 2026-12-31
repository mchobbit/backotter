//! Tests of commands/initramfs.rs: how the boot stage makes the initramfs
//! again, with each system's own tool, and the resume device in it.

use super::{
    NO_ENTRIES, at_mut, bios_system, boot_text, built_from, built_on, corpus, corpus_json, err_of,
    esp_files, json, luks_swap, notes_of, set, set_os, swapped, text, unset,
};
use crate::json::{Obj, Value};
use crate::load::commands::scripts::{
    CRYPT_SWAPS_VIEW, DRACUT_REBUILD_RESUME, UPDATE_INITRAMFS_RESUME,
};
use crate::load::layout::sample;
use crate::load::{Stage, shell_quote};
use std::process::Command;

// Steps of a boot stage, as `boot_text` has them.

const UPDATE_INITRAMFS: &str = "chroot /mnt/bko-target update-initramfs -u -k all";
const GRUB_MKCONFIG: &str =
    "chroot /mnt/bko-target env LANG=C grub-mkconfig -o /boot/grub/grub.cfg\n";
const BIOS_GRUB_ON_VDB: &str = "chroot /mnt/bko-target grub-install --target=i386-pc /dev/vdb\n";

/// SCRIPT run by sh in the target.
fn in_the_target(script: &str) -> String {
    format!("chroot /mnt/bko-target sh -c {}", shell_quote(script))
}

const DEBIAN: (&str, &str) = ("debian", "13");

/// `EndeavourOS` or Garuda, whose PACKAGE has dracut-rebuild.
fn with_dracut_rebuild(os: &str, package: &str, version: &str) -> Value {
    let mut v = bios_system((os, ""), "dracut");
    let packages = json(&format!(r#"{{"{package}": "{version}"}}"#));
    set(&mut v, "boot.packages", packages);
    v
}

fn endeavouros() -> Value {
    with_dracut_rebuild("endeavouros", "eos-dracut", "1.7-1")
}

/// Fedora 44 with the initramfs of GENERATOR.
fn fedora(generator: &str) -> Value {
    let mut v = bios_system(("fedora", "44"), generator);
    // This bko-holt's dump: its package list is the source's own
    // (`foreign_package_list`).
    set(&mut v, "boot.package_db", "rpm");
    set(&mut v, "boot.grub.dir", "/boot/grub2");
    v
}

// The resume device: a generator that picks it from this machine's swap would
// take the rescue's, so it is kept.

const SWAPS_UUID: &str = "UUID=5e5e5e5e-0000-4000-8000-000000000002";

/// RESUME in initramfs-tools's conf: unset or auto, its hook picks a swap
/// device.
#[test]
fn update_initramfs_keeps_the_resume_device() {
    // autorewritten
    let kept = in_the_target(UPDATE_INITRAMFS_RESUME);
    let absent = bios_system(DEBIAN, "initramfs-tools");
    let with = |resume: Value| {
        let mut v = absent.clone();
        set(&mut v, "boot.initramfs.resume", resume);
        v
    };
    for (v, want) in [
        (&absent, &*kept),
        (&with(Value::Null), &kept),
        (&with("auto".into()), &kept),
        (&with(SWAPS_UUID.into()), UPDATE_INITRAMFS),
        (&with("none".into()), UPDATE_INITRAMFS),
    ] {
        let boot = boot_text(&built_from(v, &[]));
        let resume = v.at(&["boot", "initramfs"]);
        assert_has!(boot, format!("{want}\n"), "{resume:?}");
    }
    // A swap file, or no swap: nothing for the hook to pick.
    let mut swap_file = absent;
    set(&mut swap_file, "storage.fstab.2.spec", "/swap.img");
    let boot = boot_text(&built_from(&swap_file, &[]));
    assert_has!(boot, format!("{UPDATE_INITRAMFS}\n"));
}

#[test]
fn dracut_rebuild_keeps_the_resume_device() {
    let mut v = endeavouros();
    let kept = in_the_target(DRACUT_REBUILD_RESUME) + "\n";
    assert_has!(boot_text(&built_from(&v, &[])), kept);
    set(&mut v, "storage.fstab.2.spec", "/swap/swapfile");
    assert_has!(
        boot_text(&built_from(&v, &[])),
        "chroot /mnt/bko-target dracut-rebuild\n"
    );
}

/// An initramfs-tools source whose swap is in a LUKS container of its own
/// (Linux Lite 8.2 on g3, 2026-12-19): update-initramfs runs inside
/// `CRYPT_SWAPS_VIEW`, given the container's crypttab name, with or without
/// `UPDATE_INITRAMFS_RESUME`; the plan says why.
#[test]
fn initramfs_tools_keeps_a_luks_swaps_line() {
    // autorewritten
    let name = "luks-c5c5c5c5-0000-4000-8000-000000000005";
    let resume = in_the_target(UPDATE_INITRAMFS_RESUME);
    let by_uuid = format!(r#", "resume": "{SWAPS_UUID}""#);
    for (extra, inner) in [
        ("", &*resume),
        (r#", "resume": "auto""#, &resume),
        (r#", "resume": "none""#, UPDATE_INITRAMFS),
        (&by_uuid, UPDATE_INITRAMFS),
    ] {
        let b = built_from(&luks_swap("initramfs-tools", extra), &[]);
        let boot = boot_text(&b);
        assert_has!(
            boot,
            format!(
                "# a remade image set without that line is a warning\nsh -c {} sh /mnt/bko-target {name} -- {inner}\n",
                shell_quote(CRYPT_SWAPS_VIEW)
            ),
            "{extra}"
        );
        assert_has!(
            boot,
            format!(
                "# initramfs-tools: {name} (LUKS, a swap, in crypttab): cryptsetup's hook gives an image the resume device's line in cryptroot/crypttab, from RESUME, else from /proc/swaps"
            ),
            "{extra}"
        );
        // Once, and its warnings reach the terminal.
        assert_eq!(boot.matches("update-initramfs -u -k all").count(), 1);
        let mut steps = b.stage(Stage::Boot).iter();
        let is_view = |a: &String| a == CRYPT_SWAPS_VIEW;
        let step = steps.find(|c| c.argv.get(2).is_some_and(is_view));
        let step = step.expect("the view");
        assert!(step.warns && !step.key_step, "{extra}");
    }
}

#[test]
fn update_initramfs_needs_no_view_without_a_luks_swap() {
    // autorewritten
    let with_tools = |dump: String| {
        let mut v = json(&dump);
        let initramfs = json(r#"{"generator": "initramfs-tools"}"#);
        set(&mut v, "boot.initramfs", initramfs);
        boot_text(&built_from(&v, &[]))
    };
    let boot = with_tools(sample::luks_keyfile());
    assert_has!(boot, in_the_target(UPDATE_INITRAMFS_RESUME) + "\n");
    assert_lacks!(boot, "CRYPT");
    assert_lacks!(boot, "/proc/swaps");
    // The swap LV of LVM on LUKS: its container is the PV's, not a swap.
    assert_lacks!(with_tools(sample::fittable_lvm(true)), "/proc/swaps");
    // The others don't run cryptsetup's hook.
    for generator in ["dracut", "booster", "mkinitcpio"] {
        let boot = boot_text(&built_from(&luks_swap(generator, ""), &[]));
        assert_lacks!(boot, "/proc/swaps", "{generator}");
    }
}

// Each system's tools.

#[test]
fn archs_mkinitcpio() {
    let boot = boot_text(&built_from(&bios_system(("arch", ""), "mkinitcpio"), &[]));
    assert_has!(boot, "chroot /mnt/bko-target mkinitcpio -P\n");
    assert_has!(boot, BIOS_GRUB_ON_VDB);
    assert_has!(boot, GRUB_MKCONFIG);
}

#[test]
fn a_prebuilt_initramfs_is_not_made_again() {
    let boot = boot_text(&built_from(&bios_system(("arch", ""), "prebuilt"), &[]));
    assert_lacks!(boot, "mkinitcpio");
    assert_lacks!(boot, "update-initramfs");
}

#[test]
fn fedoras_dracut_runs_for_each_kernel() {
    // autorewritten
    let boot = boot_text(&built_from(&fedora("dracut"), &[]));
    for want in [
        "dracut --force --kver",
        "[ -d \"$k/kernel\" ] || continue",
        "chroot /mnt/bko-target grub2-install --target=i386-pc /dev/vdb\n",
        "chroot /mnt/bko-target env LANG=C grub2-mkconfig -o /boot/grub2/grub.cfg\n",
        "setfiles \"$f\" /boot",
        "mount --bind /mnt/bko-target/usr/bin/true /mnt/bko-target/usr/bin/os-prober",
    ] {
        assert_has!(boot, want);
    }
    assert_lacks!(boot, "--regenerate-all");
}

#[test]
fn endeavouros_and_garuda_have_dracut_rebuild() {
    let garuda = with_dracut_rebuild("garuda", "garuda-dracut-support", "1.6.0-2");
    for v in [endeavouros(), garuda] {
        let boot = boot_text(&built_from(&v, &[]));
        assert_has!(boot, in_the_target(DRACUT_REBUILD_RESUME) + "\n");
        assert_lacks!(boot, "--regenerate-all");
        assert_lacks!(boot, "--kver");
    }
}

/// Host-only dracut records the root's mount options (rootflags=), so the
/// boot stage remounts the target's / with the source's atime options first:
/// atime with relatime or strictatime (which undoes a ZFS dataset's noatime
/// too), noatime as it was.
#[test]
fn dracut_root_gets_the_source_atime_options() {
    // autorewritten
    let mounted = |generator: &str, options: &str| {
        let mut v = fedora(generator);
        let mount = json(&format!(
            r#"[{{"target": "/", "source": "/dev/vda3", "fstype": "btrfs", "root": "/@rootfs", "options": "{options}", "super_options": "rw,space_cache=v2,subvolid=256,subvol=/@rootfs"}}]"#
        ));
        set(&mut v, "storage.mounts", mount);
        boot_text(&built_from(&v, &[]))
    };
    for (options, remounted) in [
        ("rw,nodev,relatime", "atime,relatime"),
        ("rw,noatime", "noatime"),
        ("rw", "atime,strictatime"),
        ("rw,relatime,nodiratime", "atime,relatime,nodiratime"),
    ] {
        let remount = format!("mount -o remount,{remounted} /mnt/bko-target\n");
        let boot = mounted("dracut", options);
        assert_order!(
            boot,
            [&*remount, "mount --rbind", "dracut --force --kver"],
            "{options}"
        );
        let (before, _) = boot.split_once(&remount).unwrap();
        assert_lacks!(before, "mount --rbind", "{options}");
    }
    assert_lacks!(mounted("mkinitcpio", "rw,noatime"), "remount");
    // Without the source's / in the dump's mounts.
    let boot = boot_text(&built_from(&bios_system(DEBIAN, "dracut"), &[]));
    assert_lacks!(boot, "remount");
}

const ALPINE: (&str, &str) = ("alpine", "3.24.3");

/// Onto `NVMe` or an SD card, the boot stage adds the disk's mkinitfs feature
/// (load/mkinitfs.rs): on the disks restored onto, not the source's.  Any
/// other target keeps the step as it was.
#[test]
fn alpines_mkinitfs_has_the_target_disks_feature() {
    // autorewritten
    let boot = |v: &Value, target: &str| boot_text(&built_on(v, &[("vda", target)], &[]));
    let alpine = bios_system(ALPINE, "mkinitfs");
    let each_kernel = "for k in /lib/modules/*; do mkinitfs \"${k##*/}\" || exit; done'\n";
    let plain = format!("chroot /mnt/bko-target sh -c '{each_kernel}");
    for target in ["vdb", "sda"] {
        let boot = boot(&alpine, target);
        assert_has!(boot, plain, "{target}");
        assert_has!(boot, GRUB_MKCONFIG, "{target}");
        assert_lacks!(boot, "add nvme", "{target}");
        assert_lacks!(boot, "add mmc", "{target}");
    }
    for (target, feature, other) in [("nvme0n1", "nvme", "mmc"), ("mmcblk0", "mmc", "nvme")] {
        let boot = boot(&alpine, target);
        assert_has!(boot, format!("add {feature}; {each_kernel}"), "{target}");
        assert_lacks!(boot, plain, "{target}");
        assert_lacks!(boot, format!("add {other}"), "{target}");
    }
    let debian = json(&sample::bios_mbr());
    assert_lacks!(boot(&debian, "nvme0n1"), "mkinitfs");
}

// Chimera: Debian's initramfs-tools, without debconf or update-grub's Debian
// side; GRUB by grub-PLATFORM packages and grub-mkconfig.

/// Chimera on BIOS.
fn chimera() -> Value {
    let mut v = bios_system(("chimera", ""), "initramfs-tools");
    let packages =
        r#"{"grub": "2.14-r1", "grub-i386-pc": "2.14-r1", "initramfs-tools": "0.148.3-r2"}"#;
    set(&mut v, "boot.packages", json(packages));
    let grub = r#"{"dir": "/boot/grub", "debconf": null}"#;
    set(&mut v, "boot.grub", json(grub));
    v
}

/// Chimera on UEFI with LOADER (JSON), its ESP at `MOUNTED_AT` with FILES, and
/// no boot entry.
fn chimera_uefi(loader: &str, mounted_at: &str, files: &[&str]) -> Value {
    // autorewritten
    let mut v = chimera();
    set(&mut v, "firmware.mode", "uefi");
    set(&mut v, "boot.loader", json(loader));
    set(&mut v, "boot.efi", json(NO_ENTRIES));
    let esps = json(&format!(
        r#"[{{"device": "vda1", "mounted_at": "{mounted_at}", "contents": {{"files": {}}}}}]"#,
        esp_files(files)
    ));
    set(&mut v, "boot.esps", esps);
    v
}

fn chimera_with_uefi_grub() -> Value {
    let loader =
        r#"{"name": "grub", "firmware": "uefi", "via_shim": false, "package": "grub-x86_64-efi"}"#;
    chimera_uefi(loader, "/boot/efi", &["EFI/chimera/grubx64.efi"])
}

/// chimera-uefi's layout: the ESP is /boot.
fn chimera_with_systemd_boot() -> Value {
    let loader = r#"{"name": "systemd-boot", "firmware": "uefi", "via_shim": false, "package": "systemd-boot"}"#;
    let files = ["EFI/systemd/systemd-bootx64.efi", "EFI/BOOT/BOOTX64.EFI"];
    let mut v = chimera_uefi(loader, "/boot", &files);
    let packages = r#"{"systemd-boot": "256.11-r5", "systemd-boot-efi": "256.11-r5", "initramfs-tools": "0.148.3-r2"}"#;
    set(&mut v, "boot.packages", json(packages));
    v
}

#[test]
fn chimera_on_bios() {
    // autorewritten
    let b = built_from(&chimera(), &[]);
    assert_empty!(b.problems);
    let boot = boot_text(&b);
    assert_has!(boot, in_the_target(UPDATE_INITRAMFS_RESUME) + "\n");
    // The disk whose MBR holds GRUB, with no debconf to name it.
    assert_has!(boot, BIOS_GRUB_ON_VDB);
    assert_has!(boot, GRUB_MKCONFIG);
    assert_lacks!(boot, "update-grub");
    assert_lacks!(boot, "dpkg");
    // So no note sends the user to dpkg-reconfigure.
    assert_lacks!(b.notes, "debconf");
    assert_lacks!(b.notes, "dpkg");
}

#[test]
fn chimera_with_grub_on_uefi() {
    let boot = boot_text(&built_from(&chimera_with_uefi_grub(), &[]));
    assert_has!(
        boot,
        "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=chimera --no-nvram\n"
    );
    assert_has!(boot, GRUB_MKCONFIG);
    assert_has!(boot, in_the_target(UPDATE_INITRAMFS_RESUME) + "\n");
    assert_lacks!(boot, "gen-systemd-boot");
}

/// bootctl reinstalls it, and gen-systemd-boot remakes the entries after the
/// initramfs, as Chimera's kernel hook does.
#[test]
fn chimera_with_systemd_boot_on_uefi() {
    // autorewritten
    let b = built_from(&chimera_with_systemd_boot(), &[]);
    assert_empty!(b.problems);
    let boot = boot_text(&b);
    let entries = "chroot /mnt/bko-target sh -c 'gen-systemd-boot; r=$?; [ \"$r\" -ne 1 ] || { echo '\\''gen-systemd-boot: warning: it made no entries (disabled, or bootctl says systemd-boot is not installed); the restored ones stay'\\'' >&2; r=0; }; exit \"$r\"'\n";
    let initramfs = in_the_target(UPDATE_INITRAMFS_RESUME) + "\n";
    let bootctl = "chroot /mnt/bko-target bootctl install --no-variables\n";
    assert_order!(boot, [&*initramfs, entries]);
    assert_order!(boot, [bootctl, entries]);
    assert_eq!(boot.matches("gen-systemd-boot;").count(), 1, "{boot}");
    assert_lacks!(boot, "grub");
}

/// 0 and 1 (made nothing) succeed, with a warning for 1; the rest fail, with
/// their own status.
#[test]
fn chimeras_gen_systemd_boot_may_make_no_entries() {
    // autorewritten
    let b = built_from(&chimera_with_systemd_boot(), &[]);
    let mut steps = b.stage(Stage::Boot).iter();
    let runs_it = |a: &String| a.starts_with("gen-systemd-boot;");
    let step = steps.find(|c| c.argv.iter().any(runs_it)).unwrap();
    assert!(step.warns);
    let fake = "f() { return \"$1\"; }; f \"$0\";";
    let script = swapped(&step.argv[4], "gen-systemd-boot;", fake);
    for (exits, status) in [(0, 0), (1, 0), (2, 2), (69, 69), (127, 127)] {
        let output = Command::new("sh")
            .args(["-c", &script, &exits.to_string()])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(status), "{exits}");
        let warned = err_of(&output).contains("warning: it made no entries");
        assert_eq!(warned, exits == 1, "{exits}");
    }
}

/// Not without its systemd-boot package, nor on another system whose
/// systemd-boot package has no gen-systemd-boot (Pop!_OS's, Debian's).
#[test]
fn only_chimera_has_gen_systemd_boot() {
    // autorewritten
    let mut no_package = chimera_with_systemd_boot();
    let packages = json(r#"{"systemd-boot-efi": "256.11-r5", "initramfs-tools": "0.148.3-r2"}"#);
    set(&mut no_package, "boot.packages", packages);
    let boot = boot_text(&built_from(&no_package, &[]));
    assert_lacks!(boot, "gen-systemd-boot");

    let mut pop = chimera_with_systemd_boot();
    set_os(&mut pop, "pop", "24.04");
    let boot = boot_text(&built_from(&pop, &[]));
    assert_has!(
        boot,
        "chroot /mnt/bko-target bootctl install --no-variables\n"
    );
    assert_lacks!(boot, "gen-systemd-boot");
}

/// What runs in the chroot runs on FreeBSD's userland (chimerautils).
#[test]
fn chimeras_steps_use_no_option_of_gnus_alone() {
    // autorewritten
    let gnus = [
        "stat -c",
        "sed -i",
        "df --output",
        "df -B",
        "date -d",
        "cp --",
        "sort -V",
        "readlink -e",
        "tac ",
    ];
    for v in [
        chimera(),
        chimera_with_uefi_grub(),
        chimera_with_systemd_boot(),
    ] {
        let boot = boot_text(&built_from(&v, &[]));
        let in_the_target: Vec<&str> = boot.lines().filter(|l| l.starts_with("chroot ")).collect();
        assert!(in_the_target.len() > 1, "{boot}");
        for step in in_the_target {
            for gnu in gnus {
                assert_lacks!(step, gnu);
            }
        }
    }
}

// Hibernation into a swap file (audit rewrite-5): the restore writes it anew,
// so it is at another offset, and the restored command line's `resume_offset`=
// points at the old one.  Load must write the new offset or say that it
// didn't; --reformat refuses for this reason.

const FROM_A_REPO: &[&str] = &["--repo", "/r", "--snapshot", "latest:/mnt/src"];
const RESUME_OFFSET: &str = r#""resume_offset": "1625636""#;

/// omarchy hibernates into /swap/swapfile.  A dump by older holt kept
/// /proc/cmdline's trailing newline on its last word, so that its
/// `resume_offset` could read "1625636\n": the note trims it.
#[test]
fn audit_rewrite5_a_moved_swap_files_resume_offset_is_said() {
    // autorewritten
    let fresh = corpus_json("omarchy");
    let v = json(&fresh);
    let offset = v.at(&["boot", "cmdline", "storage", "resume_offset"]);
    assert_eq!(offset.and_then(Value::as_str), Some("1625636"));
    let swap = v.at(&["storage", "swaps", "0"]).unwrap();
    assert_eq!(swap.get_str("file"), Some("/swap/swapfile"));
    assert_eq!(swap.get_str("type"), Some("file"));

    let plan = |dump: &String| {
        let b = built_from(dump, FROM_A_REPO);
        assert_empty!(b.problems);
        assert!(!b.stage(Stage::Restore).is_empty());
        assert!(!b.stage(Stage::Boot).is_empty());
        notes_of(&b, "hibernation: ")
    };
    let notes = plan(&fresh);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert_starts!(
        notes,
        "hibernation: the source hibernates into its swap file (/swap/swapfile; resume_offset=1625636 on its kernel command line)"
    );
    assert_has!(
        notes,
        "btrfs inspect-internal map-swapfile -r /swap/swapfile"
    );
    assert_lacks!(notes, "\n");
    let old = swapped(&fresh, RESUME_OFFSET, r#""resume_offset": "1625636\n""#);
    assert_eq!(plan(&old), notes);
}

/// neon24's /swapfile.
#[test]
fn no_hibernation_note_without_resume_offset() {
    let dump = corpus_json("neon24");
    assert_has!(dump, r#""file": "/swapfile""#);
    let b = built_from(&dump, FROM_A_REPO);
    assert_lacks!(b.notes, "resume_offset");
}

// Old dumps (no `boot.package_db`) of an rpm-family system whose package list
// may not be the source's own: read from dpkg's or pacman's database,
// installed beside rpm's (r2bugreport-4), or empty.

const RPM_GUESTS: [&str; 5] = [
    "fedora44-uefi",
    "rocky10",
    "leap16",
    "tumbleweed",
    "mageia10",
];

const FOREIGN: &str = "the dump's package list (boot.packages) has none of the packages ";

/// The package names NAMES, as a dump has them.
fn package_list(names: &[&str]) -> Value {
    let add = |list: Obj, name: &&str| list.set(name, "1-1");
    names.iter().fold(Obj::new(), add).build()
}

/// V with the package list NAMES.
fn with_packages(v: &Value, names: &[&str]) -> Value {
    let mut v = v.clone();
    set(&mut v, "boot.packages", package_list(names));
    v
}

fn foreign_list_problems(v: &Value) -> Vec<String> {
    let mut problems = built_from(v, &[]).problems;
    problems.retain(|p| p.starts_with(FOREIGN));
    problems
}

/// Before anything is written: a list with none of the names that an rpm
/// database of the family records.
#[test]
fn an_old_dumps_foreign_package_list_is_refused() {
    // autorewritten
    let archs = ["grub", "linux", "mkinitcpio", "e2fsprogs"];
    for guest in RPM_GUESTS {
        let v = corpus(guest);
        assert_empty!(foreign_list_problems(&v), "{guest}");
        // No name, under a generator still named (no dump wrote that: the
        // next tests have the empty list as they did), or pacman's.
        for foreign in [&[][..], &archs] {
            let problems = foreign_list_problems(&with_packages(&v, foreign));
            assert_eq!(problems.len(), 1, "{guest} {foreign:?}");
            assert_has!(problems[0], "dracut", "{guest} {foreign:?}");
        }
        // The same empty list from this bko-holt's dump, which says where it
        // came from: the source's own.
        let mut new = with_packages(&v, &[]);
        set(&mut new, "boot.package_db", "rpm");
        assert_empty!(foreign_list_problems(&new), "{guest}");
    }
    // PCLinuxOS's old dumps are left out; ostree and transactional systems
    // remake no initramfs.
    for guest in ["pclinuxos", "kinoite44", "microos"] {
        let empty = with_packages(&corpus(guest), &[]);
        assert_empty!(foreign_list_problems(&empty), "{guest}");
    }
}

/// A machine whose kernel flavour the list didn't record then: its list is
/// rpm's all the same.
#[test]
fn an_old_dump_of_another_kernel_flavour_is_not_refused() {
    // autorewritten
    let flavours = [
        "kernel-rt-core",
        "kernel-64k-core",
        "kernel-default-base",
        "kernel-longterm",
        "kernel-linus-latest",
    ];
    for (guest, flavour) in RPM_GUESTS.into_iter().zip(flavours) {
        let mut v = corpus(guest);
        assert_empty!(foreign_list_problems(&with_packages(&v, &[flavour])));
        for kernel in [
            "kernel-core",
            "kernel-modules",
            "kernel-default",
            "kernel-desktop-latest",
        ] {
            unset(at_mut(&mut v, "boot.packages"), kernel);
        }
        assert_empty!(foreign_list_problems(&v), "{guest}");
        set(&mut v, &format!("boot.packages.{flavour}"), "1-1");
        assert_empty!(foreign_list_problems(&v), "{guest} {flavour}");
    }
}

/// Every kernel flavour of the family is a name that the list records now.
#[test]
fn dumps_record_every_kernel_flavour_of_the_rpm_family() {
    // autorewritten
    for kernel in [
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
        assert!(crate::boot::PACKAGES.contains(&kernel), "{kernel}");
    }
}

// An empty list (06.4; the user, 2026-12-22): `rpm -qa` failed, or an empty
// dpkg database was read before rpm's.

const DRACUT_ASSUMED: &str = "WARNING: the backup's package list is empty: the initramfs is made again with dracut, this system's own tool; if the source had no dracut, the boot stage fails";

/// V as an old dump with the package names NAMES, which gave it GENERATOR; its
/// loader is known without a package.
fn old_dump(v: &Value, names: &[&str], generator: Option<&str>) -> Value {
    let mut v = with_packages(v, names);
    unset(&mut v, "boot.package_db");
    let generator = generator.map_or(Value::Null, Value::from);
    set(&mut v, "boot.initramfs.generator", generator);
    set(&mut v, "boot.loader.package", Value::Null);
    v
}

/// It plans as with its list, with dracut assumed and a note that says so.
#[test]
fn an_old_dumps_empty_package_list_gets_dracut() {
    // autorewritten
    for guest in RPM_GUESTS {
        let v = corpus(guest);
        let listed = built_from(&v, &[]);
        assert_empty!(listed.problems, "{guest}");
        assert_has!(boot_text(&listed), "dracut --force", "{guest}");
        let mut notes = listed.notes.clone();
        notes.push(DRACUT_ASSUMED.to_string());
        notes.sort();

        let empty = old_dump(&v, &[], None);
        // From a dump that has `package_db`, made before a failed `rpm -qa`
        // left the list out.
        let mut with_db = empty.clone();
        set(&mut with_db, "boot.package_db", "rpm");
        for v in [empty, with_db] {
            let mut b = built_from(&v, &[]);
            assert_empty!(b.problems, "{guest}");
            for ((stage, want), (_, got)) in listed.stages.iter().zip(&b.stages) {
                assert_eq!(text(got), text(want), "{guest} {stage:?}");
            }
            assert_eq!(b.stages.len(), listed.stages.len(), "{guest}");
            b.notes.sort();
            assert_eq!(b.notes, notes, "{guest}");
        }
    }
}

/// The plan of V has one problem, WHY, and assumes no tool.
#[track_caller]
fn assert_no_tool_assumed(v: &Value, why: &str, guest: &str) {
    let b = built_from(v, &[]);
    assert_eq!(b.problems.len(), 1, "{guest}: {:?}", b.problems);
    assert_has!(b.problems, why, "{guest}");
    assert!(!b.notes.iter().any(|n| n == DRACUT_ASSUMED), "{guest}");
    for tool in ["dracut --force", "update-initramfs", "mkinitcpio"] {
        assert_lacks!(boot_text(&b), tool, "{guest}: {why}");
    }
}

/// The empty list of a source that had an update-initramfs (Debian's tool
/// would remake the images), another package manager's names with the
/// generator that they gave, and a new dump that couldn't read rpm's database
/// and found no generator's program.
#[test]
fn a_package_list_that_shows_another_tool_is_refused() {
    // autorewritten
    let debians = ["grub-common", "initramfs-tools", "linux-image-amd64"];
    let archs = ["grub", "linux", "mkinitcpio", "e2fsprogs"];
    for guest in RPM_GUESTS {
        let v = corpus(guest);
        let mut debians_tool = old_dump(&v, &[], None);
        set(&mut debians_tool, "boot.initramfs.update_initramfs", true);
        assert_no_tool_assumed(&debians_tool, FOREIGN, guest);

        for (names, generator) in [
            (&["e2fsprogs"][..], None),
            (&debians, Some("initramfs-tools")),
            (&archs, Some("mkinitcpio")),
        ] {
            let v = old_dump(&v, names, generator);
            assert_no_tool_assumed(&v, FOREIGN, guest);
        }

        let mut unread = old_dump(&v, &[], None);
        unset(&mut unread, "boot.packages");
        set(&mut unread, "boot.package_db", "rpm");
        set(&mut unread, "boot.packages_error", "`rpm -qa` failed");
        assert_no_tool_assumed(
            &unread,
            "(the dump couldn't read the package list: `rpm -qa` failed)",
            guest,
        );
    }
}
