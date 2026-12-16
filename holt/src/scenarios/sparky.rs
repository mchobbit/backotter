// ---- SparkyLinux 8 (Debian 13 trixie underneath) ---------------------------

use super::{LINUX, MIB, arr, efi_load_option, luks1_header, plan_text, plan_text_of, put, run, s};
use crate::json::Value;
use crate::load::{RUN_DIR, Stage};
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{ext, fat};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

/// The ISO's kernel (docs/design/sparky.md, the Image row).
const KV: &str = "6.12.101+deb13-amd64";
/// The ESP's PARTUUID and vfat volume ID; the LUKS1 container's UUID; the
/// ext4 root's (`ext::sample`'s).
const ESP_PARTUUID: &str = "5ba4c000-0000-4000-8000-000000000001";
const ESP_ID: &str = "5BA4-0001";
const LUKS: &str = "5ba4c896-0b0d-4f6e-94ed-713e3728b44a";
const ROOT: &str = "10111213-1415-1617-1819-1a1b1c1d1e1f";
/// The ESP's start (2 MiB, as Calamares 3.3.14 puts it) and its size in
/// this fake, scaled down from the install's 300 MiB (614400 sectors) to
/// keep the disk image small; the root follows it.
const ESP_START: u64 = 4096;
const ESP_SECTORS: u64 = 71680;
const ROOT_START: u64 = ESP_START + ESP_SECTORS;

/// The mapping's name, as Calamares's fstab module writes crypttab.
fn open_as() -> String {
    format!("luks-{LUKS}")
}

/// sparky-bootstrap.sh's install in small (docs/design/sparky.md, "How the
/// script replays the installer"): GPT, p1 the ESP "EFI" at /boot/efi, p2
/// "root" a LUKS1 container (`luks1_header`: slot 0 the passphrase, slot 1
/// `/crypto_keyfile.bin`, luksbootkeyfile's) opened as luks-UUID, ext4 on
/// it holding /boot; crypttab's key field the key file with
/// keyscript=/bin/cat (sparkyhooks' awk, crypttab.bak beside it);
/// Calamares's encrypt_hook in initramfs-tools' hooks;
/// `GRUB_ENABLE_CRYPTODISK=y`.  On the ESP, GRUB's EFI/sparky (lower case,
/// as grubefiinstall made it; grub-install --bootloader-id=Sparky reused it,
/// FAT ignoring case), its fallback copy of `grubx64.efi` at
/// EFI/boot/bootx64.efi, and securebootfix's copy of EFI/sparky in
/// EFI/debian; the NVRAM entry says `\EFI\Sparky\...`.  SHIM: the signed path
/// (shim, Debian's signed GRUB, `MokManager`, `fbx64.efi`, BOOTX64.CSV and
/// GRUB's stub grub.cfg in EFI/sparky, NVRAM to shimx64.efi); else the
/// unsigned one (grubx64.efi alone, NVRAM to it).  Package versions are
/// shaped like trixie's, not recorded.
fn tree(shim: bool) -> Tree {
    use crate::efi::GLOBAL;
    let t = Tree::new(if shim {
        "scn-sparky-shim"
    } else {
        "scn-sparky-grub"
    });
    let k = KV;
    let mut img = vec![0u8; 100 * MIB];
    let last = (img.len() / 512) as u64 - 34;
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "5ba4c000-0000-4000-8000-00000000d15c",
            parts: vec![
                (ESP, ESP_PARTUUID, ESP_START, ROOT_START - 1, 0, "EFI"),
                (
                    LINUX,
                    "5ba4c000-0000-4000-8000-000000000002",
                    ROOT_START,
                    last,
                    0,
                    "root",
                ),
            ],
        },
    );
    put(
        &mut img,
        ESP_START as usize,
        &fat::sample::fat32(ESP_SECTORS as u32, 0x5ba4_0001, ""),
    );
    put(&mut img, ROOT_START as usize, &luks1_header(LUKS));
    let root_fs = ext::sample::image(0x4 | 0x1000, 0x2 | 0x40 | 0x80 | 0x200, 0x1 | 0x400, "");
    let name = open_as();
    let hex = LUKS.replace('-', "");
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let (shim_img, grub, mm, fb) = (
        vec![1u8; 300],
        vec![2u8; 400],
        vec![3u8; 200],
        vec![4u8; 100],
    );
    let full_cfg = format!(
        "insmod part_gpt\ninsmod cryptodisk\ninsmod luks\ninsmod gcry_rijndael\ninsmod gcry_sha256\ninsmod ext2\ncryptomount -u {hex}\nsearch --no-floppy --fs-uuid --set=root --hint='cryptouuid/{hex}' {ROOT}\nmenuentry 'Sparky GNU/Linux' {{\n\tlinux\t/boot/vmlinuz-{k} root=/dev/mapper/{name} ro quiet cryptdevice=UUID={LUKS}:{name} root=/dev/mapper/{name} splash\n\tinitrd\t/boot/initrd.img-{k}\n}}\n"
    );
    let stub = format!(
        "cryptomount -u {hex}\nsearch.fs_uuid {ROOT} root cryptouuid/{hex}\nset prefix=($root)'/boot/grub'\nconfigfile $prefix/grub.cfg\n"
    );
    let loader = if shim { "shimx64.efi" } else { "grubx64.efi" };
    let root_size = last - ROOT_START + 1;
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, ESP_START, ESP_SECTORS, &img)
        .partition("vda", "vda2", "254:2", 2, ROOT_START, root_size, &img)
        .file("/sys/block/vda/device/model", "")
        .symlink(&format!("/dev/disk/by-partuuid/{ESP_PARTUUID}"), "../../vda1")
        .disk("dm-0", "253:0", &root_fs, 512)
        .file("/sys/block/dm-0/dm/name", format!("{name}\n"))
        .file("/sys/block/dm-0/dm/uuid", format!("CRYPT-LUKS1-{hex}-{name}\n"))
        .file("/sys/block/dm-0/slaves/vda2", "")
        .file("/sys/block/vda/vda2/holders/dm-0", "")
        .symlink(&format!("/dev/mapper/{name}"), "../dm-0")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(
            &var("Boot0001"),
            efi_load_option(
                "Sparky",
                1,
                ESP_START,
                ESP_SECTORS,
                ESP_PARTUUID,
                &format!("\\EFI\\Sparky\\{loader}"),
            ),
        )
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 1, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
        // Secure Boot off, the variable there (as on the A100).
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file("/proc/self/mountinfo", format!("26 1 253:0 / / rw,relatime shared:1 - ext4 /dev/mapper/{name} rw\n27 26 254:1 / /boot/efi rw,relatime shared:2 - vfat /dev/vda1 rw,fmask=0022,dmask=0022\n"))
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n")
        .file("/etc/fstab", format!("# /etc/fstab: static file system information.\nUUID={ESP_ID}                            /boot/efi      vfat    defaults   0 2\n/dev/mapper/{name} /              ext4    defaults   0 1\ntmpfs                                     /tmp           tmpfs   defaults,noatime,mode=1777 0 0\n"))
        .file("/etc/crypttab", format!("# <name>               <device>                         <password> <options>\n{name} UUID={LUKS}     /crypto_keyfile.bin luks,discard,keyscript=/bin/cat\n"))
        .file("/etc/crypttab.bak", format!("# <name>               <device>                         <password> <options>\n{name} UUID={LUKS}     none luks,discard,keyscript=/bin/cat\n"))
        .file("/crypto_keyfile.bin", vec![7u8; 2048])
        .file("/etc/os-release", crate::osrel::tests::SPARKY)
        .file("/etc/debian_version", "13.2\n")
        .symlink("/lib", "usr/lib")
        .file(&format!("/boot/vmlinuz-{k}"), "k")
        .file(&format!("/boot/initrd.img-{k}"), "initramfs-tools")
        .file(&format!("/boot/config-{k}"), "")
        .file(&format!("/boot/System.map-{k}"), "")
        .file("/boot/grub/grub.cfg", &full_cfg)
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file("/etc/default/grub", format!("GRUB_DEFAULT=0\nGRUB_TIMEOUT=5\nGRUB_DISTRIBUTOR='Sparky'\nGRUB_CMDLINE_LINUX_DEFAULT='quiet cryptdevice=UUID={LUKS}:{name} root=/dev/mapper/{name} splash'\nGRUB_CMDLINE_LINUX=\"\"\n#GRUB_DISABLE_OS_PROBER=false\nGRUB_ENABLE_CRYPTODISK=y\n"))
        .file("/etc/initramfs-tools/initramfs.conf", "MODULES=most\nCOMPRESS=zstd\n")
        .file("/etc/initramfs-tools/conf.d/calamares-safe-initramfs.conf", "UMASK=0077\n")
        .file("/usr/share/initramfs-tools/hooks/encrypt_hook", "#!/bin/sh\nPREREQ=\"\"\nprereqs()\n{\n    echo \"$PREREQ\"\n}\ncase $1 in\nprereqs)\n    prereqs\n    exit 0\n    ;;\nesac\n. /usr/share/initramfs-tools/hook-functions\nif [ -f /crypto_keyfile.bin ]\nthen\n    cp /crypto_keyfile.bin ${DESTDIR}\nfi\nif [ -f /etc/crypttab ]\nthen\n    cp /etc/crypttab ${DESTDIR}/etc/\nfi\n")
        .dir(&format!("/usr/lib/modules/{k}/kernel"))
        // Calamares's installEFIFallback: grubx64.efi copied.
        .file("/boot/efi/EFI/boot/bootx64.efi", &grub)
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/sys/kernel/hostname", "sparkytest\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/boot/vmlinuz-{k} root=/dev/mapper/{name} ro quiet cryptdevice=UUID={LUKS}:{name} root=/dev/mapper/{name} splash\n"));
    // EFI/sparky as the install has it (grubefiinstall made the lower-case
    // dir first; grub-install --bootloader-id=Sparky then reused it, FAT
    // ignoring case), and securebootfix's copy of it in EFI/debian.  The
    // NVRAM entry above still says \EFI\Sparky.
    for dir in ["sparky", "debian"] {
        let d = format!("/boot/efi/EFI/{dir}");
        t.file(&format!("{d}/grubx64.efi"), &grub);
        if shim {
            t.file(&format!("{d}/shimx64.efi"), &shim_img)
                .file(&format!("{d}/mmx64.efi"), &mm)
                .file(&format!("{d}/fbx64.efi"), &fb)
                .file(
                    &format!("{d}/BOOTX64.CSV"),
                    "shimx64.efi,debian,,This is the boot entry for debian\n",
                )
                .file(&format!("{d}/grub.cfg"), &stub);
        }
    }
    let mut pkgs = vec![
        ("grub-efi-amd64", "2.12-9+deb13u1"),
        ("grub-efi-amd64-bin", "2.12-9+deb13u1"),
        ("grub-common", "2.12-9+deb13u1"),
        ("grub2-common", "2.12-9+deb13u1"),
        ("linux-image-amd64", "6.12.101-1"),
        ("linux-image-6.12.101+deb13-amd64", "6.12.101-1"),
        ("initramfs-tools", "0.148.3"),
        ("cryptsetup", "2:2.7.5-2"),
        ("cryptsetup-initramfs", "2:2.7.5-2"),
        ("systemd-sysv", "257.9-1~deb13u1"),
        ("plymouth", "24.004.60-5"),
        ("efibootmgr", "18-2"),
        ("e2fsprogs", "1.47.2-3"),
        ("dosfstools", "4.2-1.2"),
    ];
    if shim {
        pkgs.extend([
            ("shim-signed", "1.47+15.8-1"),
            ("grub-efi-amd64-signed", "1+2.12+9+deb13u1"),
        ]);
    }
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
fn plan(v: &Value, args: &[&str]) -> crate::load::commands::Built {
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

const INSTALL: &str = "chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=Sparky --no-nvram\n";

/// The boot stage's steps, in order: the restored key file's keyslot
/// (slot 1 at the source's cost, as the source had it, beside the
/// passphrase GRUB asks for; the temporary key removed) before
/// update-initramfs remakes the image encrypt_hook puts the key file in;
/// then GRUB into EFI/sparky (one grub-install, Debian's, bootloader-id
/// Sparky: FAT ignores case), its fallback
/// copy renewed, update-grub, and the boot entry to LOADER.  securebootfix's
/// EFI/debian stays as restored: nothing names it.
fn boot_steps(bt: &str, loader: &str) {
    let tmp = format!("{RUN_DIR}/keys/{}", open_as());
    let add = bt
        .find(&format!("sh -c 'cryptsetup open --test-passphrase --key-file=/mnt/bko-target/crypto_keyfile.bin /dev/vdb2 2>/dev/null; s=$?; case $s in 0) : ;; 2) if [ -e {tmp} ]; then cryptsetup luksAddKey --key-file={tmp} --pbkdf-force-iterations=1000000 --key-slot=1 /dev/vdb2 /mnt/bko-target/crypto_keyfile.bin; else cryptsetup luksAddKey --pbkdf-force-iterations=1000000 --key-slot=1 /dev/vdb2 /mnt/bko-target/crypto_keyfile.bin; fi || exit ;; "))
        .expect(bt);
    assert!(
        bt.contains(&format!(
            "case $s in 0) cryptsetup luksRemoveKey /dev/vdb2 {tmp} ;;"
        )),
        "{bt}"
    );
    // No swap, so no resume= to keep: plain update-initramfs.
    let i = bt
        .find("chroot /mnt/bko-target update-initramfs -u -k all\n")
        .expect(bt);
    let g = bt.find(INSTALL).expect(bt);
    // grub-install --bootloader-id=Sparky writes into the ESP's EFI/sparky:
    // FAT ignores case, so the plan's EFI/Sparky (the NVRAM entry's
    // spelling) and EFI/BOOT are the restored EFI/sparky and EFI/boot.
    let fb = bt
        .find("cp /mnt/bko-target/boot/efi/EFI/Sparky/grubx64.efi /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI\n")
        .expect(bt);
    let cfg = bt
        .find("chroot /mnt/bko-target env LANG=C update-grub\n")
        .expect(bt);
    let entry = bt
        .find(&format!("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label Sparky --loader '\\EFI\\Sparky\\{loader}'\n"))
        .expect(bt);
    assert!(
        add < i && i < g && g < fb && fb < cfg && cfg < entry,
        "{bt}"
    );
    assert_eq!(bt.matches(" grub-install ").count(), 1, "{bt}");
    assert!(
        !bt.contains("grub-mkconfig")
            && !bt.contains("--bootloader-id=debian")
            && !bt.contains("EFI/debian")
            && !bt.contains("--removable")
            && !bt.contains("extra-removable")
            && !bt.contains("GRUB_ENABLE_CRYPTODISK"),
        "{bt}"
    );
}

/// SparkyLinux 8.4's Calamares install read back and planned, the signed
/// path (shim in EFI/sparky, NVRAM to shimx64.efi): supported by its ID;
/// the LUKS1 container made again with its UUID (which the GRUB stubs in
/// EFI/sparky and EFI/debian name) and the source's costs, the root's ext4
/// with its UUID; GRUB's passphrase keyslot asked for (cryptodisk), and the
/// restored `/crypto_keyfile.bin`'s keyslot added before update-initramfs;
/// update-grub (Debian's GRUB); grub-install with bootloader-id Sparky.
#[test]
fn sparky_guest() {
    use crate::load::codes::ProblemCode;
    let v = run(&tree(true), true, FakeRunner::default());
    assert_eq!(s(&v, &["os", "id"]), "sparky");
    assert_eq!(s(&v, &["os", "version_id"]), "8.4");
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    assert_eq!(s(&v, &["boot", "loader", "name"]), "grub");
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
    let tab = v.at(&["storage", "crypttab", "0"]).unwrap();
    assert_eq!(s(tab, &["name"]), open_as());
    assert_eq!(s(tab, &["key_file"]), "/crypto_keyfile.bin");
    assert!(
        tab.compact().contains("keyscript=/bin/cat"),
        "{}",
        tab.compact()
    );
    let c = v
        .at(&["storage", "disks", "0", "partitions", "1", "content"])
        .unwrap();
    assert_eq!(s(c, &["type"]), "crypto_LUKS");
    assert_eq!(s(c, &["version"]), "1");
    assert_eq!(s(c, &["uuid"]), LUKS);
    let files = arr(&v, &["boot", "esps", "0", "contents", "files"]);
    let file = |p: &str| {
        files
            .iter()
            .find(|f| s(f, &["path"]) == p)
            .unwrap_or_else(|| panic!("{p}: {files:?}"))
    };
    for p in [
        "EFI/sparky/shimx64.efi",
        "EFI/debian/grub.cfg",
        "EFI/debian/shimx64.efi",
    ] {
        file(p);
    }
    // The fallback's bytes are GRUB's in both dirs; the dump names the
    // first in its (case-sensitive) order, EFI/debian before EFI/sparky.
    assert_eq!(
        s(file("EFI/boot/bootx64.efi"), &["same_as"]),
        "EFI/debian/grubx64.efi"
    );

    let b = plan(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let all = plan_text(&b);
    assert!(
        all.contains(&format!(" -U {ROOT} ")),
        "the root's ext4 keeps its UUID: {all}"
    );
    let asm = plan_text_of(b.stage(Stage::Assemble));
    let tmp = format!("{RUN_DIR}/keys/{}", open_as());
    assert!(
        asm.contains(&format!("cryptsetup luksFormat --batch-mode --type=luks1 --volume-key-file={tmp}.volume-key --cipher=aes-xts-plain64 --key-size=512 --hash=sha256 --offset=4096 --pbkdf-force-iterations=7598376 --uuid={LUKS} --key-slot=2 --key-file={tmp} /dev/vdb2\n")),
        "{asm}"
    );
    // The keyslots as the source's (`own_slots`): the temporary key in 2,
    // which the source doesn't use, until the boot stage removes it; the
    // passphrase, asked for, in 0 at the source's cost; the key file in 1
    // (`boot_steps`).  Slots and costs now match the source (judge run
    // sj1, approved by the user 2026-12-16: docs/design/nitrux.md,
    // "Sparky's key slots with the keyslot fix").
    let ask = asm
        .find(&format!(
            "cryptsetup luksAddKey --key-file={tmp} --pbkdf-force-iterations=7598376 --key-slot=0 /dev/vdb2\n"
        ))
        .expect("GRUB's prompt gets a passphrase");
    let open = asm
        .find(&format!(
            "cryptsetup open --key-file={tmp} /dev/vdb2 {}\n",
            open_as()
        ))
        .expect(&asm);
    assert!(ask < open, "{asm}");
    assert_eq!(asm.matches("luksAddKey").count(), 1, "{asm}");
    let keys: Vec<(String, &str)> = b
        .keys
        .iter()
        .map(|k| (k.names[0].clone(), k.unlock))
        .collect();
    assert_eq!(keys, vec![(open_as(), "passphrase")]);
    boot_steps(&plan_text_of(b.stage(Stage::Boot)), "shimx64.efi");

    // --json: nothing prompts, so GRUB's passphrase is a key_needed problem.
    let b = plan(&v, &["--json"]);
    let p = b.coded_problems();
    let k: Vec<_> = p
        .iter()
        .filter(|x| x.code == ProblemCode::KeyNeeded)
        .collect();
    assert_eq!(k.len(), 1, "{p:?}");
    assert!(k[0].text.contains("GRUB"), "{}", k[0].text);

    // --key-file (BackShot1's typed passphrase): its keyslot is GRUB's, and
    // the key file joins it; nothing asked, nothing removed (slots 0 and 1,
    // and the key file's cost, as on the source).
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
    assert!(
        bt.contains(" 2) cryptsetup luksAddKey --key-file=/root/disk-passphrase --pbkdf-force-iterations=1000000 --key-slot=1 /dev/vdb2 /mnt/bko-target/crypto_keyfile.bin ;; ")
            && !bt.contains("luksRemoveKey")
            && bt.contains(INSTALL)
            && bt.contains("env LANG=C update-grub\n"),
        "{bt}"
    );
}

/// The unsigned path (grub-install left grubx64.efi alone in EFI/sparky,
/// NVRAM to it): the same plan, the boot entry to grubx64.efi.
#[test]
fn sparky_unsigned_grub() {
    let v = run(&tree(false), true, FakeRunner::default());
    assert_eq!(s(&v, &["os", "id"]), "sparky");
    let b = plan(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let keys: Vec<(String, &str)> = b
        .keys
        .iter()
        .map(|k| (k.names[0].clone(), k.unlock))
        .collect();
    assert_eq!(keys, vec![(open_as(), "passphrase")]);
    boot_steps(&plan_text_of(b.stage(Stage::Boot)), "grubx64.efi");
}

/// SPARKY's tree with no NVRAM entry on the layout's disks (the source
/// booted through the fallback EFI/boot/bootx64.efi, or its NVRAM was
/// cleared), dumped and planned: the boot stage's text, with no note on
/// the booting fallback.  EDIT changes the tree first.
fn no_nvram_boot(edit: impl FnOnce(&Tree)) -> String {
    let t = tree(true);
    for n in ["Boot0001", "BootOrder", "BootCurrent"] {
        std::fs::remove_file(t.p(&format!(
            "/sys/firmware/efi/efivars/{n}-{}",
            crate::efi::GLOBAL
        )))
        .unwrap();
    }
    edit(&t);
    let v = run(&t, true, FakeRunner::default());
    assert_eq!(s(&v, &["os", "id"]), "sparky");
    let b = plan(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    // The booting fallback is a copy of the picked directory's GRUB, so
    // nothing is said of it (`unrenewed_fallback`).
    assert!(
        !b.notes.iter().any(|n| n.contains("booting fallback")),
        "{:?}",
        b.notes
    );
    plan_text_of(b.stage(Stage::Boot))
}

/// No NVRAM entry: bootloader_id() has only its ESP scan to go by, which
/// finds EFI/debian (securebootfix's copy, listed first: Sys::list is
/// case-sensitive) and EFI/sparky holding the same shim and GRUB, the
/// fallback a copy of both directories' GRUB.  It takes the one the
/// os-release ID (sparky) names, spelled as the ESP spells it (the fix
/// approved by the user 2026-12-13, docs/design/sparky.md):
/// grub-install --bootloader-id=sparky, the directory Calamares's
/// --bootloader-id=Sparky wrote (FAT ignores case), and the fallback from
/// EFI/sparky; securebootfix's EFI/debian is left as restored.  No entry
/// is made: the source had none.
#[test]
fn sparky_no_nvram() {
    let bt = no_nvram_boot(|_| {});
    assert!(
        bt.contains(&INSTALL.replace("=Sparky", "=sparky"))
            && bt.contains("cp /mnt/bko-target/boot/efi/EFI/sparky/grubx64.efi /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI\n")
            && !bt.contains("--bootloader-id=debian")
            && !bt.contains("EFI/debian")
            && !bt.contains("efibootmgr --quiet --create"),
        "{bt}"
    );
}

/// Neither the os-release ID nor GRUB_DISTRIBUTOR naming a directory:
/// GRUB_DISTRIBUTOR as Sparky's image had it before Calamares's grubcfg
/// (`lsb_release`, not known without running it), and the installer's
/// directory EFI/sparkylinux (a branding other than the ID).  The
/// fallback is a copy of both directories' GRUB, so both stay candidates,
/// and of those the one other than "debian" holding EFI/debian's image is
/// taken, by the dump's own same_as: securebootfix's copy is passed over.
#[test]
fn sparky_no_nvram_unnamed_dir() {
    let bt = no_nvram_boot(|t| {
        let g = std::fs::read_to_string(t.p("/etc/default/grub")).unwrap();
        let g = g.replace(
            "GRUB_DISTRIBUTOR='Sparky'",
            "GRUB_DISTRIBUTOR=`lsb_release -i -s 2> /dev/null || echo Debian`",
        );
        std::fs::write(t.p("/etc/default/grub"), g).unwrap();
        std::fs::rename(
            t.p("/boot/efi/EFI/sparky"),
            t.p("/boot/efi/EFI/sparkylinux"),
        )
        .unwrap();
    });
    assert!(
        bt.contains(&INSTALL.replace("=Sparky", "=sparkylinux"))
            && bt.contains("cp /mnt/bko-target/boot/efi/EFI/sparkylinux/grubx64.efi /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI\n")
            && !bt.contains("--bootloader-id=debian"),
        "{bt}"
    );
}

/// With EFI/debian the only directory holding GRUB (EFI/sparky gone; the
/// fallback beside it), the scan takes it, whatever GRUB_DISTRIBUTOR says:
/// one candidate is not a choice.  The fallback, a copy of its GRUB, is
/// renewed from it.
#[test]
fn sparky_no_nvram_debian_only() {
    let bt = no_nvram_boot(|t| {
        std::fs::remove_dir_all(t.p("/boot/efi/EFI/sparky")).unwrap();
    });
    assert!(
        bt.contains(&INSTALL.replace("=Sparky", "=debian"))
            && bt.contains("cp /mnt/bko-target/boot/efi/EFI/debian/grubx64.efi /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI\n"),
        "{bt}"
    );
}

/// Started by a boot entry for another directory, with EFI/sparky there.
/// Ubuntu's: GRUB goes to EFI/sparky, with its fallback, not over Ubuntu's
/// loader, and with no entry for EFI/sparky the plan says what starts it.
/// EFI/debian: securebootfix's copy of EFI/sparky, or a real Debian's,
/// Sparky's parent, which the dump doesn't tell apart: GRUB goes there, as
/// the entry says and as ever, so what started the source is renewed.
#[test]
fn sparky_started_from_another_directory() {
    for (dir, want) in [("ubuntu", "sparky"), ("debian", "debian")] {
        let t = tree(true);
        t.file(
            &format!("/sys/firmware/efi/efivars/Boot0001-{}", crate::efi::GLOBAL),
            efi_load_option(
                dir,
                1,
                ESP_START,
                ESP_SECTORS,
                ESP_PARTUUID,
                &format!("\\EFI\\{dir}\\shimx64.efi"),
            ),
        );
        if dir == "ubuntu" {
            t.file("/boot/efi/EFI/ubuntu/shimx64.efi", vec![5u8; 300])
                .file("/boot/efi/EFI/ubuntu/grubx64.efi", vec![6u8; 400]);
        }
        let b = plan(&run(&t, true, FakeRunner::default()), &[]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let bt = plan_text_of(b.stage(Stage::Boot));
        assert!(
            bt.contains(&INSTALL.replace("=Sparky", &format!("={want}")))
                && bt.contains(&format!("cp /mnt/bko-target/boot/efi/EFI/{want}/grubx64.efi /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI\n"))
                && bt.contains(&format!("--label {dir} --loader '\\EFI\\{dir}\\shimx64.efi'\n"))
                && !bt.contains("EFI/ubuntu"),
            "{bt}"
        );
        assert_eq!(bt.matches("--bootloader-id=").count(), 1, "{bt}");
        let n = b.notes.join("\n");
        assert_eq!(
            n.contains("names EFI/ubuntu, another system's, whose loader is left as restored; the source's boot order has no entry for EFI/sparky, and none is made: this system starts as the source did, by its entry for \\EFI\\ubuntu\\shimx64.efi, made again, or by the fallback EFI/BOOT/BOOTX64.EFI, written with this system's loader; to start it from EFI/sparky, make one "),
            dir == "ubuntu",
            "{n}"
        );
    }
}
