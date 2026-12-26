// ---- Parrot OS 7 (echo, Debian 13 trixie) -----------------------------------

use super::{LINUX, MIB, arr, efi_load_option, luks1_header, plan_text_of, put, run, s};
use crate::json::Value;
use crate::load::RUN_DIR;
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{btrfs, fat};
use crate::sys::FakeRunner;
use crate::testutil::Tree;
use std::fmt::Write as _;

/// Parrot 7.5's kernel, as the ISO has it.
const KV: &str = "7.2.11+parrot7.1-amd64";
/// The ESP's PARTUUID and vfat volume ID; the LUKS1 container's UUID; the
/// btrfs inside it (`btrfs::sample`'s).
const ESP_PARTUUID: &str = "9a770000-0000-4000-8000-000000000001";
const ESP_ID: &str = "9A77-0001";
const LUKS: &str = "2794d27a-2003-4fab-a467-8c16062f8a33";
const ROOT: &str = "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";

/// The mapping's name, as Calamares's fstab module writes crypttab.
fn open_as() -> String {
    format!("luks-{LUKS}")
}

/// parrot-bootstrap.sh's install in small (docs/design/parrot.md), as the
/// rehearsal's third run left it: GPT, p1 the ESP "EFI" at 2 MiB, FAT32, at
/// /boot/efi; p2 (no GPT name) a LUKS1 container (`luks1_header`: aes
/// xts-plain64, sha256, 512-bit key; slot 0 the passphrase, slot 1
/// `/crypto_keyfile.bin`) opened as luks-UUID, btrfs on it with @ at / and
/// @home at /home, /boot inside @ (`GRUB_ENABLE_CRYPTODISK=y`); crypttab's
/// key file with keyscript=/bin/cat, carried by initramfscfg's
/// `encrypt_hook`; GRUB 2.14 without shim in EFI/Parrot, NVRAM's Parrot entry
/// the one that booted; /tmp a tmpfs, no swap; initramfs-tools with
/// cryptsetup-initramfs.
fn tree() -> Tree {
    use crate::efi::GLOBAL;
    let t = Tree::new("scn-parrot");
    let k = KV;
    let mut img = vec![0u8; 100 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "9a770000-0000-4000-8000-00000000d15c",
            parts: vec![
                (ESP, ESP_PARTUUID, 4096, 75775, 0, "EFI"),
                (
                    LINUX,
                    "9a770000-0000-4000-8000-000000000002",
                    75776,
                    204_732,
                    0,
                    "",
                ),
            ],
        },
    );
    put(&mut img, 4096, &fat::sample::fat32(71680, 0x9a77_0001, ""));
    put(&mut img, 75776, &luks1_header(LUKS));
    let root_fs = btrfs::sample::image("", 0x1 | 0x20 | 0x40 | 0x100 | 0x200);
    let name = open_as();
    let hex = LUKS.replace('-', "");
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let grub_cfg = format!(
        "insmod part_gpt\ninsmod cryptodisk\ninsmod luks\ninsmod gcry_rijndael\ninsmod gcry_sha256\ninsmod btrfs\ncryptomount -u {hex}\nsearch --no-floppy --fs-uuid --set=root --hint='cryptouuid/{hex}' {ROOT}\nmenuentry 'Parrot OS 7 GNU/Linux' --class parrot --class gnu-linux --class gnu --class os {{\n\tcryptomount -u {hex}\n\tlinux\t/@/boot/vmlinuz-{k} root=UUID={ROOT} ro rootflags=subvol=@ quiet splash noautomount quiet cryptdevice=UUID={LUKS}:{name} root=/dev/mapper/{name} splash\n\tinitrd\t/@/boot/initrd.img-{k}\n}}\n"
    );
    let opts = "rw,ssd,discard=async,space_cache=v2";
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 4096, 71680, &img)
        .partition("vda", "vda2", "254:2", 2, 75776, 128_957, &img)
        .file("/sys/block/vda/device/model", "")
        .symlink(&format!("/dev/disk/by-partuuid/{ESP_PARTUUID}"), "../../vda1")
        .disk("dm-0", "253:0", &root_fs, 512)
        .file("/sys/block/dm-0/dm/name", format!("{name}\n"))
        .file("/sys/block/dm-0/dm/uuid", format!("CRYPT-LUKS1-{hex}-{name}\n"))
        .file("/sys/block/dm-0/slaves/vda2", "")
        .file("/sys/block/vda/vda2/holders/dm-0", "")
        .symlink(&format!("/dev/mapper/{name}"), "../dm-0")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("Boot0002"), efi_load_option("Parrot", 1, 4096, 71680, ESP_PARTUUID, "\\EFI\\Parrot\\grubx64.efi"))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 2, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 2, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file("/proc/self/mountinfo", format!("26 1 0:25 /@ / rw,relatime shared:1 - btrfs /dev/mapper/{name} {opts},subvolid=256,subvol=/@\n27 26 0:25 /@home /home rw,relatime shared:2 - btrfs /dev/mapper/{name} {opts},subvolid=257,subvol=/@home\n28 26 0:31 / /tmp rw,noatime shared:3 - tmpfs tmpfs rw,inode64\n29 26 254:1 / /boot/efi rw,relatime shared:4 - vfat /dev/vda1 rw,fmask=0022,dmask=0022,codepage=437,iocharset=ascii,shortname=mixed,utf8,errors=remount-ro\n"))
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n")
        .file("/etc/fstab", format!("# /etc/fstab: static file system information.\n# <file system>             <mount point>  <type>  <options>  <dump>  <pass>\nUUID={ESP_ID}                            /boot/efi      vfat    defaults   0 2\n/dev/mapper/{name} /              btrfs   subvol=/@,defaults 0 0\n/dev/mapper/{name} /home          btrfs   subvol=/@home,defaults 0 0\ntmpfs                                     /tmp           tmpfs   defaults,noatime,mode=1777 0 0\n"))
        .file("/etc/crypttab", format!("# <name>               <device>                         <password> <options>\n{name} UUID={LUKS}     /crypto_keyfile.bin luks,discard,keyscript=/bin/cat\n"))
        .file("/crypto_keyfile.bin", vec![7u8; 2048])
        .file("/usr/lib/os-release", crate::osrel::tests::PARROT)
        .symlink("/etc/os-release", "../usr/lib/os-release")
        .file("/etc/debian_version", "13.6\n")
        .symlink("/lib", "usr/lib")
        .file(&format!("/boot/vmlinuz-{k}"), "k")
        .file(&format!("/boot/initrd.img-{k}"), "initramfs-tools")
        .file(&format!("/boot/config-{k}"), "")
        .file(&format!("/boot/System.map-{k}"), "")
        .file("/boot/grub/grub.cfg", &grub_cfg)
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file("/etc/default/grub", format!("GRUB_DEFAULT=0\nGRUB_TIMEOUT=5\nGRUB_DISTRIBUTOR='Parrot'\nGRUB_CMDLINE_LINUX_DEFAULT='quiet cryptdevice=UUID={LUKS}:{name} root=/dev/mapper/{name} splash'\nGRUB_CMDLINE_LINUX=\"\"\nGRUB_DISABLE_OS_PROBER=false\nGRUB_ENABLE_CRYPTODISK=y\n"))
        .file("/etc/default/grub.d/grub.cfg", "GRUB_DISTRIBUTOR=\"Parrot OS 7\"\nGRUB_CMDLINE_LINUX=\"quiet splash noautomount\"\nGRUB_DISABLE_OS_PROBER=false\nGRUB_ENABLE_CRYPTODISK=y\n")
        .file("/etc/initramfs-tools/initramfs.conf", "MODULES=most\nCOMPRESS=zstd\n")
        .file("/etc/initramfs-tools/conf.d/calamares-safe-initramfs.conf", "UMASK=0077\n")
        .file("/etc/initramfs-tools/conf.d/initramfs-permissions", "UMASK=0077\n")
        .file("/usr/share/initramfs-tools/hooks/encrypt_hook", "#!/bin/sh\nPREREQ=\"\"\nprereqs()\n{\n    echo \"$PREREQ\"\n}\ncase $1 in\nprereqs)\n    prereqs\n    exit 0\n    ;;\nesac\n. /usr/share/initramfs-tools/hook-functions\nif [ -f /crypto_keyfile.bin ]\nthen\n    cp /crypto_keyfile.bin ${DESTDIR}\nfi\nif [ -f /etc/crypttab ]\nthen\n    cp /etc/crypttab ${DESTDIR}/etc/\nfi\n")
        .dir(&format!("/usr/lib/modules/{k}/kernel"))
        .file("/boot/efi/EFI/Parrot/grubx64.efi", vec![2u8; 400])
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/sys/kernel/hostname", "partest\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/@/boot/vmlinuz-{k} root=UUID={ROOT} ro rootflags=subvol=@ quiet splash noautomount quiet cryptdevice=UUID={LUKS}:{name} root=/dev/mapper/{name} splash\n"));
    let pkgs = [
        ("grub-efi-amd64", "2.14-2parrot3"),
        ("grub-efi-amd64-bin", "2.14-2parrot3"),
        ("grub-efi-amd64-unsigned", "2.14-2parrot3"),
        ("grub-common", "2.14-2parrot3"),
        ("grub2-common", "2.14-2parrot3"),
        ("linux-image-amd64", "7.2.11-1parrot1"),
        ("linux-image-7.2.11+parrot7.1-amd64", "7.2.11-1parrot1"),
        ("initramfs-tools", "1:20250815~deb13u1"),
        ("cryptsetup", "2:2.7.5-2"),
        ("cryptsetup-initramfs", "2:2.7.5-2"),
        ("btrfs-progs", "6.14-1"),
        ("efibootmgr", "18-2"),
        ("os-prober", "1.83"),
        ("dosfstools", "4.2-1.2"),
    ];
    let status = pkgs.iter().fold(String::new(), |mut out, (n, v)| {
        let _ = write!(
            out,
            "Package: {n}\nStatus: install ok installed\nArchitecture: amd64\nVersion: {v}\n\n"
        );
        out
    });
    t.file("/var/lib/dpkg/status", status);
    t
}

/// What btrfs answers on it: @ and @home in the top level, nothing else.
fn runner() -> FakeRunner {
    let u = |n: u32| format!("9a77b000-0000-4000-8000-000000000{n}");
    FakeRunner::default()
        .with(
            "btrfs subvolume list -a -p -u -q /",
            &format!(
                "ID 256 gen 300 parent 5 top level 5 parent_uuid - uuid {} path <FS_TREE>/@\nID 257 gen 40 parent 5 top level 5 parent_uuid - uuid {} path <FS_TREE>/@home\n",
                u(256),
                u(257)
            ),
        )
        .with("btrfs subvolume get-default /", "ID 5 (FS_TREE)\n")
        .with("btrfs subvolume list -a -r /", "")
        .with("btrfs property get -t s /", "ro=false\n")
        .with("btrfs property get -t i /", "")
        .with("btrfs property get -t s /home", "ro=false\n")
        .with("btrfs property get -t i /home", "")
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

/// Parrot OS 7.5 read back and planned (docs/design/parrot.md, "bko-holt
/// support"): supported by its ID and major; everything else is load's
/// generic Debian-family and LUKS1 path, with no Parrot case in it.  The
/// LUKS1 container made again as LUKS1 with its UUID, cipher, hash, key
/// size, offset and first keyslot's cost (GRUB 2.14's cryptodisk reads
/// /boot through it); GRUB's passphrase keyslot asked for beside the
/// temporary key; @ and @home made again; in the boot stage the restored
/// `/crypto_keyfile.bin` gets its keyslot back before update-initramfs
/// (whose restored `encrypt_hook` puts it in the image), then grub-install
/// into EFI/Parrot (the source's spelling, from NVRAM's entry), grub.cfg
/// remade with os-prober off (grub-mkconfig -o /boot/grub/grub.cfg, what
/// Debian's update-grub runs), and NVRAM's Parrot entry made again.
/// Nothing rewrites crypttab, /etc/default/grub or fstab.
#[test]
#[allow(clippy::too_many_lines)]
fn parrot_guest() {
    use crate::load::Stage;
    assert!(crate::osrel::supported("parrot", "7.5"));
    let v = run(&tree(), true, runner());
    assert_eq!(s(&v, &["os", "id"]), "parrot");
    assert_eq!(s(&v, &["os", "version_id"]), "7.5");
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    let loader = v.at(&["boot", "loader"]).unwrap();
    let lc = loader.compact();
    assert_eq!(s(loader, &["name"]), "grub", "{lc}");
    assert_eq!(s(loader, &["package"]), "grub-efi-amd64", "{lc}");
    assert_eq!(loader.get("via_shim"), Some(&Value::Bool(false)), "{lc}");
    assert_eq!(
        s(&v, &["boot", "initramfs", "generator"]),
        "initramfs-tools"
    );
    let dg = v.at(&["boot", "grub", "default_grub"]).unwrap();
    assert_eq!(s(dg, &["GRUB_ENABLE_CRYPTODISK"]), "y");
    // grub.d's file is read after /etc/default/grub, as grub-mkconfig does.
    assert_eq!(s(dg, &["GRUB_DISTRIBUTOR"]), "Parrot OS 7");
    assert_eq!(s(&v, &["storage", "crypttab", "0", "name"]), open_as());
    assert_eq!(
        s(&v, &["storage", "crypttab", "0", "key_file"]),
        "/crypto_keyfile.bin"
    );
    let luks = v
        .at(&["storage", "disks", "0", "partitions", "1", "content"])
        .unwrap();
    assert_eq!(s(luks, &["type"]), "crypto_LUKS");
    assert_eq!(s(luks, &["version"]), "1");
    assert_eq!(s(luks, &["uuid"]), LUKS);
    let subs: Vec<&str> = arr(&v, &["storage", "btrfs", "0", "subvolumes"])
        .iter()
        .map(|x| s(x, &["path"]))
        .collect();
    assert_eq!(subs, vec!["<FS_TREE>/@", "<FS_TREE>/@home"]);
    let files: Vec<&str> = arr(&v, &["boot", "esps", "0", "contents", "files"])
        .iter()
        .map(|f| s(f, &["path"]))
        .collect();
    assert_eq!(files, vec!["EFI/Parrot/grubx64.efi"]);

    let b = plan(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let name = open_as();
    let tmp = format!("{RUN_DIR}/keys/{name}");
    let asm = plan_text_of(b.stage(Stage::Assemble));
    assert!(
        asm.contains(&format!("cryptsetup luksFormat --batch-mode --type=luks1 --volume-key-file={RUN_DIR}/keys/{name}.volume-key --cipher=aes-xts-plain64 --key-size=512 --hash=sha256 --offset=4096 --pbkdf-force-iterations=7598376 --uuid={LUKS} --key-file={tmp} /dev/vdb2\n")),
        "{asm}"
    );
    assert!(
        asm.contains(&format!(
            "cryptsetup luksAddKey --key-file={tmp} --pbkdf-force-iterations=7598376 /dev/vdb2\n"
        )),
        "GRUB's prompt gets a passphrase: {asm}"
    );
    assert_eq!(asm.matches("luksAddKey").count(), 1, "{asm}");
    let keys: Vec<(String, &str)> = b
        .keys
        .iter()
        .map(|k| (k.names[0].clone(), k.unlock))
        .collect();
    assert_eq!(keys, vec![(name.clone(), "passphrase")]);
    let top = format!("{RUN_DIR}/btrfs/{ROOT}");
    let fmt = plan_text_of(b.stage(Stage::Format));
    assert!(
        fmt.contains(&format!("btrfs subvolume create {top}/@\n"))
            && fmt.contains(&format!("btrfs subvolume create {top}/@home\n")),
        "{fmt}"
    );
    let mnt = plan_text_of(b.stage(Stage::Mount));
    assert!(
        mnt.contains(&format!("subvol=/@ /dev/mapper/{name} /mnt/bko-target\n"))
            && mnt.contains(&format!(
                "subvol=/@home /dev/mapper/{name} /mnt/bko-target/home\n"
            )),
        "{mnt}"
    );
    let bt = plan_text_of(b.stage(Stage::Boot));
    // GRUB reads /boot through it: the key file added with the temporary
    // key (or, that gone, the passphrase asked for), then the temporary
    // key removed; the passphrase's keyslot stays.
    let add = bt
        .find(&format!("sh -c '{}cryptsetup open --test-passphrase --key-file=\"$k\" /dev/vdb2 2>/dev/null; s=$?; case $s in 0) : ;; 2) if [ -e {tmp} ]; then cryptsetup luksAddKey --key-file={tmp} /dev/vdb2 \"$k\"; else cryptsetup luksAddKey /dev/vdb2 \"$k\"; fi || exit ;; ", super::key_or_fail_kept("/crypto_keyfile.bin", &name, "/dev/vdb2", crate::keylink::Kept::TempOr("the passphrase GRUB asks for", None))))
        .expect(&bt);
    // No swap, so no resume= to keep: plain update-initramfs.
    let initramfs = bt
        .find("chroot /mnt/bko-target update-initramfs -u -k all\n")
        .expect(&bt);
    let install = bt
        .find("chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=Parrot --no-nvram\n")
        .expect(&bt);
    let off = bt
        .find("mount --bind /mnt/bko-target/usr/bin/true /mnt/bko-target/usr/bin/os-prober")
        .expect(&bt);
    let cfg = bt
        .find("chroot /mnt/bko-target env LANG=C grub-mkconfig -o /boot/grub/grub.cfg\n")
        .expect(&bt);
    let nvram = bt
        .find("--label Parrot --loader '\\EFI\\Parrot\\grubx64.efi'\n")
        .expect(&bt);
    assert!(
        add < initramfs && initramfs < install && install < off && off < cfg && cfg < nvram,
        "{bt}"
    );
    assert_eq!(bt.matches("grub-install").count(), 1, "{bt}");
    // The commands, not their comments.
    let all: String = super::plan_text(&b)
        .lines()
        .filter(|l| !l.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    for x in [
        "--removable",
        "--force-extra-removable",
        "shim",
        "EFI/BOOT",
        "--bootloader-id=parrot",
        "--bootloader-id=debian",
        "GRUB_ENABLE_CRYPTODISK",
        "GRUB_DISTRIBUTOR",
        "/etc/crypttab",
        "/etc/fstab",
        "luks2",
    ] {
        assert!(!all.contains(x), "{x}: {all}");
    }

    // --removable: the fallback copy too, by what the restored
    // grub-install offers (Debian's --force-extra-removable), checked.
    let bt = plan_text_of(plan(&v, &["--removable"]).stage(Stage::Boot));
    assert!(
        bt.contains("*--force-extra-removable*) chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=Parrot --no-nvram --force-extra-removable ;; ")
            && bt.contains("cmp -s /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI /mnt/bko-target/boot/efi/EFI/Parrot/grubx64.efi"),
        "{bt}"
    );

    // --key-file (BackShot1's typed passphrase): its keyslot is GRUB's, and
    // the key file joins it; nothing asked.  The boot stage's other steps
    // as before.
    let given = format!("{name}=/root/disk-passphrase");
    let b = plan(&v, &["--key-file", &given]);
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
    let add = bt
        .find(&format!(" 2) cryptsetup luksAddKey --key-file=/root/disk-passphrase /dev/vdb2 \"$k\" || {} ;; ", super::given_add_failed("/root/disk-passphrase", &name, "/dev/vdb2", "/crypto_keyfile.bin")))
        .expect(&bt);
    let initramfs = bt
        .find("chroot /mnt/bko-target update-initramfs -u -k all\n")
        .expect(&bt);
    assert!(
        add < initramfs && bt.contains("--bootloader-id=Parrot --no-nvram\n"),
        "{bt}"
    );
}

/// Parrot's row takes its own ID only: the same dump under Parrot 6's
/// `VERSION_ID` (Debian 12), or under an ID that only names parrot in
/// `ID_LIKE`, is refused by load, which says what it supports.
#[test]
fn parrot_other_releases_refused() {
    use crate::load::layout::Layout;
    let v = run(&tree(), true, runner());
    let with = |id: &str, ver: &str| {
        let mut w = v.clone();
        let os = w.get_mut("os").unwrap();
        os.put("id", id);
        os.put("version_id", ver);
        Layout::from_json(w)
    };
    assert!(with("parrot", "7.5").is_ok());
    assert!(with("parrot", "7.6").is_ok());
    for (id, ver) in [
        ("parrot", "6.4"),
        ("parrot", "8.0"),
        ("parrot-remix", "7.5"),
    ] {
        let e = with(id, ver).err().unwrap_or_else(|| panic!("{id} {ver}"));
        assert!(e.contains("Parrot OS 7"), "{e}");
    }
}
