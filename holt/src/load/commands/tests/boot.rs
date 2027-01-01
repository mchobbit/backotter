//! Tests of commands/boot.rs.

use super::{
    ARGON2_SLOT0, age, built_from, changed, corpus, corpus_json, data_luks, every_step, fakes,
    has_bash, mtime, run_script, run_steps, shells, steps, stopped_anywhere_and_run_again, text,
};
use crate::json::Value;
use crate::load::commands::Built;
use crate::load::commands::boot::SELINUX_SETFILES_GATE;
use crate::load::commands::cmd::Cmd;
use crate::load::layout::sample;
use crate::load::{RUN_DIR, Stage};
use crate::testutil::TempDir;
use std::path::{Path, PathBuf};
use std::process::Command;

fn boot_text(b: &Built) -> String {
    text(b.stage(Stage::Boot))
}

/// The sample on a UEFI machine with systemd-boot, through shim or not.
fn systemd_boot(via_shim: bool) -> Built {
    let loader =
        format!(r#"{{"name": "systemd-boot", "firmware": "uefi", "via_shim": {via_shim}}}"#);
    let changes = [("firmware.mode", r#""uefi""#), ("boot.loader", &loader)];
    built_from(&changed(&sample::bios_mbr(), &changes), &[])
}

#[test]
fn systemd_boot_through_shim_is_kept_as_the_esp_has_it() {
    let b = systemd_boot(true);
    assert_lacks!(boot_text(&b), "bootctl");
    assert_has!(b.notes, "systemd-boot through shim");
}

/// bootctl writes /etc/kernel/entry-token: relabelled, when it's there.
#[test]
fn systemd_boot_is_installed_by_bootctl() {
    // autorewritten
    let boot = boot_text(&systemd_boot(false));
    assert_has!(
        boot,
        "chroot /mnt/bko-target bootctl install --no-variables\n"
    );
    assert_has!(
        boot,
        r#"[ ! -d /etc/kernel ] || set -- /etc/kernel; setfiles "$f" /boot /var/log/bko-holt "$@";"#
    );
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
    // autorewritten
    let pop = corpus("pop24");
    let default = pop.at(&["boot", "systemd_boot", "loader_conf", "default"]);
    assert_eq!(default.and_then(Value::as_str), Some("Pop_OS-current"));

    for extra in [
        &[][..],
        &["--removable"],
        &["--no-nvram"],
        &["--reformat", "/=xfs"],
    ] {
        let b = built_from(&pop, extra);
        assert_empty!(b.problems, "{extra:?}");
        let boot = b.stage(Stage::Boot).iter();
        let cmds: Vec<&Cmd> = boot.chain(b.stage(Stage::Close)).collect();
        let naming = |what: &str| -> Vec<&Cmd> {
            let mut cmds = cmds.clone();
            cmds.retain(|c| c.shell().to_ascii_lowercase().contains(what));
            cmds
        };

        let bootctl = naming("bootctl");
        assert_eq!(bootctl.len(), 1, "{extra:?}");
        assert_eq!(
            bootctl[0].argv,
            [
                "chroot",
                "/mnt/bko-target",
                "bootctl",
                "install",
                "--no-variables"
            ],
            "{extra:?}"
        );
        for config in ["loader.conf", "loader/", "/loader", "kernelstub"] {
            assert_eq!(naming(config).len(), 0, "{extra:?}: {config}");
        }
        assert!(cmds.iter().all(|c| c.write.is_none()), "{extra:?}");
        let esp = naming("boot/efi");
        assert_eq!(esp.len(), 1, "{extra:?}");
        let labels = &esp[0].argv[4];
        assert!(
            labels.starts_with(SELINUX_SETFILES_GATE),
            "{extra:?}: {labels}"
        );
        assert_has!(
            labels,
            r#"setfiles -r "$r" "$f" "$r"/boot/efi; "#,
            "{extra:?}"
        );
    }
}

// The mount points the mount stage made, hidden from the restore under their
// mounts (`BackShot1`, Leap 16: `unlabeled_t` /usr/local and /var at early
// boot): each filesystem holding some is bound alone under
// RUN_DIR/mount-points, and setfiles -r labels them at their logical paths.

/// The script that labels them for a root with subvolumes mounted at
/// /var/lib/x, /usr/local, /var, /boot/grub and /run/x, and its /boot a
/// `BOOT_TYPE`.
fn mount_points_label_script(boot_type: &str) -> String {
    // autorewritten
    let mut fstab = String::new();
    for (file, name) in [
        ("/var/lib/x", "@x"),
        ("/usr/local", "@usr_local"),
        ("/var", "@var"),
        ("/boot/grub", "@grub"),
        ("/run/x", "@run_x"),
    ] {
        fstab += &format!(
            r#"{{"spec": "UUID=b7b7b7b7-0000-4000-8000-000000000003", "file": "{file}", "type": "btrfs", "options": "subvol={name}", "freq": 0, "passno": 0, "resolves_to": "vda3"}},"#
        );
    }
    let boot = format!(r#""file": "/boot", "type": "{boot_type}""#);
    let j = sample::bios_mbr()
        .replace(r#""file": "/boot", "type": "ext4""#, &boot)
        .replace(r#""fstab": ["#, &format!(r#""fstab": [{fstab}"#));
    let b = built_from(&j, &[]);

    let boot = steps(&b, Stage::Boot);
    let step = |what: &str| boot.iter().position(|c| c.contains(what)).expect(what);
    let labels = step("/mount-points");
    assert!(
        labels < step("umount --recursive"),
        "labelled while /proc and /run are still bound"
    );
    let argv = &b.stage(Stage::Boot)[labels].argv;
    assert_eq!(argv[..4], ["chroot", "/mnt/bko-target", "sh", "-c"]);
    argv[4].clone()
}

/// The gate goes on only where `SELinux` is on and setfiles and the policy's
/// `file_contexts` are there; else it ends well.
#[test]
fn labels_are_set_only_where_the_system_has_selinux_on() {
    // autorewritten
    let dir = TempDir::new("selinux-gate");
    let root = dir.path();
    let policy = |name: &str| {
        let files = root.join(format!("etc/selinux/{name}/contexts/files"));
        std::fs::create_dir_all(&files).unwrap();
        std::fs::write(files.join("file_contexts"), "").unwrap();
    };
    policy("targeted");
    policy("minimum");
    let config = root.join("etc/selinux/config");
    let script = format!("{SELINUX_SETFILES_GATE}echo \"$f\"");
    let script = script.replace("/etc/selinux", "$R/etc/selinux");
    let gate = |config_text: Option<&str>, programs: &[(&str, String)]| {
        let _ = std::fs::remove_file(&config);
        if let Some(text) = config_text {
            std::fs::write(&config, text).unwrap();
        }
        let bin = fakes(root, programs);
        // PATH is only BIN: this machine may have a setfiles.
        let ran = run_script(&script, &bin, root, &root.join("tmp"), Some(&bin));
        assert_eq!(ran.status.code(), Some(0), "{config_text:?}: {ran:?}");
        String::from_utf8(ran.stdout).unwrap()
    };
    let contexts = |name: &str| {
        format!(
            "{}/etc/selinux/{name}/contexts/files/file_contexts\n",
            root.display()
        )
    };
    let setfiles = [("setfiles", String::new())];
    for (config, went_on) in [
        (Some("SELINUX=enforcing\n"), contexts("targeted")),
        (
            Some("SELINUX=permissive\nSELINUXTYPE=minimum\n"),
            contexts("minimum"),
        ),
        (Some("SELINUX=enforcing\nSELINUXTYPE=mls\n"), String::new()),
        (Some("SELINUX=disabled\n"), String::new()),
        (Some(""), String::new()),
        (None, String::new()),
    ] {
        assert_eq!(gate(config, &setfiles), went_on, "{config:?}");
    }
    assert_eq!(gate(Some("SELINUX=enforcing\n"), &[]), "");
}

/// Nested ones (/var/lib/x on /var) from /var's bind; none under the chroot's
/// own /run.
#[test]
fn mount_points_under_mounts_are_labelled() {
    // autorewritten
    let script = mount_points_label_script("ext4");
    assert!(script.starts_with(SELINUX_SETFILES_GATE), "{script}");
    let want = format!(
        "r={RUN_DIR}/mount-points; {}",
        concat!(
            r#"mkdir -p "$r" && mount --bind / "$r" || exit 1; setfiles -r "$r" "$f" "$r"/boot "$r"/usr/local "$r"/var; s=$?; umount "$r"; [ $s = 0 ] || exit $s"#,
            r#"; mkdir -p "$r"/boot && mount --bind /boot "$r"/boot || exit 1; setfiles -r "$r" "$f" "$r"/boot/grub; s=$?; umount "$r"/boot; [ $s = 0 ] || exit $s"#,
            r#"; mkdir -p "$r"/var && mount --bind /var "$r"/var || exit 1; setfiles -r "$r" "$f" "$r"/var/lib/x; s=$?; umount "$r"/var; [ $s = 0 ] || exit $s"#,
        )
    );
    assert!(script.ends_with(&want), "{script}");
    for never in ["--rbind", " -R", "/run/x"] {
        assert_lacks!(script, never);
    }
}

/// /boot an ESP: /boot itself is labelled on /, nothing under it.
#[test]
fn no_mount_point_is_labelled_on_a_file_system_without_xattrs() {
    let script = mount_points_label_script("vfat");
    assert_has!(
        script,
        r#"setfiles -r "$r" "$f" "$r"/boot "$r"/usr/local "$r"/var;"#
    );
    assert_lacks!(script, "/boot/grub");
    assert_lacks!(script, "mount --bind /boot");
}

// `PikaOS` (docs/design/pikaos.md): booster's image remade for each kernel;
// rEFInd kept as restored, with only its boot entry made, and
// `refind_linux.conf`'s UUIDs checked against the layout.

const REFIND_OPTIONS: &str = "nowatchdog rootflags=rw,relatime root=UUID=b7b7b7b7-0000-4000-8000-000000000003 quiet splash ---";

/// `PikaOS`'s plan, its rEFInd starting Linux with OPTIONS.
fn pikaos(via_shim: bool, options: &str) -> Built {
    // autorewritten
    let loader = format!(
        r#"{{"name": "refind", "firmware": "uefi", "via_shim": {via_shim}, "package": "refind"}}"#
    );
    let refind = format!(
        r#"{{"linux_conf": {{"path": "/boot/refind_linux.conf", "lines": [{{"title": "Boot with standard options", "options": "{options}"}}]}}}}"#
    );
    let changes = [
        ("os", r#"{"id": "pika", "version_id": "4"}"#),
        ("firmware.mode", r#""uefi""#),
        ("boot.loader", &loader),
        (
            "boot.efi",
            r#"{"boot_current": "0001", "boot_order": ["0001"], "entries": [
                {"number": "0001", "description": "rEFInd Boot Manager", "file": "\\EFI\\refind\\refind_x64.efi", "partition": {"device": "vda1"}}]}"#,
        ),
        (
            "boot.esps",
            r#"[{"device": "vda1", "mounted_at": "/boot/efi", "contents": {"files": [
                {"path": "EFI/refind/refind_x64.efi"}, {"path": "EFI/BOOT/bootx64.efi"}]}}]"#,
        ),
        (
            "boot.initramfs",
            r#"{"generator": "booster", "booster": {"conf": "/etc/booster.yaml", "universal": false}}"#,
        ),
        (
            "boot.packages",
            r#"{"booster": "0.12.1", "refind": "0.14.2"}"#,
        ),
        ("boot.refind", &refind),
    ];
    built_from(&changed(&sample::bios_mbr(), &changes), &[])
}

#[test]
fn boosters_image_is_made_for_each_kernel() {
    let boot = boot_text(&pikaos(false, REFIND_OPTIONS));
    assert_eq!(boot.matches("booster build").count(), 1, "{boot}");
    assert_has!(
        boot,
        r#"chroot /mnt/bko-target sh -c 'n=0; for k in /lib/modules/*; do [ -d "$k/kernel" ] || continue; k=${k##*/}; booster build --force --kernel-version "$k" "/boot/booster.img-$k" || exit; n=$((n + 1)); done; [ "$n" -gt 0 ]'"#
    );
    assert_lacks!(boot, "update-initramfs");
}

#[test]
fn refind_comes_back_with_its_files_and_gets_its_boot_entry() {
    // autorewritten
    let b = pikaos(false, REFIND_OPTIONS);
    assert_empty!(b.problems);
    let boot = boot_text(&b);
    assert_lacks!(boot, "refind-install");
    assert_lacks!(boot, "grub");
    assert_has!(
        boot,
        "efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'rEFInd Boot Manager' --loader '\\EFI\\refind\\refind_x64.efi'\n"
    );
    assert_has!(
        b.notes,
        "rEFInd: its EFI files, drivers, theme and refind.conf came back with the ESP, and refind_linux.conf with /boot; nothing to install"
    );
}

#[test]
fn a_uuid_in_refinds_options_that_the_layout_doesnt_make_is_a_problem() {
    // autorewritten
    let b = pikaos(
        false,
        "rd.luks.name=1111aaaa-2222-4333-8444-555566667777=crypt_root rd.luks.options=discard root=UUID=DEADBEEF-0000-4000-8000-000000000009 quiet",
    );
    assert_eq!(
        b.problems,
        [
            "rEFInd: /boot/refind_linux.conf has rd.luks.name=1111aaaa-2222-4333-8444-555566667777, which no filesystem or LUKS container in the layout has; the restored system couldn't find it at boot",
            "rEFInd: /boot/refind_linux.conf has root=DEADBEEF-0000-4000-8000-000000000009, which no filesystem or LUKS container in the layout has; the restored system couldn't find it at boot",
        ]
    );
}

/// The same UUID in another case is the same UUID; LUKS's by UUID= too.
#[test]
fn a_uuid_in_refinds_options_is_known_in_any_case() {
    let b = pikaos(
        false,
        "rd.luks.name=UUID=5E5E5E5E-0000-4000-8000-000000000002=crypt_root root=UUID=B7B7B7B7-0000-4000-8000-000000000003",
    );
    assert_empty!(b.problems);
}

/// Refused by name, nothing kept quietly.
#[test]
fn refind_through_shim_is_a_problem() {
    let b = pikaos(true, REFIND_OPTIONS);
    assert_eq!(
        b.problems,
        [
            "rEFInd through shim (Secure Boot): bko-holt load keeps only an unsigned rEFInd's files, and doesn't support it"
        ]
    );
    assert_lacks!(b.notes, "rEFInd: its EFI files");
}

// NixOS on UEFI (`BackShot1`'s Thinkpad, NixOS 26.05): bootctl and
// grub-install are only on PATH through /run/current-system, which the chroot
// hasn't; the ESP came back with the loader, its entries and every
// generation's files.  Only the NVRAM entry is made.

/// NixOS's plan with LOADER, started from FILE, on an ESP with `ESP_FILES`.
fn nixos_uefi(loader: &str, file: &str, esp_files: &[&str], extra: &[&str]) -> Built {
    // autorewritten
    let loader = format!(r#"{{"name": "{loader}", "firmware": "uefi", "via_shim": false}}"#);
    let efi = format!(
        r#"{{"boot_current": "0001", "boot_order": ["0001"], "entries": [
            {{"number": "0001", "description": "Linux Boot Manager", "file": "{}", "partition": {{"device": "vda1"}}}}]}}"#,
        file.replace('\\', r"\\")
    );
    let files = esp_files.iter().map(|f| format!(r#"{{"path": "{f}"}}"#));
    let files = files.collect::<Vec<_>>().join(", ");
    let esps = format!(
        r#"[{{"device": "vda1", "mounted_at": "/boot", "contents": {{"files": [{files}]}}}}]"#
    );
    let changes = [
        ("os", r#"{"id": "nixos", "version_id": "26.05"}"#),
        ("firmware.mode", r#""uefi""#),
        ("boot.loader", &loader),
        ("boot.grub", r#"{"dir": "/boot/grub", "debconf": null}"#),
        ("boot.efi", &efi),
        ("boot.esps", &esps),
    ];
    built_from(&changed(&sample::bios_mbr(), &changes), extra)
}

fn nixos_systemd_boot(extra: &[&str]) -> Built {
    // autorewritten
    nixos_uefi(
        "systemd-boot",
        r"\EFI\systemd\systemd-bootx64.efi",
        &[
            "EFI/systemd/systemd-bootx64.efi",
            "EFI/BOOT/BOOTX64.EFI",
            "loader/loader.conf",
            "loader/entries/nixos-generation-1.conf",
        ],
        extra,
    )
}

#[track_caller]
fn assert_nothing_in_a_chroot(boot: &str) {
    for l in boot.lines() {
        assert!(!l.starts_with("chroot ") && !l.contains("; chroot "), "{l}");
    }
}

#[test]
fn nixos_with_systemd_boot_gets_only_its_boot_entry() {
    // autorewritten
    let b = nixos_systemd_boot(&[]);
    assert_empty!(b.problems);
    let boot = boot_text(&b);
    assert_nothing_in_a_chroot(&boot);
    for never in ["bootctl", "gen-systemd-boot", "kernel-install", "BOOTX64"] {
        assert_lacks!(boot, never);
    }
    assert_has!(
        boot,
        "efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'Linux Boot Manager' --loader '\\EFI\\systemd\\systemd-bootx64.efi'\n"
    );
    assert_has!(
        b.notes,
        "NixOS: systemd-boot, its loader entries and every generation's kernel and initrd came back with the ESP; only the boot entry is made"
    );
    assert_lacks!(b.notes, "/boot/kernels");
}

/// The fallback copy, made outside the chroot unless there.
#[test]
fn nixos_removable_copies_systemd_boot_to_the_fallback() {
    assert_has!(
        boot_text(&nixos_systemd_boot(&["--removable"])),
        "[ -e /mnt/bko-target/boot/EFI/BOOT/BOOTX64.EFI ] || { mkdir -p /mnt/bko-target/boot/EFI/BOOT && cp /mnt/bko-target/boot/EFI/systemd/systemd-bootx64.efi /mnt/bko-target/boot/EFI/BOOT/BOOTX64.EFI; }"
    );
}

#[test]
fn nixos_no_nvram_makes_no_boot_entry() {
    let boot = boot_text(&nixos_systemd_boot(&["--no-nvram"]));
    assert_lacks!(boot, "efibootmgr");
}

/// UEFI GRUB: neither grub-install nor grub-mkconfig.
#[test]
fn nixos_with_grub_runs_none_of_grubs_programs() {
    // autorewritten
    let b = nixos_uefi(
        "grub",
        r"\EFI\NixOS-boot\grubx64.efi",
        &["EFI/NixOS-boot/grubx64.efi"],
        &["--removable"],
    );
    assert_empty!(b.problems);
    let boot = boot_text(&b);
    assert_nothing_in_a_chroot(&boot);
    for never in ["grub-install", "grub-mkconfig", "update-grub"] {
        assert_lacks!(boot, never);
    }
    assert_has!(
        boot,
        "--label 'Linux Boot Manager' --loader '\\EFI\\NixOS-boot\\grubx64.efi'\n"
    );
    assert_has!(
        boot,
        "cp /mnt/bko-target/boot/EFI/NixOS-boot/grubx64.efi /mnt/bko-target/boot/EFI/BOOT/BOOTX64.EFI"
    );
    assert_has!(
        b.notes,
        "NixOS: UEFI GRUB's EFI image and grub.cfg came back"
    );
}

/// Programs for a target whose os-prober prints what it finds.  mount --bind
/// and umount as a copy over and back; chroot runs only grub.cfg's maker,
/// which lists what the tree's os-prober prints.
const OS_PROBER_PROGRAMS: [(&str, &str); 4] = [
    (
        "mount",
        r#"[ "$1" = --bind ] || exit 0
mv "$3" "$3.covered" && cp -p "$2" "$3""#,
    ),
    ("umount", r#"[ ! -e "$1.covered" ] || mv "$1.covered" "$1""#),
    (
        "grep",
        r#"[ "$3" = /proc/self/mountinfo ] || PATH=/usr/bin:/bin exec grep "$@"
p=${2# }; [ -e "${p% }.covered" ]"#,
    ),
    (
        "chroot",
        r#"r=$1; shift
case "$*" in *update-grub*|*grub-mkconfig*) ;; *) exit 0 ;; esac
{
    echo "menuentry 'Ubuntu' {}"
    sh "$r/usr/bin/os-prober" | while IFS=: read -r dev name rest; do echo "menuentry '$name (on $dev)' {}"; done
} >"$r/boot/grub/grub.cfg""#,
    ),
];

/// cmds2-4: the source's grub.cfg had an entry os-prober made (Windows on
/// another disk, `GRUB_DISABLE_OS_PROBER=false`).  The boot stage's grub.cfg
/// commands, run over a fake target whose grub-mkconfig adds what os-prober
/// finds: the entry must still be there afterwards, or a note must say it
/// is gone.
#[test]
#[ignore = "cmds2-4: an os-prober grub.cfg entry is lost unsaid"]
fn an_os_prober_entry_is_kept_or_its_loss_is_said() {
    // autorewritten
    let t = TempDir::new("grub-other-system");
    let (root, tmp) = (t.path().join("target"), t.path().join("tmp"));
    let changes = [
        ("os", r#"{"id": "ubuntu", "version_id": "24.04"}"#),
        (
            "boot.grub.default_grub",
            r#"{"GRUB_DISABLE_OS_PROBER": "false"}"#,
        ),
        (
            "boot.grub.grub_cfg",
            r#"{"entries": ["Ubuntu", "Windows 10 (on /dev/sdb1)"]}"#,
        ),
    ];
    let b = built_from(
        &changed(&sample::bios_mbr(), &changes),
        &["--target", root.to_str().unwrap()],
    );
    assert_empty!(b.problems);

    // The restored tree.  os-prober finds the Windows disk, which is intact.
    // Run by sh, so plain files do.
    std::fs::create_dir_all(root.join("boot/grub")).unwrap();
    std::fs::create_dir_all(root.join("usr/bin")).unwrap();
    let cfg = root.join("boot/grub/grub.cfg");
    let restored = "menuentry 'Ubuntu' {}\nmenuentry 'Windows 10 (on /dev/sdb1)' {}\n";
    std::fs::write(&cfg, restored).unwrap();
    let prober = "echo '/dev/sdb1:Windows 10:Windows:chain'\n";
    std::fs::write(root.join("usr/bin/os-prober"), prober).unwrap();
    std::fs::write(root.join("usr/bin/true"), "exit 0\n").unwrap();
    let bin = fakes(t.path(), &OS_PROBER_PROGRAMS.map(|(p, s)| (p, s.into())));
    let sh = |script: &str| assert_ran!(run_script(script, &bin, &root, &tmp, None));
    // The fake's control: with os-prober in place the entry is made.
    sh("chroot \"$R\" env LANG=C update-grub");
    assert_has!(std::fs::read_to_string(&cfg).unwrap(), "Windows 10");

    let mut cmds: Vec<String> = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    let on_grub_cfg = ["os-prober", "update-grub", "grub-mkconfig", "grub.cfg"];
    cmds.retain(|c| on_grub_cfg.iter().any(|w| c.contains(w)));
    assert!(!cmds.is_empty());
    for c in &cmds {
        sh(c);
    }
    let got = std::fs::read_to_string(&cfg).unwrap();
    let mut notes = b.notes.iter();
    let said = notes.any(|n| n.contains("os-prober") || n.contains("Windows"));
    assert!(
        got.contains("Windows 10") || said,
        "the Windows entry is gone from grub.cfg and no note says so\ngrub.cfg:\n{got}commands:\n{}notes: {:?}",
        cmds.concat(),
        b.notes
    );
}

// cmds2-5: a boot stage that failed after the chroot's LVM rewrote
// system.devices (grub2-mkconfig, efibootmgr) is run again whole (exec.rs
// skips only key steps): the file put back at its end must still be the
// restored one, not the rewritten one saved by the second run.

const RESTORED_DEVICES: &str = "IDTYPE=sys_wwid IDNAME=source-disk DEVNAME=/dev/vda3\n";

/// A restored tree with LVM's devices file, and the boot stage's scripts that
/// save it and put it back, their run directory the test's.
struct LvmDevices {
    t: TempDir,
    save: String,
    back: String,
}

impl LvmDevices {
    fn new(tag: &str) -> Self {
        // autorewritten
        let t = TempDir::new(tag);
        let (root, run) = (t.path().join("target"), t.path().join("run"));
        let target = ["--target", root.to_str().unwrap()];
        let b = built_from(&corpus("rocky10-lvm"), &target);
        assert_empty!(b.problems);
        let saved = format!("{RUN_DIR}/lvm-devices");
        let boot = b.stage(Stage::Boot).iter();
        let scripts = boot.filter(|c| c.argv.len() == 3 && c.argv[2].contains(&saved));
        let scripts: Vec<String> = scripts
            .map(|c| c.argv[2].replace(RUN_DIR, run.to_str().unwrap()))
            .collect();
        let [save, back] = &scripts[..] else {
            panic!("{scripts:?}")
        };
        let (save, back) = (save.clone(), back.clone());
        let devices = Self { t, save, back };
        devices.fresh();
        devices
    }

    fn file(&self) -> PathBuf {
        let target = self.t.path().join("target");
        target.join("etc/lvm/devices/system.devices")
    }

    /// The file as restored, its directories old, and nothing saved.
    fn fresh(&self) {
        // autorewritten
        for d in ["target", "run"] {
            let _ = std::fs::remove_dir_all(self.t.path().join(d));
        }
        let file = self.file();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::create_dir_all(self.t.path().join("run")).unwrap();
        std::fs::write(&file, RESTORED_DEVICES).unwrap();
        age(file.parent().unwrap());
        age(&self.t.path().join("target/etc/lvm"));
    }

    fn sh(&self, script: &str) {
        let o = Command::new("sh").args(["-c", script]).output().unwrap();
        assert_ran!(o, "{script}");
    }

    /// The chroot's LVM, between the save and the put-back: it writes a new
    /// file and renames it.
    fn lvm_rewrites_it(&self) {
        let file = self.file();
        let _ = std::fs::remove_file(&file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let rescue = "IDTYPE=devname IDNAME=/dev/vdb3 DEVNAME=/dev/vdb3\n";
        std::fs::write(&file, rescue).unwrap();
    }

    #[track_caller]
    fn assert_restored(&self, case: &str) {
        let now = std::fs::read_to_string(self.file()).ok();
        assert_eq!(now.as_deref(), Some(RESTORED_DEVICES), "{case}");
    }
}

#[test]
fn lvm_devices_file_is_the_restored_one_after_the_boot_stage() {
    let devices = LvmDevices::new("lvm-once");
    devices.sh(&devices.save);
    devices.lvm_rewrites_it();
    devices.sh(&devices.back);
    devices.assert_restored("one run");
}

#[test]
fn lvm_devices_file_is_the_restored_one_after_a_boot_stage_run_again() {
    let devices = LvmDevices::new("lvm-again");
    for _ in 0..2 {
        devices.sh(&devices.save);
        devices.lvm_rewrites_it();
    }
    devices.sh(&devices.back);
    devices.assert_restored("the second run saved the rewritten file and put it back");
}

/// SCRIPT run by bash and killed at its Nth command, unless it ends before:
/// whether it was killed.  `cp` makes the directory, then what is in it; `rm`
/// takes each operand by itself, a directory's contents first.
fn killed_at(script: &str, n: usize) -> bool {
    // autorewritten
    let halves = r#"set -T; n=0
cp() { mkdir -p "$3"; command cp -a "$2/." "$3"; }
rm() { shift; for i; do [ ! -d "$i" ] || command rm -rf "${i:?}"/*; command rm -rf "$i"; done; }
"#;
    let trap = format!("trap 'n=$((n+1)); [ $n -le {n} ] || kill -9 $$' DEBUG; ");
    let mut bash = Command::new("bash");
    bash.args(["-c", &format!("{halves}{trap}{script}")]);
    let o = bash.output().unwrap();
    let ended = o.status.code().is_some();
    assert!(!ended || o.status.success(), "{o:?}");
    !ended
}

/// The save and the put-back killed after each of their steps, `cp` and `rm`
/// half way too, and the stage run again: the tree ends with the restored
/// file and its directories' times.
#[test]
fn the_lvm_devices_file_survives_a_kill_at_every_step() {
    // autorewritten
    if !has_bash() {
        return;
    }
    let devices = LvmDevices::new("lvm-kill");
    let etc = devices.t.path().join("target/etc/lvm");
    for in_back in [false, true] {
        let place = if in_back { "put-back" } else { "save" };
        let mut kills = 0;
        loop {
            devices.fresh();
            let was = mtime(&etc);
            let killed = if in_back {
                devices.sh(&devices.save);
                devices.lvm_rewrites_it();
                killed_at(&devices.back, kills)
            } else {
                killed_at(&devices.save, kills)
            };
            if !killed {
                break;
            }
            devices.sh(&devices.save);
            devices.lvm_rewrites_it();
            devices.sh(&devices.back);

            let case = format!("killed in the {place} after {kills} steps");
            devices.assert_restored(&case);
            assert_eq!(mtime(&etc), was, "{case}");
            let run = std::fs::read_dir(devices.t.path().join("run")).unwrap();
            assert_eq!(run.count(), 0, "{case}");
            kills += 1;
        }
        assert!(kills > 5, "{place}: {kills}");
    }
}

/// health-checker's state file as the backup had it, and what one run of the
/// step makes of it.
const WAS: &str = "A=1\nLAST_WORKING_BTRFS_ID=269\nLAST_WORKING_SNAPSHOT=\"@/.snapshots/2/snapshot\"\nB=\u{e9} &\\/\nC=y";
const THEN: &str = "A=1\nLAST_WORKING_BTRFS_ID=281\nLAST_WORKING_SNAPSHOT=\"@/.snapshots/2/snapshot\"\nB=\u{e9} &\\/\nC=y";

/// PROGRAM run with ARGS, which must work.
#[track_caller]
fn run(program: &str, args: &[&dyn AsRef<std::ffi::OsStr>]) {
    let status = Command::new(program).args(args).status().unwrap();
    assert!(status.success(), "{program}");
}

/// A restored tree with health-checker's state file, and the step that sets
/// its ID (`transactional::hc_script`).
struct HealthChecker {
    t: TempDir,
    bin: String,
    step: String,
}

impl HealthChecker {
    fn new(name: &str) -> Self {
        // autorewritten
        let t = TempDir::new(name);
        let (root, top) = (t.path().join("target"), t.path().join("top"));
        std::fs::create_dir_all(top.join("@/.snapshots/2/snapshot")).unwrap();
        let btrfs =
            r#"[ -d "$3" ] && printf '@\n\tSubvolume ID: \t\t%s\n' "$(cat "${0%/*}/../id")""#;
        let bin = fakes(t.path(), &[("btrfs", btrfs.into())]);
        let (root, top) = (root.to_str().unwrap(), top.to_str().unwrap());
        let step = crate::load::transactional::hc_script(root, top)
            .replace(RUN_DIR, t.path().join("run").to_str().unwrap());
        let h = Self { t, bin, step };
        h.path_has_id("281");
        h.fresh(WAS);
        h
    }

    fn p(&self, p: &str) -> PathBuf {
        self.t.path().join(p)
    }

    fn file(&self) -> PathBuf {
        self.p(&format!("target{}", crate::transactional::HC_STATE))
    }

    fn text(&self) -> String {
        std::fs::read_to_string(self.file()).unwrap()
    }

    /// The copy that a stopped run leaves.
    fn kept(&self) -> PathBuf {
        self.p("run/health-check.state")
    }

    /// The ID that the snapshot's path has here.
    fn path_has_id(&self, id: &str) {
        std::fs::write(self.p("id"), id).unwrap();
    }

    /// The file restored with TEXT, a mode of its own and a hard link to it,
    /// and nothing kept.
    fn fresh(&self, text: &str) {
        // autorewritten
        use std::os::unix::fs::PermissionsExt;
        for d in ["target", "run"] {
            let _ = std::fs::remove_dir_all(self.p(d));
        }
        let file = self.file();
        std::fs::create_dir_all(self.p("run")).unwrap();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, text).unwrap();
        std::fs::hard_link(&file, self.p("target/link")).unwrap();
        let mode = PermissionsExt::from_mode(0o642);
        std::fs::set_permissions(&file, mode).unwrap();
        run("touch", &[&"-d", &"2020-01-02 03:04:05.123456789", &file]);
    }

    /// The file's copy, as a run keeps it, with the file's time.
    fn keep_copy(&self) {
        std::fs::write(self.kept(), WAS).unwrap();
        run("touch", &[&"-r", &self.file(), &self.kept()]);
    }

    /// As a stop leaves it that came when N bytes of the file were written.
    fn half_written(&self, n: usize) {
        self.fresh(WAS);
        self.keep_copy();
        std::fs::write(self.file(), &THEN.as_bytes()[..n]).unwrap();
    }

    /// What is in the file, by its other link too (so the inode is the
    /// same), its mode, owner and time.
    fn state(&self) -> String {
        // autorewritten
        use std::os::unix::fs::MetadataExt;
        let read = |p| String::from_utf8_lossy(&std::fs::read(p).unwrap()).into_owned();
        let (text, by_link) = (read(self.file()), read(self.p("target/link")));
        let m = std::fs::metadata(self.file()).unwrap();
        format!(
            "{text:?} {} {:o} {}:{} {:?}",
            text == by_link,
            m.mode(),
            m.uid(),
            m.gid(),
            mtime(&self.file())
        )
    }

    /// What a run without a stop makes of the file as restored.
    fn once(&self) -> String {
        self.fresh(WAS);
        self.runs(&["/bin/sh"]);
        self.state()
    }

    /// How many files are left in the run directory.
    fn left(&self) -> usize {
        std::fs::read_dir(self.p("run")).unwrap().count()
    }

    /// The step run by SH: whether it succeeded, and what it said.
    fn run(&self, sh: &[&str]) -> (bool, String) {
        let mut shell = Command::new(sh[0]);
        shell.args(&sh[1..]).args(["-c", &self.step]);
        shell.env("PATH", format!("{}:/usr/bin:/bin", self.bin));
        let o = shell.output().unwrap();
        let said = [o.stdout, o.stderr].concat();
        let said = String::from_utf8_lossy(&said).into_owned();
        (o.status.success(), said)
    }

    /// `run`, which must succeed: what it said.
    #[track_caller]
    fn runs(&self, sh: &[&str]) -> String {
        let (ok, said) = self.run(sh);
        assert!(ok, "{sh:?}: {said}");
        said
    }

    /// `run`, which must fail: what it said.
    #[track_caller]
    fn fails(&self, sh: &[&str]) -> String {
        let (ok, said) = self.run(sh);
        assert!(!ok, "{sh:?}: {said}");
        said
    }

    /// The file system at the target's /var unmounted: an empty directory.
    fn unmount_var(&self) {
        let var = self.p("target/var");
        std::fs::rename(&var, self.p("target/var.fs")).unwrap();
        std::fs::create_dir(&var).unwrap();
    }

    fn mount_var(&self) {
        let var = self.p("target/var");
        std::fs::remove_dir(&var).unwrap();
        std::fs::rename(self.p("target/var.fs"), &var).unwrap();
    }
}

/// The ID alone is changed: the same inode, mode, owner and time.
#[test]
fn health_checkers_state_gets_the_new_id_in_place() {
    let h = HealthChecker::new("hc-once");
    let was = h.state();
    assert_eq!(h.once(), was.replace("=269", "=281"));
    assert_eq!(h.left(), 0);
}

/// Stopped anywhere and run again, the file is as after one run; here with
/// the ID last, or right already.
#[test]
fn health_checkers_state_survives_a_stop_anywhere() {
    // autorewritten
    if !has_bash() {
        return;
    }
    let h = HealthChecker::new("hc-again");
    let id_last = "LAST_WORKING_SNAPSHOT=@/.snapshots/2/snapshot\nLAST_WORKING_BTRFS_ID=1\n";
    for text in [id_last, THEN] {
        stopped_anywhere_and_run_again(
            text,
            std::slice::from_ref(&h.step),
            &h.bin,
            &h.p("run"),
            &|| h.fresh(text),
            &|| h.state(),
        );
    }
}

/// Every state that stops leave, whatever number of them, each saved and
/// stopped from again.
#[test]
fn health_checkers_state_survives_any_number_of_stops() {
    // autorewritten
    if !has_bash() {
        return;
    }
    let h = HealthChecker::new("hc-stops");
    let right = h.once();
    let steps = [h.step.clone()];
    // What is on the disk: the file and its copies, each with whether it has
    // its old time.
    let disk = || {
        let old = |p: &Path| mtime(p).elapsed().unwrap().as_secs() > 86400;
        let read = |p: &PathBuf| std::fs::read_to_string(p).unwrap();
        let new = h.p("run/health-check.state.new");
        [h.file(), h.kept(), new].map(|p| p.exists().then(|| (read(&p), old(&p))))
    };
    let save = |i: usize| {
        let to = h.p(&format!("saved{i}"));
        std::fs::create_dir(&to).unwrap();
        run("cp", &[&"-a", &h.p("target"), &h.p("run"), &to]);
    };
    let bring_back = |i: usize| {
        for d in ["target", "run"] {
            std::fs::remove_dir_all(h.p(d)).unwrap();
        }
        let from = h.p(&format!("saved{i}"));
        let (target, kept) = (from.join("target"), from.join("run"));
        run("cp", &[&"-a", &target, &kept, &h.p("")]);
    };

    h.fresh(WAS);
    let mut seen = vec![disk()];
    save(0);
    let mut from = 0;
    while from < seen.len() {
        for n in 0.. {
            bring_back(from);
            if !run_steps(&steps, &h.bin, Some((0, n))) {
                break;
            }
            let now = disk();
            if seen.contains(&now) {
                continue;
            }
            save(seen.len());
            assert!(!run_steps(&steps, &h.bin, None));
            let case = format!("{:?}, stopped after {n}: {now:?}", seen[from]);
            assert_eq!(h.state(), right, "{case}");
            assert_eq!(h.left(), 0, "{case}");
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
    // autorewritten
    let h = HealthChecker::new("hc-cut");
    let was = h.state();
    for sh in shells() {
        for n in 0..=THEN.len() {
            let both = n % 9 == 0;
            for id in if both { &["281", "290"][..] } else { &["281"] } {
                h.half_written(n);
                h.path_has_id(id);
                let said = h.runs(&sh);
                let right = was.replace("=269", &format!("={id}"));
                assert_eq!(h.state(), right, "{sh:?} {n}: {said}");
                assert_eq!(h.left(), 0, "{sh:?} {n}");
            }
        }
    }
}

/// The file's mode, owner and xattrs are the source's after a stop too, the
/// last two where the user can set them.
#[test]
fn health_checkers_state_keeps_its_mode_owner_and_xattrs() {
    // autorewritten
    const SET: &str = r"import os, sys
f = sys.argv[1]; root = os.geteuid() == 0; done = []
gid = 2 if root else next((g for g in os.getgroups() if g != os.getegid()), None)
if gid is not None: os.chown(f, 1 if root else -1, gid); done.append('owner')
try: os.setxattr(f, 'user.bko', b'a\0b'); done.append('xattr')
except OSError: pass
os.chmod(f, 0o604); os.utime(f, ns=(1577934245123456789,) * 2); print(*done)";
    const LOOK: &str = "import os, sys
f = sys.argv[1]; s = os.stat(f)
print(oct(s.st_mode), s.st_uid, s.st_gid, s.st_ino, s.st_mtime_ns)
print([(n, os.getxattr(f, n)) for n in sorted(os.listxattr(f))])";
    let h = HealthChecker::new("hc-meta");
    let python = |script: &str| -> Option<String> {
        let mut python = Command::new("python3");
        let o = python.args(["-c", script]).arg(h.file()).output().ok()?;
        let said = String::from_utf8(o.stdout).unwrap();
        o.status.success().then_some(said)
    };
    let Some(done) = python(SET) else {
        eprintln!("skipped: no python3");
        return;
    };
    eprintln!("set: {done}");
    let was = python(LOOK).unwrap();

    h.runs(&["/bin/sh"]);
    assert_eq!(h.text(), THEN);
    assert_eq!(python(LOOK).unwrap(), was);

    // As a stop leaves it that came with the file half written.
    h.keep_copy();
    std::fs::write(h.file(), &THEN[..50]).unwrap();
    h.runs(&["/bin/sh"]);
    assert_eq!(h.text(), THEN);
    assert_eq!(python(LOOK).unwrap(), was);
}

// What is kept is used only for the file it is of.

/// Nothing is kept where /var wasn't mounted.
#[test]
fn health_checkers_state_missing_with_var_fails_and_keeps_nothing() {
    // autorewritten
    let h = HealthChecker::new("hc-novar");
    let right = h.once();
    for sh in shells() {
        h.fresh(WAS);
        h.unmount_var();
        assert_has!(h.fails(&sh), "isn't in the restored /var");
        assert_eq!(h.left(), 0);
        h.mount_var();
        h.runs(&sh);
        assert_eq!(h.state(), right);
    }
}

#[test]
fn health_checkers_copy_stays_while_var_isnt_mounted() {
    // autorewritten
    let h = HealthChecker::new("hc-later");
    let right = h.once();
    for sh in shells() {
        h.half_written(50);
        h.unmount_var();
        h.fails(&sh);
        assert!(h.kept().exists());
        h.mount_var();
        assert_has!(h.runs(&sh), "an earlier run stopped");
        assert_eq!(h.state(), right);
    }
}

/// Restored again by hand: the same file.
#[test]
fn health_checkers_copy_serves_the_file_restored_again() {
    let h = HealthChecker::new("hc-byhand");
    let right = h.once();
    for sh in shells() {
        h.fresh(WAS);
        h.keep_copy();
        h.runs(&sh);
        assert_eq!(h.state(), right);
    }
}

/// Another /var is mounted, with a file of its own, its ID right or not: both
/// stay, and the right one is made whole once it's back.
#[test]
fn health_checkers_copy_and_another_vars_file_both_stay() {
    // autorewritten
    let h = HealthChecker::new("hc-other");
    let right = h.once();
    let shells = shells();
    for (sh, id) in shells.iter().flat_map(|sh| [(sh, "269"), (sh, "281")]) {
        h.half_written(50);
        let half = h.state();
        h.unmount_var();
        let other = format!(
            "LAST_WORKING_BTRFS_ID={id}\nLAST_WORKING_SNAPSHOT=@/.snapshots/2/snapshot\nnew=1\n"
        );
        std::fs::create_dir_all(h.file().parent().unwrap()).unwrap();
        std::fs::write(h.file(), &other).unwrap();
        let said = h.fails(sh);
        assert_has!(said, "another /var is mounted");
        assert_has!(said, h.kept().to_str().unwrap());
        assert_eq!(h.text(), other);
        assert_eq!(std::fs::read_to_string(h.kept()).unwrap(), WAS);

        std::fs::remove_dir_all(h.p("target/var/lib")).unwrap();
        h.mount_var();
        assert_eq!(h.state(), half);
        h.runs(sh);
        assert_eq!(h.state(), right);
    }
}

#[test]
fn health_checkers_state_changed_since_stays_until_the_copy_is_removed() {
    // autorewritten
    let h = HealthChecker::new("hc-since");
    for sh in shells() {
        h.half_written(50);
        std::fs::write(h.file(), WAS.replace("C=y", "C=z")).unwrap();
        age(&h.file());
        let was = h.state();
        h.fails(&sh);
        assert_eq!(h.state(), was);
        // As the message says.
        std::fs::remove_file(h.kept()).unwrap();
        h.runs(&sh);
        assert_eq!(h.state(), was.replace("=269", "=281"));
    }
}

#[test]
fn health_checkers_copy_that_isnt_whole_or_no_file_is_never_used() {
    // autorewritten
    use std::os::unix::fs::symlink;
    let h = HealthChecker::new("hc-spoilt");
    for sh in shells() {
        for bad in ["empty", "cut", "link", "gone", "directory"] {
            h.half_written(50);
            let half = h.state();
            let (kept, whole) = (h.kept(), h.p("whole"));
            std::fs::rename(&kept, &whole).unwrap();
            match bad {
                "empty" => std::fs::write(&kept, ""),
                "cut" => std::fs::write(&kept, "A=1\nLAST_WORKING_SNAPSHOT="),
                "link" => symlink(&whole, &kept),
                "gone" => symlink("nothing", &kept),
                _ => std::fs::create_dir(&kept),
            }
            .unwrap();
            assert_has!(h.fails(&sh), "isn't whole", "{sh:?} {bad}");
            assert_eq!(h.state(), half, "{bad}");
        }
    }
}

#[test]
fn health_checkers_half_a_copy_goes_when_the_id_is_right() {
    // autorewritten
    let h = HealthChecker::new("hc-halfcopy");
    h.path_has_id("269");
    for sh in shells() {
        h.fresh(WAS);
        std::fs::write(h.p("run/health-check.state.new"), "A=").unwrap();
        let was = h.state();
        h.runs(&sh);
        assert_eq!((h.state(), h.left()), (was, 0));
    }
}

/// crypto-7: a LUKS2 container with a passphrase and a systemd-tpm2 token,
/// no kept header: the new header has no token, and the text-mode load must
/// say so.
#[test]
#[ignore = "crypto-7: a dropped systemd-tpm2 token is not said in the text plan"]
fn a_dropped_tpm2_token_is_said_in_the_text_plan() {
    // autorewritten
    let header = format!(
        r#", "keyslots": [{ARGON2_SLOT0}, {{"id": "1", "type": "luks2", "key_bits": 512, "kdf": "pbkdf2", "kdf_hash": "sha512", "kdf_iterations": 1000}}], "tokens": [{{"id": "0", "type": "systemd-tpm2", "keyslots": ["1"]}}]"#
    );
    let b = built_from(&data_luks(&header, None, &["luks"]), &[]);
    assert_empty!(b.problems);
    let steps = every_step(&b);
    assert_has!(steps, "cryptsetup luksFormat ");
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
    // autorewritten
    let t = TempDir::new("uki-sizes");
    std::fs::write(t.path().join("a.efi"), [0u8; 10]).unwrap();
    std::fs::write(t.path().join("b.efi"), [0u8; 20]).unwrap();
    let passes = |first: &str, size: &str| {
        let mut sh = Command::new("sh");
        sh.args(["-c", crate::load::gentoo_bls::UKI_SIZES, "sh"]);
        sh.arg(t.path().join(first)).arg(size);
        // A later good one doesn't hide an earlier bad one.
        sh.arg(t.path().join("b.efi")).arg("20");
        sh.output().unwrap().status.success()
    };
    assert!(passes("a.efi", "10"));
    assert!(!passes("a.efi", "11"), "a short UKI passed");
    assert!(!passes("a.efi", "9"), "a long UKI passed");
    assert!(!passes("gone.efi", "10"), "a missing UKI passed");
}

/// Where the boot stage runs grub-install or grub-mkconfig, the metadata of
/// the files in GRUB's directory is kept before anything of it runs in the
/// chroot, and put back after the last step that writes there (setfiles
/// too), before the atimes (load/grubmeta.rs).
#[test]
fn grubs_files_get_their_metadata_back_after_grub_install() {
    // autorewritten
    for (guest, dir) in [
        ("mx25", "/boot/grub"),
        ("debian13", "/boot/grub"),
        ("arch", "/boot/grub"),
        ("endeavouros-grub", "/boot/grub"),
        ("nixos2605", "/boot/grub"),
        ("fedora44", "/boot/grub2"),
        ("fedora44-uefi", "/boot/grub2"),
        ("tumbleweed", "/boot/grub2"),
        ("mageia10", "/boot/grub2"),
    ] {
        let b = built_from(&corpus_json(guest), &[]);
        let commands = b.stage(Stage::Boot).iter().filter(|c| !c.is_note());
        let boot: Vec<String> = commands.map(|c| c.argv.join(" ")).collect();
        let at = |what: &str| -> Vec<usize> {
            let steps = 0..boot.len();
            steps.filter(|&i| boot[i].contains(what)).collect()
        };
        let keeps = at(&format!(" grub-meta keep /mnt/bko-target {dir}"));
        let backs = at(&format!(" grub-meta back /mnt/bko-target {dir}"));
        let (&[keep], &[back]) = (&keeps[..], &backs[..]) else {
            panic!("{guest}: {keeps:?} {backs:?} {boot:#?}");
        };
        let (chroots, atimes) = (at("chroot /mnt/bko-target"), at("atimes.before"));
        assert!(keep < chroots[0], "{guest}: {boot:#?}");
        assert!(*chroots.last().unwrap() < back, "{guest}: {boot:#?}");
        assert_eq!(atimes[0] + 1, keep, "{guest}: {boot:#?}");
        assert_eq!(atimes[1], back + 1, "{guest}: {boot:#?}");
    }
}

/// Nothing there runs GRUB's programs.
#[test]
fn no_metadata_is_kept_where_grubs_programs_dont_run() {
    // autorewritten
    for guest in [
        "aerynos",
        "omarchy",
        "solus49",
        "kinoite44",
        "microos",
        "deepin25",
        "guix15",
        "freebsd15",
        "omnios58",
    ] {
        let b = built_from(&corpus_json(guest), &[]);
        assert_lacks!(steps(&b, Stage::Boot), "grub-meta", "{guest}");
    }
}

#[test]
fn a_loader_that_load_cant_install_is_refused() {
    // autorewritten
    for (mode, firmware) in [("uefi", "UEFI"), ("bios", "BIOS")] {
        let loader = format!(r#"{{"name": "gummiboot", "firmware": "{mode}", "via_shim": false}}"#);
        let mode = format!("\"{mode}\"");
        let changes = [("firmware.mode", &*mode), ("boot.loader", &loader)];
        let b = built_from(&changed(&sample::bios_mbr(), &changes), &[]);
        let refused =
            format!("boot loader gummiboot ({firmware}) isn't one bko-holt load can install");
        assert_one_is!(b.problems, refused);
    }
}

/// `bko-holt rewrite` edits the restored system's files for the new type, and
/// after the boot stage is run again to check them.
#[test]
fn reformat_rewrites_the_systems_files_and_checks_them() {
    // autorewritten
    let b = built_from(&sample::bios_mbr(), &["--reformat", "/=xfs"]);
    let rewrites: Vec<&[String]> = b
        .stage(Stage::Boot)
        .iter()
        .map(|c| c.argv.as_slice())
        .filter(|argv| argv.get(1).is_some_and(|word| word == "rewrite"))
        .collect();
    let options: Vec<String> = rewrites.iter().map(|argv| argv[4..].join(" ")).collect();
    assert_eq!(options, ["--reformat /=xfs", "--check --reformat /=xfs"]);
}

/// So that the restored system keeps what was done to it.
#[test]
fn the_restores_log_is_copied_into_the_restored_system() {
    // autorewritten
    let b = built_from(&sample::bios_mbr(), &[]);
    let boot = b.stage(Stage::Boot).iter();
    let copies: Vec<&[String]> = boot
        .map(|c| c.argv.as_slice())
        .filter(|argv| argv.get(1).is_some_and(|word| word == "log-copy"))
        .collect();
    assert_eq!(copies.len(), 1);
    let (from, to) = ("/mnt/bko-target", "/mnt/bko-target/var/log/bko-holt");
    assert_eq!(copies[0][2..], [from, to]);
}
