//! elementary OS 8 (docs/design/elementary.md) read back and planned.

use super::{ELEMENTARY_KV, arr, elementary, run, s};
use crate::json::Value;
use crate::load::RUN_DIR;
use crate::sys::FakeRunner;
use crate::testutil::Tree;

/// elementary OS's plan from a tree, the source disk vda going to vdb.
fn elementary_plan(t: &Tree) -> (Value, crate::load::commands::Built) {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let v = run(t, true, FakeRunner::default());
    let l = Layout::from_json(v.clone()).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
        unreachable!()
    };
    (
        v,
        commands::build(
            &l,
            &o,
            &Mapping {
                pairs: vec![("vda".into(), "vdb".into())],
                ..Mapping::default()
            },
        ),
    )
}

/// elementary OS 8 read back and planned (docs/design/elementary.md, E2):
/// supported by its ID; GRUB through shim in EFI/ubuntu from `BootCurrent`;
/// the ESP's distinst layout (the stub, its grub/ directory, the fallback
/// shim); the `data` VG on the PV, `root` on /.  load makes the PV and the
/// group again with their UUIDs, runs update-initramfs, Ubuntu's
/// grub-install into EFI/ubuntu with no NVRAM write (shim and the signed
/// GRUB again, and a stub that points at /boot/grub), update-grub (not
/// grub-mkconfig) with os-prober off, and makes the shim entry again.
#[test]
fn elementary_guest() {
    use crate::load::{Stage, commands::Cmd};
    let k = ELEMENTARY_KV;
    for luks in [false, true] {
        let (v, b) = elementary_plan(&elementary(luks));
        assert_eq!(s(&v, &["os", "id"]), "elementary");
        assert_eq!(s(&v, &["os", "version_id"]), "8");
        assert_eq!(s(&v, &["os", "version_codename"]), "circe");
        assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
        assert_eq!(v.at(&["firmware", "secure_boot"]), Some(&Value::Bool(true)));
        let l = v.at(&["boot", "loader"]).unwrap();
        assert_eq!(s(l, &["name"]), "grub");
        assert_eq!(l.get("via_shim"), Some(&Value::Bool(true)));
        assert_eq!(s(l, &["package"]), "grub-efi-amd64-signed");
        assert_eq!(s(l, &["shim_package"]), "shim-signed");
        assert_eq!(s(&v, &["boot", "grub", "dir"]), "/boot/grub");
        assert_eq!(
            s(&v, &["boot", "initramfs", "generator"]),
            "initramfs-tools"
        );
        let kernels = arr(&v, &["boot", "kernels", "installed"]);
        assert_eq!(
            kernels.len(),
            1,
            "{}",
            v.at(&["boot", "kernels"]).unwrap().compact()
        );
        assert_eq!(s(&kernels[0], &["version"]), k);
        let esp = v.at(&["boot", "esps", "0"]).unwrap();
        assert_eq!(s(esp, &["mounted_at"]), "/boot/efi");
        let files: Vec<(&str, Option<&str>)> = arr(esp, &["contents", "files"])
            .iter()
            .map(|f| (s(f, &["path"]), f.get("same_as").and_then(Value::as_str)))
            .collect();
        assert!(
            files.contains(&("EFI/BOOT/BOOTX64.EFI", Some("EFI/ubuntu/shimx64.efi"))),
            "{files:?}"
        );
        for f in [
            "EFI/ubuntu/grub.cfg",
            "EFI/ubuntu/grub/grub.cfg",
            "EFI/ubuntu/BOOTX64.CSV",
            "EFI/BOOT/fbx64.efi",
        ] {
            assert!(files.iter().any(|(p, _)| *p == f), "{f}: {files:?}");
        }
        let vg = v.at(&["storage", "lvm", "volume_groups", "0"]).unwrap();
        assert_eq!(s(vg, &["name"]), "data");
        assert_eq!(
            s(vg, &["physical_volumes", "0", "device"]),
            if luks { "dm-0" } else { "vda2" }
        );
        assert_eq!(s(vg, &["logical_volumes", "0", "name"]), "root");
        assert_eq!(s(vg, &["logical_volumes", "1", "name"]), "swap");
        let fstab = arr(&v, &["storage", "fstab"]);
        let root = fstab.iter().find(|e| s(e, &["file"]) == "/").unwrap();
        assert_eq!(s(root, &["spec"]), "/dev/mapper/data-root");
        assert_eq!(
            s(root, &["resolves_to"]),
            if luks { "dm-1" } else { "dm-0" }
        );
        if luks {
            assert_eq!(s(&v, &["storage", "crypttab", "0", "name"]), "cryptdata");
            assert_eq!(s(&v, &["storage", "crypttab", "0", "resolves_to"]), "vda3");
        }
        assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));

        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let asm: String = b.stage(Stage::Assemble).iter().map(Cmd::shell).collect();
        let pv = if luks {
            "/dev/mapper/cryptdata"
        } else {
            "/dev/vdb2"
        };
        let lvm = |rest: &str| format!("--devicesfile '' --devices {pv} {rest}\n");
        let lines = [
            format!(
                "pvcreate {}",
                lvm(&format!(
                    "--uuid Hc7n2m-aaaa-bbbb-cccc-dddd-eeee-ffffff --restorefile {RUN_DIR}/lvm/data.vg {pv}"
                ))
            ),
            format!(
                "vgcfgrestore {}",
                lvm(&format!("--file {RUN_DIR}/lvm/data.vg data"))
            ),
            format!("vgchange {}", lvm("--activate y data")),
        ];
        let mut at = 0;
        for l in &lines {
            let i = asm[at..]
                .find(l.as_str())
                .unwrap_or_else(|| panic!("{l} not after {at}: {asm}"))
                + at;
            at = i + l.len();
        }
        if luks {
            let open = asm
                .find("cryptsetup open --persistent --allow-discards /dev/vdb3 cryptdata\n# LUKS2 on /dev/vdb3: cryptsetup open exits 0 even when it can't make the flags persistent\n# check: /dev/vdb3's LUKS2 header has exactly the source's persistent flags (allow-discards) (read back by bko-holt's own probe)\n")
                .expect(&asm);
            assert!(
                asm.contains("cryptsetup luksFormat ")
                    && asm.contains(" --uuid=e1e01005-6b0a-4d6c-9a2e-8f7e1d2c3b4a /dev/vdb3\n")
                    && open < asm.find("pvcreate ").unwrap(),
                "{asm}"
            );
        }
        let f: String = b.stage(Stage::Format).iter().map(Cmd::shell).collect();
        assert!(
            f.contains("/dev/mapper/data-root\n")
                && f.contains("mkswap ")
                && f.contains("mkfs.fat "),
            "{f}"
        );
        let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
        let i = bt
            .find(&format!(
                "chroot /mnt/bko-target sh -c {}\n",
                crate::load::shell_quote(crate::load::commands::UPDATE_INITRAMFS_RESUME)
            ))
            .expect(&bt);
        let g = bt.find("chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=ubuntu --no-nvram\n").expect(&bt);
        let off = bt.find("[ ! -e /mnt/bko-target/usr/bin/os-prober ] || mount --bind /mnt/bko-target/usr/bin/true /mnt/bko-target/usr/bin/os-prober").expect(&bt);
        let cfg = bt
            .find("chroot /mnt/bko-target env LANG=C update-grub\n")
            .expect(&bt);
        let nvram = bt.find("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'elementary OS 8' --loader '\\EFI\\ubuntu\\shimx64.efi'\n").expect(&bt);
        assert!(i < g && g < off && off < cfg && cfg < nvram, "{bt}");
        assert_eq!(bt.matches("grub-install").count(), 1, "{bt}");
        assert!(
            !bt.contains("grub-mkconfig")
                && !bt.contains("--removable")
                && !bt.contains("i386-pc")
                && !bt.contains("dracut"),
            "{bt}"
        );
    }
}
