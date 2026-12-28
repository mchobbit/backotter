// ---- Peppermint OS, Devuan edition (excalibur) ------------------------------

use super::{LINUX, MIB, arr, efi_load_option, luks1_header, plan_text, plan_text_of, put, run, s};
use crate::json::Value;
use crate::load::RUN_DIR;
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{ext, fat};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

/// Devuan 6's kernel, as the ISO has it.
const KV: &str = "6.12.86+deb13-amd64";
/// The ESP's PARTUUID and vfat volume ID; the LUKS1 container's UUID; the
/// ext4 root's (`ext::sample`'s).
const ESP_PARTUUID: &str = "9e99e000-0000-4000-8000-000000000001";
const ESP_ID: &str = "9E99-0001";
const LUKS: &str = "4c332896-0b0d-4f6e-94ed-713e3728b44a";
const ROOT: &str = "10111213-1415-1617-1819-1a1b1c1d1e1f";

/// The mapping's name, as Calamares's fstab module writes crypttab.
fn open_as() -> String {
    format!("luks-{LUKS}")
}

/// A load option of the firmware's own, as OVMF makes one for a disk with
/// nothing in NVRAM (the rehearsal's `BootCurrent`, "UEFI QEMU `NVMe` Ctrl
/// BKOPEPTEST 1"): `PciRoot(0x0)/Pci(0x4,0x0)/NVMe(0x1,...)`, no partition
/// and no file.
pub(super) fn firmware_nvme_option() -> Vec<u8> {
    let utf16 = |t: &str| -> Vec<u8> {
        t.encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect()
    };
    let mut path = vec![2u8, 1, 12, 0, 0xd0, 0x41, 0x03, 0x0a, 0, 0, 0, 0];
    path.extend([1u8, 1, 6, 0, 0, 4]);
    path.extend([3u8, 23, 16, 0, 1, 0, 0, 0]);
    path.extend([0u8; 8]);
    path.extend([0x7fu8, 0xff, 4, 0]);
    let mut out = vec![7u8, 0, 0, 0];
    out.extend(1u32.to_le_bytes());
    out.extend((path.len() as u16).to_le_bytes());
    out.extend(utf16("UEFI QEMU NVMe Ctrl BKOPEPTEST 1"));
    out.extend(path);
    out
}

/// peppermint-bootstrap.sh's install in small (docs/design/peppermint.md),
/// as the rehearsal's fifth run left it: GPT, p1 the ESP "EFI" at
/// /boot/efi, p2 "root" a LUKS1 container (`luks1_header`: slot 0 the
/// passphrase, slot 1 `/crypto_keyfile.bin`) opened as luks-UUID, ext4 on it
/// holding /boot; crypttab's key file with keyscript=/bin/cat;
/// `GRUB_ENABLE_CRYPTODISK=y`; shim, the signed GRUB, `MokManager`,
/// BOOTX64.CSV and GRUB's stub grub.cfg in EFI/BOOT only (pep-grub-tool's
/// grub-install --removable); NVRAM with only the firmware's own entries,
/// booted from the `NVMe`'s.  runit-init, initramfs-tools, cryptsetup-initramfs.
fn tree() -> Tree {
    use crate::efi::GLOBAL;
    let t = Tree::new("scn-peppermint");
    let k = KV;
    let mut img = vec![0u8; 100 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "9e99e000-0000-4000-8000-00000000d15c",
            parts: vec![
                (ESP, ESP_PARTUUID, 2048, 73727, 0, "EFI"),
                (
                    LINUX,
                    "9e99e000-0000-4000-8000-000000000002",
                    73728,
                    204_766,
                    0,
                    "root",
                ),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(71680, 0x9e99_0001, ""));
    put(&mut img, 73728, &luks1_header(LUKS));
    let root_fs = ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, "");
    let name = open_as();
    let hex = LUKS.replace('-', "");
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let (shim, grub, mm) = (vec![1u8; 300], vec![2u8; 400], vec![3u8; 200]);
    let full_cfg = format!(
        "insmod part_gpt\ninsmod cryptodisk\ninsmod luks\ninsmod gcry_rijndael\ninsmod gcry_sha256\ninsmod ext2\ncryptomount -u {hex}\nsearch --no-floppy --fs-uuid --set=root --hint='cryptouuid/{hex}' {ROOT}\nmenuentry 'Peppermint GNU/Linux' {{\n\tlinux\t/boot/vmlinuz-{k} root=/dev/mapper/{name} ro quiet splash\n\tinitrd\t/boot/initrd.img-{k}\n}}\n"
    );
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 71680, &img)
        .partition("vda", "vda2", "254:2", 2, 73728, 131_039, &img)
        .file("/sys/block/vda/device/model", "")
        .symlink(&format!("/dev/disk/by-partuuid/{ESP_PARTUUID}"), "../../vda1")
        .disk("dm-0", "253:0", &root_fs, 512)
        .file("/sys/block/dm-0/dm/name", format!("{name}\n"))
        .file("/sys/block/dm-0/dm/uuid", format!("CRYPT-LUKS1-{hex}-{name}\n"))
        .file("/sys/block/dm-0/slaves/vda2", "")
        .file("/sys/block/vda/vda2/holders/dm-0", "")
        .symlink(&format!("/dev/mapper/{name}"), "../dm-0")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("Boot0002"), firmware_nvme_option())
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 2, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 2, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file("/proc/self/mountinfo", format!("26 1 253:0 / / rw,relatime shared:1 - ext4 /dev/mapper/{name} rw\n27 26 254:1 / /boot/efi rw,relatime shared:2 - vfat /dev/vda1 rw,fmask=0022,dmask=0022\n"))
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n")
        .file("/etc/fstab", format!("# /etc/fstab: static file system information.\nUUID={ESP_ID}                            /boot/efi      vfat    defaults   0 2\n/dev/mapper/{name} /              ext4    defaults   0 1\ntmpfs                                     /tmp           tmpfs   defaults,noatime,mode=1777 0 0\n"))
        .file("/etc/crypttab", format!("# <name>               <device>                         <password> <options>\n{name} UUID={LUKS}     /crypto_keyfile.bin luks,keyscript=/bin/cat\n"))
        .file("/crypto_keyfile.bin", vec![7u8; 2048])
        .file("/usr/lib/os-release", crate::osrel::tests::PEPPERMINT_DEVUAN)
        .symlink("/etc/os-release", "../usr/lib/os-release")
        .file("/etc/debian_version", "13.5\n")
        .file("/etc/devuan_version", "excalibur\n")
        .symlink("/lib", "usr/lib")
        .file(&format!("/boot/vmlinuz-{k}"), "k")
        .file(&format!("/boot/initrd.img-{k}"), "initramfs-tools")
        .file(&format!("/boot/config-{k}"), "")
        .file(&format!("/boot/System.map-{k}"), "")
        .file("/boot/grub/grub.cfg", &full_cfg)
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file("/etc/default/grub", "GRUB_DEFAULT=0 \nGRUB_TIMEOUT=10\nGRUB_DISTRIBUTOR=\"Peppermint\"    \nGRUB_THEME=\"/boot/grub/themes/peppermint/theme.txt\" \nGRUB_CMDLINE_LINUX=\"\"\nGRUB_CMDLINE_LINUX_DEFAULT=\"quiet splash\"\nGRUB_ENABLE_CRYPTODISK=y\n")
        .file("/etc/initramfs-tools/initramfs.conf", "MODULES=most\nCOMPRESS=zstd\n")
        .file("/etc/initramfs-tools/conf.d/unencrypted-boot.conf", "")
        .file("/etc/initramfs-tools/hooks/encrypt_hook", "#!/bin/sh\nPREREQ=\"\"\nprereqs()\n{\n    echo \"$PREREQ\"\n}\ncase $1 in\nprereqs)\n    prereqs\n    exit 0\n    ;;\nesac\n. /usr/share/initramfs-tools/hook-functions\nif [ -f /crypto_keyfile.bin ]\nthen\n    cp /crypto_keyfile.bin ${DESTDIR}\nfi\nif [ -f /etc/crypttab ]\nthen\n    cp /etc/crypttab ${DESTDIR}/etc/\nfi\n")
        .dir(&format!("/usr/lib/modules/{k}/kernel"))
        .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", &shim)
        .file("/boot/efi/EFI/BOOT/grubx64.efi", &grub)
        .file("/boot/efi/EFI/BOOT/mmx64.efi", &mm)
        .file("/boot/efi/EFI/BOOT/BOOTX64.CSV", "shimx64.efi,debian,,This is the boot entry for debian\n")
        .file("/boot/efi/EFI/BOOT/grub.cfg", format!("cryptomount -u {hex}\nsearch.fs_uuid {ROOT} root cryptouuid/{hex}\nset prefix=($root)'/boot/grub'\nconfigfile $prefix/grub.cfg\n"))
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/sys/kernel/hostname", "peptest\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/boot/vmlinuz-{k} root=/dev/mapper/{name} ro quiet splash\n"));
    let pkgs = [
        ("shim-signed", "1.47+15.8-1"),
        ("grub-efi-amd64-signed", "1+2.12+9+deb13u2"),
        ("grub-efi-amd64", "2.12-9+deb13u2"),
        ("grub-efi-amd64-bin", "2.12-9+deb13u2"),
        ("grub-common", "2.12-9+deb13u2"),
        ("grub2-common", "2.12-9+deb13u2"),
        ("linux-image-amd64", "6.12.86-1"),
        ("linux-image-6.12.86+deb13-amd64", "6.12.86-1"),
        ("initramfs-tools", "0.148.3"),
        ("cryptsetup", "2:2.7.5-2"),
        ("cryptsetup-initramfs", "2:2.7.5-2"),
        ("runit-init", "2.2.0-6"),
        ("efibootmgr", "18-2"),
        ("os-prober", "1.83"),
        ("e2fsprogs", "1.47.2-3"),
        ("dosfstools", "4.2-1.2"),
    ];
    let status: String = pkgs
        .iter()
        .map(|(n, v)| {
            format!(
                "Package: {n}\nStatus: install ok installed\nArchitecture: amd64\nVersion: {v}\n\n"
            )
        })
        .collect();
    t.file("/var/lib/dpkg/status", status);
    t
}

/// The plan from a dump, vda going to vdb, with load's ARGS.
pub(super) fn plan(v: &Value, args: &[&str]) -> crate::load::commands::Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v.clone()).unwrap();
    let args: Vec<String> = ["l.json"]
        .iter()
        .chain(args)
        .map(ToString::to_string)
        .collect();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
        unreachable!()
    };
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Mapping::default()
        },
    )
}

const INSTALL: &str = "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=peppermint --removable --no-nvram\n";

/// Peppermint OS's Devuan edition read back and planned: supported by its
/// ID and codename; GRUB through shim at the removable path only, so load
/// runs grub-install --removable (no EFI/ID directory, no NVRAM write, no
/// boot entry made: the firmware's own has no partition), update-grub with
/// os-prober off; the LUKS1 container made again with its UUID and the
/// source's costs, GRUB's passphrase keyslot asked for, and the restored
/// `/crypto_keyfile.bin`'s keyslot added before update-initramfs.
#[test]
fn peppermint_guest() {
    use crate::load::Stage;
    let v = run(&tree(), true, FakeRunner::default());
    assert_eq!(s(&v, &["os", "id"]), "peppermint");
    assert!(v.at(&["os", "version_id"]).is_none_or(Value::is_null));
    assert_eq!(s(&v, &["os", "version_codename"]), "excalibur");
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "grub", "{}", l.compact());
    assert_eq!(
        s(&v, &["boot", "initramfs", "generator"]),
        "initramfs-tools"
    );
    assert_eq!(
        s(
            &v,
            &["boot", "grub", "default_grub", "GRUB_ENABLE_CRYPTODISK"]
        ),
        "y"
    );
    assert_eq!(s(&v, &["storage", "crypttab", "0", "name"]), open_as());
    assert_eq!(
        s(&v, &["storage", "crypttab", "0", "key_file"]),
        "/crypto_keyfile.bin"
    );
    let c = v
        .at(&["storage", "disks", "0", "partitions", "1", "content"])
        .unwrap();
    assert_eq!(s(c, &["type"]), "crypto_LUKS");
    assert_eq!(s(c, &["version"]), "1");
    assert_eq!(s(c, &["uuid"]), LUKS);
    let files: Vec<&str> = arr(&v, &["boot", "esps", "0", "contents", "files"])
        .iter()
        .map(|f| s(f, &["path"]))
        .collect();
    assert!(
        files.iter().all(|p| p.starts_with("EFI/BOOT/")),
        "{files:?}"
    );
    assert!(files.contains(&"EFI/BOOT/BOOTX64.EFI"), "{files:?}");

    let b = plan(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let asm = plan_text_of(b.stage(Stage::Assemble));
    let tmp = format!("{RUN_DIR}/keys/{}", open_as());
    assert!(
        asm.contains(&format!("cryptsetup luksFormat --batch-mode --type=luks1 --volume-key-file={RUN_DIR}/keys/{}.volume-key --cipher=aes-xts-plain64 --key-size=512 --hash=sha256 --offset=4096 --pbkdf-force-iterations=7598376 --uuid={LUKS} --key-file={tmp} /dev/vdb2\n", open_as())),
        "{asm}"
    );
    assert!(
        asm.contains(&format!(
            "cryptsetup luksAddKey --key-file={tmp} --pbkdf-force-iterations=7598376 /dev/vdb2\n"
        )),
        "GRUB's prompt gets a passphrase: {asm}"
    );
    let keys: Vec<(String, &str)> = b
        .keys
        .iter()
        .map(|k| (k.names[0].clone(), k.unlock))
        .collect();
    assert_eq!(keys, vec![(open_as(), "passphrase")]);
    let bt = plan_text_of(b.stage(Stage::Boot));
    let add = bt
        .find(&format!("sh -c '{}cryptsetup open --test-passphrase --key-file=\"$k\" /dev/vdb2 2>/dev/null;", super::key_or_fail_kept("/crypto_keyfile.bin", &open_as(), "/dev/vdb2", crate::keylink::Kept::TempOr("the passphrase GRUB asks for", None))))
        .expect(&bt);
    // No swap, so no resume= to keep: plain update-initramfs.
    let i = bt
        .find("chroot /mnt/bko-target update-initramfs -u -k all\n")
        .expect(&bt);
    let g = bt.find(INSTALL).expect(&bt);
    let chk = bt
        .find("chroot /mnt/bko-target sh -c 'for f in /usr/lib/shim/shimx64.efi.signed /usr/lib/shim/shimx64.efi /usr/lib/grub/x86_64-efi-signed/grubx64.efi.signed /boot/grub/x86_64-efi/core.efi; do [ -f \"$f\" ] && cmp -s /boot/efi/EFI/BOOT/BOOTX64.EFI \"$f\" && exit 0; done; echo \"EFI/BOOT/BOOTX64.EFI: not a copy of the restored system shim, signed GRUB or core.efi after grub-install --removable\" >&2; exit 1'\n")
        .expect(&bt);
    let off = bt.find("[ ! -e /mnt/bko-target/usr/bin/os-prober ] || mount --bind /mnt/bko-target/usr/bin/true /mnt/bko-target/usr/bin/os-prober").expect(&bt);
    let cfg = bt
        .find("chroot /mnt/bko-target env LANG=C update-grub\n")
        .expect(&bt);
    assert!(
        add < i && i < g && g < chk && chk < off && off < cfg,
        "{bt}"
    );
    let whys: Vec<&str> = b
        .stage(Stage::Boot)
        .iter()
        .filter_map(|c| c.why.as_deref())
        .filter(|w| w.contains("removable"))
        .collect();
    assert_eq!(
        whys,
        [
            "Peppermint OS: shim and GRUB at the removable path only, as pep-grub-tool installs them",
            "EFI/BOOT/BOOTX64.EFI must be the restored system's own loader after grub-install --removable",
        ]
    );
    assert_eq!(
        bt.matches("chroot /mnt/bko-target grub-install ").count(),
        1,
        "{bt}"
    );
    assert!(
        !bt.contains("efibootmgr")
            && !bt.contains("--bootloader-id=debian")
            && !bt.contains("EFI/debian")
            && !bt.contains("grub-mkconfig")
            && !bt.contains("--force-extra-removable")
            && !bt.contains("GRUB_ENABLE_CRYPTODISK"),
        "{bt}"
    );
    assert!(
        b.notes.iter().any(|n| n == "Peppermint OS: shim and GRUB at the removable path only (EFI/BOOT/BOOTX64.EFI), as its installer's grub-install --removable put them; made there again the same way, with no EFI/peppermint directory and no NVRAM write"),
        "{:?}",
        b.notes
    );

    // --key-file (BackShot1's typed passphrase): its keyslot is GRUB's, and
    // the key file joins it; nothing asked.  The boot stage as before.
    let b = plan(
        &v,
        &[
            "--key-file",
            &format!("{}=/root/disk-passphrase", open_as()),
        ],
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let asm = plan_text_of(b.stage(Stage::Assemble));
    assert!(
        !asm.contains("luksAddKey")
            && asm.contains(&format!(
                "--uuid={LUKS} --key-file=/root/disk-passphrase /dev/vdb2\n"
            )),
        "{asm}"
    );
    let bt = plan_text_of(b.stage(Stage::Boot));
    assert!(bt.contains("cryptsetup luksAddKey --key-file=/root/disk-passphrase /dev/vdb2 \"$k\"") && bt.contains("key-path /mnt/bko-target /crypto_keyfile.bin --why-on-stdout) || { s=$?; case $s in 3) ") && bt.contains(INSTALL), "{bt}");
}

/// What the removable-only step doesn't take: an EFI/ID directory with
/// GRUB in it (grub-install run since without --removable), or a boot
/// entry on the disk naming one, goes the generic way (grub-install into
/// it, the entry made again); and the same ESP under another ID (Devuan 6)
/// is planned as before, word for word, but for update-grub, Debian's name
/// for the same grub-mkconfig -o /boot/grub/grub.cfg.
#[test]
fn peppermint_not_removable_only() {
    use crate::efi::GLOBAL;
    use crate::load::Stage;
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    // EFI/peppermint beside EFI/BOOT.
    let t = tree();
    t.file("/boot/efi/EFI/peppermint/shimx64.efi", vec![1u8; 300])
        .file("/boot/efi/EFI/peppermint/grubx64.efi", vec![2u8; 400]);
    let b = plan(&run(&t, true, FakeRunner::default()), &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt = plan_text_of(b.stage(Stage::Boot));
    assert!(bt.contains("chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=peppermint --no-nvram\n") && !bt.contains("--removable"), "{bt}");
    assert!(bt.contains("env LANG=C update-grub\n"), "{bt}");
    // A boot entry on the disk naming EFI/peppermint.
    let t = tree();
    t.file(
        &var("Boot0001"),
        efi_load_option(
            "peppermint",
            1,
            2048,
            71680,
            ESP_PARTUUID,
            "\\EFI\\peppermint\\shimx64.efi",
        ),
    )
    .file(&var("BootOrder"), [7u8, 0, 0, 0, 1, 0, 2, 0])
    .file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0]);
    let b = plan(&run(&t, true, FakeRunner::default()), &[]);
    let bt = plan_text_of(b.stage(Stage::Boot));
    assert!(
        !bt.contains(INSTALL) && bt.contains("--bootloader-id=peppermint --no-nvram\n"),
        "{bt}"
    );
    assert!(bt.contains("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label peppermint --loader '\\EFI\\peppermint\\shimx64.efi'\n"), "{bt}");
    // The firmware's entry for the fallback path on the disk ("UEFI Misc
    // Device"): still removable-only, and the entry made again, as the
    // source had it.
    let t = tree();
    t.file(
        &var("Boot0001"),
        efi_load_option(
            "UEFI Misc Device",
            1,
            2048,
            71680,
            ESP_PARTUUID,
            "\\EFI\\BOOT\\BOOTX64.EFI",
        ),
    )
    .file(&var("BootOrder"), [7u8, 0, 0, 0, 1, 0])
    .file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0]);
    let b = plan(&run(&t, true, FakeRunner::default()), &[]);
    let bt = plan_text_of(b.stage(Stage::Boot));
    assert!(bt.contains(INSTALL), "{bt}");
    assert!(bt.contains("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'UEFI Misc Device' --loader '\\EFI\\BOOT\\BOOTX64.EFI'\n"), "{bt}");

    // The same disk as Devuan 6 (base-files' own os-release): the generic
    // GRUB step, as before this change.
    let t = tree();
    std::fs::remove_file(t.p("/etc/os-release")).unwrap();
    std::fs::remove_file(t.p("/usr/lib/os-release")).unwrap();
    t.file("/usr/lib/os-release", "PRETTY_NAME=\"Devuan GNU/Linux 6 (excalibur)\"\nNAME=\"Devuan GNU/Linux\"\nVERSION_ID=\"6\"\nVERSION=\"6 (excalibur)\"\nVERSION_CODENAME=\"excalibur\"\nID=devuan\nID_LIKE=debian\n")
        .symlink("/etc/os-release", "../usr/lib/os-release");
    let dv = run(&t, true, FakeRunner::default());
    assert_eq!(s(&dv, &["os", "id"]), "devuan");
    let db = plan(&dv, &[]);
    assert!(db.problems.is_empty(), "{:?}", db.problems);
    let dbt = plan_text_of(db.stage(Stage::Boot));
    assert!(dbt.contains("chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=debian --no-nvram\n") && !dbt.contains("--removable"), "{dbt}");
    assert!(
        dbt.contains("chroot /mnt/bko-target env LANG=C grub-mkconfig -o /boot/grub/grub.cfg\n")
            && !dbt.contains("update-grub"),
        "{dbt}"
    );
    assert!(
        !db.notes.iter().any(|n| n.contains("Peppermint")),
        "{:?}",
        db.notes
    );
    // Everything but the boot stage is the Peppermint plan's.
    let pb = plan(&run(&tree(), true, FakeRunner::default()), &[]);
    let strip = |b: &crate::load::commands::Built| {
        plan_text(b)
            .split("# Boot\n")
            .next()
            .unwrap_or_default()
            .to_string()
    };
    assert_eq!(strip(&pb), strip(&db));
}

/// Peppermint OS sharing its ESP with another system (B1): Windows's
/// loader is no GRUB, so Peppermint's stays at the removable path, with or
/// without Windows's entry (made again as the source had it); another
/// Linux's GRUB (EFI/ubuntu), with or without its entry, is a problem, not
/// a grub-install into EFI/ubuntu; nor with Peppermint's own EFI/peppermint
/// beside it while Ubuntu's entry ranks first.  With Peppermint's entry
/// first, the generic step installs into EFI/peppermint.
#[test]
fn peppermint_shared_esp() {
    use crate::efi::GLOBAL;
    use crate::load::Stage;
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let windows = |t: &Tree| {
        t.file("/boot/efi/EFI/Microsoft/Boot/bootmgfw.efi", vec![9u8; 500])
            .file("/boot/efi/EFI/Microsoft/Boot/BCD", vec![8u8; 100]);
    };
    let ubuntu = |t: &Tree| {
        t.file("/boot/efi/EFI/ubuntu/shimx64.efi", vec![5u8; 300])
            .file("/boot/efi/EFI/ubuntu/grubx64.efi", vec![6u8; 400])
            .file("/boot/efi/EFI/ubuntu/grub.cfg", "configfile x\n");
    };
    let entry = |t: &Tree, num: &str, desc: &str, file: &str| {
        t.file(
            &var(&format!("Boot{num}")),
            efi_load_option(desc, 1, 2048, 71680, ESP_PARTUUID, file),
        );
    };
    let order = |t: &Tree, o: &[u16]| {
        let mut b = vec![7u8, 0, 0, 0];
        for n in o {
            b.extend(n.to_le_bytes());
        }
        t.file(&var("BootOrder"), b);
    };
    let boot = |t: &Tree| {
        let b = plan(&run(t, true, FakeRunner::default()), &[]);
        let bt = plan_text_of(b.stage(Stage::Boot));
        (b, bt)
    };
    // Windows with its entry, first in BootOrder, and without one.
    for with_entry in [true, false] {
        let t = tree();
        windows(&t);
        if with_entry {
            entry(
                &t,
                "0000",
                "Windows Boot Manager",
                "\\EFI\\Microsoft\\Boot\\bootmgfw.efi",
            );
            order(&t, &[0, 2]);
        }
        let (b, bt) = boot(&t);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert!(
            bt.contains(INSTALL)
                && !bt.contains("--bootloader-id=Microsoft")
                && !bt.contains("EFI/Microsoft"),
            "{bt}"
        );
        assert_eq!(
            bt.matches("chroot /mnt/bko-target grub-install ").count(),
            1,
            "{bt}"
        );
        assert_eq!(
            bt.contains("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'Windows Boot Manager' --loader '\\EFI\\Microsoft\\Boot\\bootmgfw.efi'\n"),
            with_entry,
            "{bt}"
        );
    }
    // Another Linux's GRUB, with its entry or without: a problem, and no
    // grub-install at all.
    for with_entry in [true, false] {
        let t = tree();
        ubuntu(&t);
        if with_entry {
            entry(&t, "0001", "ubuntu", "\\EFI\\ubuntu\\shimx64.efi");
            order(&t, &[1, 2]);
        }
        let (b, bt) = boot(&t);
        assert!(
            b.problems.iter().any(|p| p == "Peppermint OS: GRUB's ESP has another system's GRUB (EFI/ubuntu) and no directory of Peppermint's (EFI/peppermint), so whether EFI/BOOT is Peppermint's GRUB (its installer's grub-install --removable) can't be told: load won't install into the other system's directory or guess"),
            "{:?}",
            b.problems
        );
        assert!(
            !bt.contains("grub-install") && !bt.contains("--bootloader-id=ubuntu"),
            "{bt}"
        );
    }
    // Peppermint's EFI/peppermint and Ubuntu's, Ubuntu's entry first: a
    // problem; Peppermint's first: the generic step, into EFI/peppermint.
    for pep_first in [false, true] {
        let t = tree();
        ubuntu(&t);
        t.file("/boot/efi/EFI/peppermint/shimx64.efi", vec![1u8; 300])
            .file("/boot/efi/EFI/peppermint/grubx64.efi", vec![2u8; 400]);
        entry(&t, "0001", "ubuntu", "\\EFI\\ubuntu\\shimx64.efi");
        entry(&t, "0003", "peppermint", "\\EFI\\peppermint\\shimx64.efi");
        order(&t, if pep_first { &[3, 1, 2] } else { &[1, 3, 2] });
        t.file(
            &var("BootCurrent"),
            [6u8, 0, 0, 0, if pep_first { 3 } else { 1 }, 0],
        );
        let (b, bt) = boot(&t);
        if pep_first {
            assert!(b.problems.is_empty(), "{:?}", b.problems);
            assert!(bt.contains("chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=peppermint --no-nvram\n") && !bt.contains("--bootloader-id=ubuntu"), "{bt}");
        } else {
            assert!(
                b.problems.iter().any(|p| p == "Peppermint OS: GRUB's ESP has Peppermint's EFI/peppermint and another system's EFI/ubuntu, and the boot entries rank EFI/ubuntu first: load would install Peppermint's GRUB into the other system's directory, so it doesn't guess (give Peppermint its own ESP, or make its entry first)"),
                "{:?}",
                b.problems
            );
            assert!(!bt.contains("grub-install"), "{bt}");
        }
    }
    // The fallback loader another's (N2): a copy of Windows's
    // bootmgfw.efi, or of systemd-boot by bootctl; or no GRUB stub
    // grub.cfg beside it.  A problem each, and no grub-install.
    for (other, cfg) in [
        (Some("/boot/efi/EFI/Microsoft/Boot/bootmgfw.efi"), true),
        (Some("/boot/efi/EFI/systemd/systemd-bootx64.efi"), true),
        (None, false),
    ] {
        let t = tree();
        if let Some(o) = other {
            let loader = vec![4u8; 700];
            t.file(o, &loader)
                .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", &loader);
        }
        if !cfg {
            std::fs::remove_file(t.p("/boot/efi/EFI/BOOT/grub.cfg")).unwrap();
        }
        let (b, bt) = boot(&t);
        let want = match other {
            Some(o) => format!(
                "Peppermint OS: its ESP's fallback loader EFI/BOOT/BOOTX64.EFI is a copy of {}, another loader's, not Peppermint's GRUB: grub-install --removable would overwrite it, so load doesn't guess",
                o.trim_start_matches("/boot/efi/")
            ),
            None => {
                "Peppermint OS: its ESP has EFI/BOOT/BOOTX64.EFI but no EFI/BOOT/grub.cfg, the stub its installer's grub-install --removable writes beside it with grub-efi-amd64-signed installed, so whether the fallback loader is Peppermint's GRUB can't be told: grub-install --removable would overwrite it, so load doesn't guess".into()
            }
        };
        assert!(b.problems.contains(&want), "{want}: {:?}", b.problems);
        assert!(!bt.contains("grub-install"), "{bt}");
    }
    // A copy group same_as links only through a third file (F2): with
    // EFI/BOOT/AAA.EFI, BOOTX64.EFI and Windows's bootmgfw.efi all the
    // same bytes, both point at AAA.EFI; the outside copy is still found.
    let t = tree();
    let loader = vec![4u8; 700];
    t.file("/boot/efi/EFI/BOOT/AAA.EFI", &loader)
        .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", &loader)
        .file("/boot/efi/EFI/Microsoft/Boot/bootmgfw.efi", &loader);
    let v = run(&t, true, FakeRunner::default());
    let same = |p: &str| {
        arr(&v, &["boot", "esps", "0", "contents", "files"])
            .iter()
            .find(|f| s(f, &["path"]) == p)
            .and_then(|f| f.get("same_as"))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    assert_eq!(
        same("EFI/BOOT/BOOTX64.EFI").as_deref(),
        Some("EFI/BOOT/AAA.EFI")
    );
    assert_eq!(
        same("EFI/Microsoft/Boot/bootmgfw.efi").as_deref(),
        Some("EFI/BOOT/AAA.EFI")
    );
    let b = plan(&v, &[]);
    assert!(
        b.problems.iter().any(|p| p.starts_with("Peppermint OS: its ESP's fallback loader EFI/BOOT/BOOTX64.EFI is a copy of EFI/Microsoft/Boot/bootmgfw.efi")),
        "{:?}",
        b.problems
    );
    assert!(!plan_text_of(b.stage(Stage::Boot)).contains("grub-install"));
    // Unsigned GRUB (no grub-efi-amd64-signed, no shim-signed): Debian's
    // grub-install builds the configuration into the core image at the
    // fallback path and writes no stub grub.cfg; still Peppermint's, so
    // removable.  With grub-efi-amd64-signed and no stub: a problem (above).
    let t = tree();
    let status = std::fs::read_to_string(t.p("/var/lib/dpkg/status")).unwrap();
    let kept: Vec<&str> = status
        .split("\n\n")
        .filter(|p| {
            !p.starts_with("Package: grub-efi-amd64-signed\n")
                && !p.starts_with("Package: shim-signed\n")
        })
        .collect();
    t.file("/var/lib/dpkg/status", kept.join("\n\n"));
    for f in ["grub.cfg", "grubx64.efi", "mmx64.efi", "BOOTX64.CSV"] {
        std::fs::remove_file(t.p(&format!("/boot/efi/EFI/BOOT/{f}"))).unwrap();
    }
    let v = run(&t, true, FakeRunner::default());
    assert!(
        v.at(&["boot", "packages", "grub-efi-amd64-signed"])
            .is_none()
    );
    let b = plan(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(plan_text_of(b.stage(Stage::Boot)).contains(INSTALL));
    // GRUB_DISTRIBUTOR's first word is Peppermint's too (Debian
    // grub-install's default id): EFI/mint is its, not another system's.
    let t = tree();
    t.file(
        "/etc/default/grub",
        "GRUB_DEFAULT=0\nGRUB_DISTRIBUTOR=\"Mint Pepper\"\nGRUB_ENABLE_CRYPTODISK=y\n",
    )
    .file("/boot/efi/EFI/mint/shimx64.efi", vec![1u8; 300])
    .file("/boot/efi/EFI/mint/grubx64.efi", vec![2u8; 400]);
    let (b, bt) = boot(&t);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        bt.contains("--bootloader-id=mint --no-nvram\n") && !bt.contains("--removable"),
        "{bt}"
    );
}

/// load refuses a dump of Peppermint OS's Debian edition (or any codename
/// but excalibur), as dump does.
#[test]
fn peppermint_load_refuses_other_codenames() {
    use crate::load::layout::Layout;
    let mut v = run(&tree(), true, FakeRunner::default());
    assert!(Layout::from_json(v.clone()).is_ok());
    super::set_at(
        &mut v,
        &["os", "version_codename"],
        Value::Str("trixie".into()),
    );
    let e = Layout::from_json(v.clone()).err().unwrap();
    assert!(
        e.contains("Peppermint OS with VERSION_CODENAME=trixie")
            && e.contains("only its Devuan edition"),
        "{e}"
    );
    super::set_at(&mut v, &["os", "version_codename"], Value::Null);
    assert!(Layout::from_json(v).is_err());
}
