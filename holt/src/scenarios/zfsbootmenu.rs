use super::{ZBM_LTS, ZBM_MAINLINE, arr, run, s, set_at, u, zfsbootmenu};
use crate::json::Value;
use crate::load::RUN_DIR;

/// `ZFSBootMenu`'s dump (`v`, changed by `change` first) planned onto sda
/// with load's arguments `extra`.
fn zbm_plan(
    enc: bool,
    extra: &[&str],
    change: impl Fn(&mut Value),
) -> (Value, crate::load::commands::Built) {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let (t, runner) = zfsbootmenu(enc);
    let mut v = run(&t, true, runner);
    change(&mut v);
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a = vec!["l.json".to_string()];
    a.extend(extra.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    (
        v,
        commands::build(
            &l,
            &o,
            &Mapping {
                pairs: vec![("vda".into(), "sda".into())],
                ..Mapping::default()
            },
        ),
    )
}

/// void-zbm read back and planned: the loader named zfsbootmenu from
/// `BootCurrent`'s image; boot.zfsbootmenu with both images (version, kernel,
/// SHA-256, embedded command line), the pool and both BEs with their /boot;
/// one hinted source for the inactive BE.  The plan makes every dataset
/// with its user properties intact, mounts void-6.12 under run/bko-be and
/// takes it away at the boot stage's start, remakes only the booted BE's
/// initramfs, installs no loader, and remakes both NVRAM entries in the
/// source's order.
#[test]
fn zfsbootmenu_guest() {
    use crate::load::{Stage, commands::Cmd};
    use crate::zfsbootmenu::sample;
    let (v, b) = zbm_plan(false, &[], |_| {});
    assert_eq!(s(&v, &["os", "id"]), "void");
    let w: Vec<&str> = arr(&v, &["warnings"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(w.is_empty(), "{w:?}");
    // The loader, from BootCurrent's file.
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "zfsbootmenu");
    assert!(l.get("package").unwrap().is_null());
    let why: Vec<&str> = arr(l, &["evidence"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(
        why,
        [
            "firmware booted \\EFI\\ZBM\\VMLINUZ.EFI",
            "that is a ZFSBootMenu image (EFI/ZBM/VMLINUZ.EFI)"
        ]
    );
    for (p, ver) in [
        ("linux-mainline", "6.18_1"),
        ("zfs", "2.4.0_1"),
        ("dracut", "106_1"),
    ] {
        assert_eq!(s(&v, &["boot", "packages", p]), ver, "{p}");
    }
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "dracut");
    // boot.zfsbootmenu.
    let z = v.at(&["boot", "zfsbootmenu"]).unwrap();
    let images = arr(z, &["images"]);
    let paths: Vec<(&str, &str)> = images
        .iter()
        .map(|i| (s(i, &["path"]), s(i, &["why"])))
        .collect();
    assert_eq!(
        paths,
        [
            ("EFI/ZBM/VMLINUZ-BACKUP.EFI", "it is in a zbm directory"),
            ("EFI/ZBM/VMLINUZ.EFI", "it is in a zbm directory")
        ]
    );
    let i = &images[1];
    let zbm = sample::uki(
        sample::RELEASE_OSREL,
        sample::RELEASE_CMDLINE,
        sample::RELEASE_KERNEL,
        true,
    );
    assert_eq!(s(i, &["sha256"]), crate::bytes::sha256_hex(&zbm));
    assert_eq!(u(i, &["size"]), zbm.len() as u64);
    assert_eq!(
        (s(i, &["esp_device"]), s(i, &["esp_mount"])),
        ("vda1", "/boot/efi")
    );
    assert!(i.get("version").unwrap().is_null());
    assert_eq!(s(i, &["osrel"]), "Void Linux");
    assert_eq!(s(i, &["kernel"]), sample::RELEASE_KERNEL);
    assert_eq!(s(i, &["stub"]), "systemd-stub 256.6");
    assert_eq!(s(i, &["cmdline"]), sample::RELEASE_CMDLINE);
    assert_eq!(s(z, &["pools", "0", "name"]), "zroot");
    assert_eq!(s(z, &["pools", "0", "bootfs"]), "zroot/ROOT/void");
    let bes = arr(z, &["bes"]);
    let got: Vec<(&str, bool, bool, bool)> = bes
        .iter()
        .map(|b| {
            (
                s(b, &["dataset"]),
                b.get("bootfs").unwrap().as_bool().unwrap(),
                b.get("mounted").unwrap().as_bool().unwrap(),
                b.get("read").unwrap().as_bool().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            ("zroot/ROOT/void", true, true, true),
            ("zroot/ROOT/void-6.12", false, false, true)
        ]
    );
    let names = |b: &Value, k: &str| -> Vec<String> {
        arr(b, &[k])
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect()
    };
    assert_eq!(
        names(&bes[0], "kernels"),
        [
            format!("vmlinuz-{ZBM_LTS}"),
            format!("vmlinuz-{ZBM_MAINLINE}")
        ]
    );
    assert_eq!(
        names(&bes[0], "initramfs"),
        [
            format!("initramfs-{ZBM_LTS}.img"),
            format!("initramfs-{ZBM_MAINLINE}.img")
        ]
    );
    assert_eq!(names(&bes[1], "kernels"), [format!("vmlinuz-{ZBM_LTS}")]);
    assert_eq!(
        names(&bes[1], "initramfs"),
        [format!("initramfs-{ZBM_LTS}.img")]
    );
    assert!(bes[0].get("origin").unwrap().is_null());
    assert_eq!(s(&bes[1], &["origin"]), "zroot/ROOT/void@pre-mainline");
    assert_eq!(
        s(&bes[0], &["commandline"]),
        "loglevel=4 console=tty0 console=ttyS0,115200n8"
    );
    assert_eq!(s(&bes[0], &["commandline_from"]), "zroot/ROOT");
    assert_eq!(s(&bes[1], &["commandline"]), "%{parent} bko.be=void-6.12");
    assert_eq!(s(&bes[1], &["commandline_from"]), "zroot/ROOT/void-6.12");
    // One hinted source: the inactive BE, read-only.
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
    assert_eq!(
        hinted,
        [(
            "/run/bko-be/void-6.12",
            "zroot/ROOT/void-6.12",
            "ro,zfsutil,nodev,nosuid,noexec"
        )]
    );

    // The plan.
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let text = |st: Stage| -> String { b.stage(st).iter().map(Cmd::shell).collect() };
    let asm = text(Stage::Assemble);
    let create = asm
        .lines()
        .find(|l| l.starts_with("zpool create "))
        .expect(&asm);
    for w in [
        "-o compatibility=openzfs-2.3-linux",
        "-o autotrim=on",
        "-O mountpoint=none",
        "-R /mnt/bko-target zroot /dev/sda2",
    ] {
        assert!(create.contains(w), "{w}: {create}");
    }
    assert!(!create.contains("bootfs"), "{create}");
    assert!(asm.contains("zpool reguid -g 999 zroot\n"), "{asm}");
    // The user properties, ':' in the name, spaces and %{parent} in the
    // value, quoted for the shell but otherwise as the source had them.
    let fmt = text(Stage::Format);
    assert!(fmt.contains("zfs create -u -o mountpoint=none -o 'org.zfsbootmenu:commandline=loglevel=4 console=tty0 console=ttyS0,115200n8' zroot/ROOT\n"), "{fmt}");
    assert!(fmt.contains("zfs create -u -o mountpoint=/ -o canmount=noauto -o 'org.zfsbootmenu:commandline=%{parent} bko.be=void-6.12' zroot/ROOT/void-6.12\n"), "{fmt}");
    let mk = b
        .stage(Stage::Format)
        .iter()
        .find(|c| c.argv.last().map(String::as_str) == Some("zroot/ROOT/void-6.12"))
        .unwrap();
    assert!(
        mk.argv
            .contains(&"org.zfsbootmenu:commandline=%{parent} bko.be=void-6.12".to_string()),
        "{:?}",
        mk.argv
    );
    assert!(
        fmt.contains("zpool set bootfs=zroot/ROOT/void zroot\n"),
        "{fmt}"
    );
    assert!(!fmt.contains('@'), "no snapshot or clone is made: {fmt}");
    assert!(b.notes.iter().any(|n| n == "ZFS: void-6.12 (zroot/ROOT/void-6.12) was a clone of void's snapshots; it comes back as a full copy (no snapshot is remade)"), "{:?}", b.notes);
    // Mounts: the booted BE at /, then the inactive one at run/bko-be.
    let mt = text(Stage::Mount);
    let root = mt.find("zfs mount zroot/ROOT/void\n").expect(&mt);
    let be = mt
        .find("mount -t zfs -o zfsutil zroot/ROOT/void-6.12 /mnt/bko-target/run/bko-be/void-6.12\n")
        .expect(&mt);
    let esp = mt
        .find("mount -t vfat -o defaults /dev/sda1 /mnt/bko-target/boot/efi\n")
        .expect(&mt);
    assert!(root < be && root < esp, "{mt}");
    assert!(!mt.contains("zfs mount zroot/ROOT/void-6.12"), "{mt}");
    // The boot stage: the BE taken away first, the booted BE's initramfs,
    // no loader install, both entries in the source's order.
    let bt = text(Stage::Boot);
    let um = bt
        .find("umount /mnt/bko-target/run/bko-be/void-6.12'\n")
        .expect(&bt);
    let rm = bt.find("rmdir /mnt/bko-target/run/bko-be; }").expect(&bt);
    let dracut = bt.find("dracut --force --kver").expect(&bt);
    assert!(um < rm && rm < dracut, "{bt}");
    // load's own mount points removed with the restored /run's times kept
    // (stick-stacks.md N3): the rmdirs change /run's mtime, which the
    // restore set to the source's.
    assert!(
        bt.contains("sh -c 'r=; if [ -d /mnt/bko-target/run ] && [ ! -L /mnt/bko-target/run ]; then r=$(mktemp) && touch -r /mnt/bko-target/run \"$r\" || { rm -f \"$r\"; exit 1; }; fi; { [ ! -d /mnt/bko-target/run/bko-be/void-6.12 ] || rmdir /mnt/bko-target/run/bko-be/void-6.12; } && { [ ! -d /mnt/bko-target/run/bko-be ] || rmdir /mnt/bko-target/run/bko-be; }; s=$?; [ -z \"$r\" ] || { touch -c -r \"$r\" /mnt/bko-target/run; rm -f \"$r\"; }; exit $s'\n"),
        "{bt}"
    );
    assert_eq!(bt.matches("dracut --force").count(), 1, "{bt}");
    for no in ["grub", "bootctl", "refind", "xbps-reconfigure", "BOOTX64"] {
        assert!(!bt.contains(no), "{no}: {bt}");
    }
    let backup = bt.find("efibootmgr --quiet --create --disk /dev/sda --part 1 --label 'ZFSBootMenu (Backup)' --loader '\\EFI\\ZBM\\VMLINUZ-BACKUP.EFI'\n").expect(&bt);
    let main = bt.find("efibootmgr --quiet --create --disk /dev/sda --part 1 --label ZFSBootMenu --loader '\\EFI\\ZBM\\VMLINUZ.EFI'\n").expect(&bt);
    assert!(dracut < backup && backup < main, "{bt}");
    assert_eq!(bt.matches("efibootmgr").count(), 2, "{bt}");
    let sha = crate::bytes::sha256_hex(&zbm);
    assert!(
        b.notes.iter().any(|n| *n == format!("ZFSBootMenu: its image EFI/ZBM/VMLINUZ.EFI on the ESP at /boot/efi (version not recorded (its .osrel is its build system's, Void Linux), kernel {}, SHA-256 {sha}) comes back with the ESP; nothing is installed", sample::RELEASE_KERNEL)),
        "{:?}",
        b.notes
    );
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("ZFSBootMenu: its image EFI/ZBM/VMLINUZ-BACKUP.EFI ")),
        "{:?}",
        b.notes
    );
    assert!(b.notes.iter().any(|n| n.starts_with("ZFSBootMenu: only the booted boot environment's initramfs is remade; void-6.12's /boot stay as restored")), "{:?}", b.notes);
    assert!(
        !b.notes.iter().any(|n| n.contains("BOOTX64.EFI")),
        "{:?}",
        b.notes
    );
    assert!(!bt.contains("cmp -s"), "no key file: {bt}");
    // --no-nvram: no entry, and a note that the copy can't boot alone.
    let (_, b) = zbm_plan(false, &["--no-nvram"], |_| {});
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(!bt.contains("efibootmgr"), "{bt}");
    assert!(b.notes.iter().any(|n| n.starts_with("ZFSBootMenu: --no-nvram: no NVRAM entry is made, and the ESP has no ZFSBootMenu image at EFI/BOOT/BOOTX64.EFI")), "{:?}", b.notes);
    // An entry with optional data (a source made with efibootmgr -u):
    // passed again as UCS-2 text; binary data from a file.
    let with_data = |extra: &[u8]| {
        let extra = extra.to_vec();
        move |v: &mut Value| {
            let Some(Value::Arr(es)) = v.at(&["boot", "efi", "entries"]).cloned() else {
                panic!()
            };
            let mut es = es;
            let Value::Obj(o) = &mut es[0] else { panic!() };
            for (k, x) in o.iter_mut() {
                match k.as_str() {
                    "load_option_hex" => {
                        *x = Value::from(format!(
                            "{}{}",
                            x.as_str().unwrap(),
                            extra.iter().map(|b| format!("{b:02x}")).collect::<String>()
                        ));
                    }
                    "optional_data_bytes" => *x = Value::from(extra.len() as u64),
                    _ => {}
                }
            }
            set_at(v, &["boot", "efi", "entries"], Value::Arr(es));
        }
    };
    let text_arg: Vec<u8> = "zbm.prefer=zroot/ROOT/void-6.12!"
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    let (_, b) = zbm_plan(false, &[], with_data(&text_arg));
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(bt.contains("--label 'ZFSBootMenu (Backup)' --loader '\\EFI\\ZBM\\VMLINUZ-BACKUP.EFI' --unicode 'zbm.prefer=zroot/ROOT/void-6.12!'\n"), "{bt}");
    assert!(
        bt.contains("--label ZFSBootMenu --loader '\\EFI\\ZBM\\VMLINUZ.EFI'\n"),
        "{bt}"
    );
    let (_, b) = zbm_plan(false, &[], with_data(&[1, 2, 0xff]));
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    let f = format!("{RUN_DIR}/efi-optional-data-0000");
    assert!(
        bt.contains(&format!("sh -c 'printf '\\''\\001\\002\\377'\\'' > {f}'\n")),
        "{bt}"
    );
    assert!(
        bt.contains(&format!(
            "--loader '\\EFI\\ZBM\\VMLINUZ-BACKUP.EFI' --append-binary-args {f}\n"
        )),
        "{bt}"
    );
}

/// What load refuses for `ZFSBootMenu`: the BEs' pool not in the layout, a
/// bootfs not among the datasets, no image on an ESP fstab mounts.
#[test]
fn zfsbootmenu_refusals() {
    let (_, b) = zbm_plan(false, &[], |v| {
        set_at(
            v,
            &["boot", "zfsbootmenu", "pools"],
            crate::json::parse(r#"[{"name": "tank", "bootfs": null}]"#).unwrap(),
        );
    });
    assert!(b.problems.iter().any(|p| p == "ZFSBootMenu: its boot environments' pool tank isn't in the layout, so nothing it boots would be restored"), "{:?}", b.problems);
    let (_, b) = zbm_plan(false, &[], |v| {
        set_at(
            v,
            &["boot", "zfsbootmenu", "pools"],
            crate::json::parse(r#"[{"name": "zroot", "bootfs": "zroot/ROOT/gone"}]"#).unwrap(),
        );
    });
    assert!(b.problems.iter().any(|p| p == "ZFSBootMenu: pool zroot's bootfs zroot/ROOT/gone isn't among the layout's datasets, so ZFSBootMenu would have no default boot environment"), "{:?}", b.problems);
    let (_, b) = zbm_plan(false, &[], |v| {
        set_at(v, &["storage", "fstab"], Value::Arr(vec![]));
    });
    assert!(
        b.problems.iter().any(|p| p == "ZFSBootMenu: no image of it is on an ESP that fstab mounts and this layout makes (EFI/ZBM/VMLINUZ-BACKUP.EFI on /boot/efi, EFI/ZBM/VMLINUZ.EFI on /boot/efi), so the restore wouldn't bring it back"),
        "{:?}",
        b.problems
    );
}

/// void-zbm-enc: the passphrase lives in /etc/zfs/zroot.key inside the
/// encrypted BE.  Without --key-file the plan says which file holds it;
/// with it, the pool is made with the given file, the restored key file is
/// checked against it, and keylocation and keysource come back as the
/// source's.
#[test]
fn zfsbootmenu_encrypted() {
    use crate::load::{Stage, commands::Cmd};
    let (v, b) = zbm_plan(true, &[], |_| {});
    assert_eq!(s(&v, &["boot", "loader", "name"]), "zfsbootmenu");
    assert_eq!(
        s(
            &v,
            &["storage", "zfs", "tools", "datasets", "0", "keylocation"]
        ),
        "file:///etc/zfs/zroot.key"
    );
    assert!(
        b.problems.iter().any(|p| p == "ZFS encryption root zroot: give its new key with --key-file zroot=FILE (the source keeps its passphrase in /etc/zfs/zroot.key, inside the encrypted datasets: give that passphrase)"),
        "{:?}",
        b.problems
    );
    let (_, b) = zbm_plan(
        true,
        &["--key-file", "zroot=/root/zroot-passphrase"],
        |_| {},
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let text = |st: Stage| -> String { b.stage(st).iter().map(Cmd::shell).collect() };
    let asm = text(Stage::Assemble);
    let create = asm
        .lines()
        .find(|l| l.starts_with("zpool create "))
        .expect(&asm);
    for w in [
        "-O encryption=aes-256-gcm",
        "-O keyformat=passphrase",
        "-O keylocation=file:///root/zroot-passphrase",
        "-O org.zfsbootmenu:keysource=zroot/ROOT/void",
    ] {
        assert!(create.contains(w), "{w}: {create}");
    }
    let bt = text(Stage::Boot);
    // The same key, or one newline more or less at the end (libzfs drops
    // one from a passphrase: the ZFSBootMenu guide's `echo ... >` key file).
    let check = bt.find("sh -c 'cmp -s /root/zroot-passphrase /mnt/bko-target/etc/zfs/zroot.key || echo | cat /mnt/bko-target/etc/zfs/zroot.key - | cmp -s /root/zroot-passphrase - || echo | cat /root/zroot-passphrase - | cmp -s - /mnt/bko-target/etc/zfs/zroot.key || { echo '\\''ZFS encryption root zroot: the restored /etc/zfs/zroot.key is not the key --key-file zroot=/root/zroot-passphrase gave").expect(&bt);
    let loc = bt
        .find("zfs set keylocation=file:///etc/zfs/zroot.key zroot\n")
        .expect(&bt);
    let dracut = bt.find("dracut --force --kver").expect(&bt);
    // The key check is a key step: before RUN_DIR/keys is wiped, and both
    // before the boot environments are unmounted (holt-json.md's open
    // question 25).
    let wipe = bt
        .find(&format!("\nrm -rf {RUN_DIR}/keys\n"))
        .expect(&bt);
    assert!(
        check < wipe
            && wipe
                < bt.find("umount /mnt/bko-target/run/bko-be/void-6.12'\n")
                    .unwrap()
            && check < loc
            && loc < dracut,
        "{bt}"
    );
    assert_eq!(bt.matches("cmp -s").count(), 3, "{bt}");
    assert!(
        !bt.contains("> /mnt/bko-target/etc/zfs/zroot.key")
            && !bt.contains("install -m 400 /root/zroot-passphrase"),
        "the restored key file is never rewritten: {bt}"
    );
    // A raw or hex key without a separate keystore still requires --key-file,
    // rather than encrypting the pool with an unpersisted ephemeral RAM key.
    for fmt in ["raw", "hex"] {
        let (_, b) = zbm_plan(true, &[], |v| {
            let Some(Value::Arr(mut ds)) = v.at(&["storage", "zfs", "tools", "datasets"]).cloned()
            else {
                panic!()
            };
            set_at(&mut ds[0], &["keyformat"], Value::from(fmt));
            set_at(v, &["storage", "zfs", "tools", "datasets"], Value::Arr(ds));
        });
        assert!(
            b.problems.iter().any(|p| p == &format!("ZFS encryption root zroot: give its new key with --key-file zroot=FILE (the source keeps its {fmt} key in /etc/zfs/zroot.key, inside the encrypted datasets: give that key)")),
            "{fmt}: {:?}",
            b.problems
        );
    }
    // A raw key is read whole: byte for byte only.
    let (_, b) = zbm_plan(true, &["--key-file", "zroot=/root/zroot-key"], |v| {
        let Some(Value::Arr(mut ds)) = v.at(&["storage", "zfs", "tools", "datasets"]).cloned()
        else {
            panic!()
        };
        set_at(&mut ds[0], &["keyformat"], Value::from("raw"));
        set_at(v, &["storage", "zfs", "tools", "datasets"], Value::Arr(ds));
    });
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        bt.contains("sh -c 'cmp -s /root/zroot-key /mnt/bko-target/etc/zfs/zroot.key || { echo "),
        "{bt}"
    );
    assert_eq!(bt.matches("cmp -s").count(), 1, "{bt}");
}
