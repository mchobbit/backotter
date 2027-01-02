//! openmamba (rolling, snapshot 2026.11; docs/design/openmamba.md) as its
//! Calamares installs it with "Erase disk" and "Encrypt system", every other
//! choice at its default, as `testvm/realworld/openmamba-bootstrap.sh`
//! replays it (its QEMU rehearsal 4 checked the installed system), in small:
//! the ESP is 300 MiB there.

use super::{
    LINUX, arr, assert_shares, efi_load_option, luks1_header, plan_text_of, put, run, s, u,
};
use crate::efi::GLOBAL;
use crate::json::Value;
use crate::load::commands::{
    Built, Cmd, DRACUT_EACH_KERNEL, DRACUT_EACH_KERNEL_TAB, OPENMAMBA_DRACUT_EACH_KERNEL,
    OPENMAMBA_DRACUT_EACH_KERNEL_TAB,
};
use crate::load::{RUN_DIR, Stage, shell_quote};
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{btrfs, fat};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

const MIB: usize = 1 << 20;
/// `uname -r` of the snapshot's kernel; its modules in /usr/lib/modules
/// (/lib a link to usr/lib).
const KV: &str = "6.18.67-1mamba-x86_64";
const ESP_PARTUUID: &str = "3a3ba0ba-0000-4000-8000-000000000001";
const LUKS_PARTUUID: &str = "3a3ba0ba-0000-4000-8000-000000000002";
/// The LUKS1 container's UUID, and so its mapper name `luks-UUID`.
const LUKS: &str = "3a3ba1ba-6b0a-4d6c-9a2e-8f7e1d2c3b4a";
/// The ESP's FAT volume id (`fat::sample::fat32`'s `0x3a3b_0001`).
const ESP_ID: &str = "3A3B-0001";
/// The btrfs inside the container (`btrfs::sample::image`'s UUID).
const ROOT: &str = "b0b1b2b3-b4b5-b6b7-b8b9-babbbcbdbebf";
/// The mount module's subvolumes, all in the top level, where fstab mounts
/// them, and their IDs (in the order the module makes them).
const SUBVOLS: [(&str, &str, u32); 6] = [
    ("@", "/", 256),
    ("@home", "/home", 257),
    ("@cache", "/var/cache", 258),
    ("@log", "/var/log", 259),
    ("@snapshots", "/.snapshots", 260),
    ("@swap", "/swap", 261),
];
/// openmamba-postinstall's snapper snapshot 1 ("after installation") of
/// @, in @snapshots (Arch's layout, not openSUSE's): its path and ID.
const SNAPSHOT: (&str, u32) = ("@snapshots/1/snapshot", 262);
/// The NVRAM entry the bootloader module's grub-install makes.
const ENTRY: &str = "openmamba";
const LOADER: &str = "\\EFI\\openmamba\\grubx64.efi";

fn mapper() -> String {
    format!("luks-{LUKS}")
}

/// The fstab module's /etc/fstab (its own column format,
/// docs/design/openmamba.md "fstab"): the ESP by UUID, each subvolume by
/// the mapper path, @swap with noatime, the swap file, /tmp on a tmpfs
/// (the root's disk is an SSD).
fn fstab() -> String {
    let m = mapper();
    let line = |d: &str, at: &str, t: &str, o: &str, p: u32| format!("{d:41} {at:<14} {t:<7} {o} 0 {p}\n");
    let mut f = String::from("# /etc/fstab: static file system information.\n#\n# Use 'blkid' to print the universally unique identifier for a device; this may\n# be used with UUID= as a more robust way to name devices that works even if\n# disks are added and removed. See fstab(5).\n#\n# <file system>             <mount point>  <type>  <options>  <dump>  <pass>\n");
    f.push_str(&line(&format!("UUID={ESP_ID}"), "/boot/efi", "vfat", "defaults,umask=0077", 2));
    for (sv, at, _) in SUBVOLS {
        let o = if sv == "@swap" { "defaults,noatime".to_string() } else { "defaults,compress=zstd:1".to_string() };
        f.push_str(&line(&format!("/dev/mapper/{m}"), at, "btrfs", &format!("subvol=/{sv},{o}"), 0));
    }
    f.push_str("/swap/swapfile                            swap           swap    defaults   0 0\n");
    f.push_str("tmpfs                                     /tmp           tmpfs   defaults,noatime,mode=1777 0 0\n");
    f
}

/// openmamba on its `NVMe` disk: GPT, p1 the ESP (GPT name `EFI`, FAT32)
/// at /boot/efi with umask=0077, holding GRUB as `EFI/openmamba/grubx64.efi`
/// and its copy at the fallback path (installEFIFallback, `EFI/boot`); p2
/// (`root`) LUKS1 as kpmcore makes it (`luks1_header`: the passphrase in
/// slot 0, `/crypto_keyfile.bin` in slot 1), opened as luks-U, holding the
/// btrfs with the six top-level subvolumes and snapper's snapshot 1 of @
/// in @snapshots.  /boot is in @: GRUB opens the root itself
/// (`GRUB_ENABLE_CRYPTODISK=y`, `rd.luks.uuid=U` on the command line),
/// crypttab names the volume with no key file, and dracut's
/// calamares-luks.conf carries crypttab and the key file into the host-only
/// /boot/initramfs-K.img.  A 512 MiB swap file in @swap, `SELinux` disabled,
/// booted from the bootloader module's NVRAM entry, Secure Boot off.
fn openmamba() -> Tree {
    let t = Tree::new("scn-openmamba");
    let m = mapper();
    let mut img = vec![0u8; 64 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "3a3ba0ba-0000-4000-8000-00000000d15c",
            parts: vec![
                (ESP, ESP_PARTUUID, 4096, 69631, 0, "EFI"),
                (LINUX, LUKS_PARTUUID, 69632, 131_038, 0, "root"),
            ],
        },
    );
    put(&mut img, 4096, &fat::sample::fat32(65536, 0x3a3b_0001, ""));
    put(&mut img, 69632, &luks1_header(LUKS));
    let hex = LUKS.replace('-', "");
    let v_ = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let mut mi = String::new();
    for (i, (sv, at, id)) in SUBVOLS.iter().enumerate() {
        let parent = if *at == "/" { 1 } else { 26 };
        let (o, so) = if *sv == "@swap" { ("rw,noatime", "") } else { ("rw,relatime", "compress=zstd:1,") };
        mi.push_str(&format!("{} {parent} 0:25 /{sv} {at} {o} shared:{} - btrfs /dev/mapper/{m} rw,{so}ssd,discard=async,space_cache=v2,subvolid={id},subvol=/{sv}\n", 26 + i, 1 + i));
    }
    mi.push_str("40 26 259:1 / /boot/efi rw,relatime shared:9 - vfat /dev/nvme0n1p1 rw,fmask=0077,dmask=0077,codepage=437,iocharset=ascii,shortname=mixed,utf8,errors=remount-ro\n41 26 0:31 / /tmp rw,noatime shared:10 - tmpfs tmpfs rw\n");
    let cmdline = format!("root=UUID={ROOT} ro rootflags=subvol=@ quiet rd.luks.uuid={LUKS} splash");
    let grub = vec![2u8; 400];
    t.disk("nvme0n1", "259:0", &img, 512)
        .partition("nvme0n1", "nvme0n1p1", "259:1", 1, 4096, 65536, &img)
        .partition("nvme0n1", "nvme0n1p2", "259:2", 2, 69632, 61407, &img)
        .file("/sys/block/nvme0n1/device/model", "QEMU NVMe Ctrl\n")
        .file("/sys/block/nvme0n1/queue/rotational", "0\n")
        .file("/sys/block/nvme0n1/nvme0n1p2/holders/dm-0", "")
        .disk("dm-0", "253:0", &btrfs::sample::image("", 0x1 | 0x10 | 0x20 | 0x40 | 0x100 | 0x200), 512)
        .file("/sys/block/dm-0/dm/name", format!("{m}\n"))
        .file("/sys/block/dm-0/dm/uuid", format!("CRYPT-LUKS1-{hex}-{m}\n"))
        .file("/sys/block/dm-0/slaves/nvme0n1p2", "")
        .symlink(&format!("/dev/mapper/{m}"), "../dm-0")
        .symlink(&format!("/dev/disk/by-partuuid/{ESP_PARTUUID}"), "../../nvme0n1p1")
        .symlink(&format!("/dev/disk/by-partuuid/{LUKS_PARTUUID}"), "../../nvme0n1p2")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&v_("Boot0001"), efi_load_option(ENTRY, 1, 4096, 65536, ESP_PARTUUID, LOADER))
        .file(&v_("BootOrder"), [7u8, 0, 0, 0, 1, 0])
        .file(&v_("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
        .file(&v_("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file("/proc/self/mountinfo", mi)
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/swap/swapfile                          file\t\t524284\t\t0\t\t-2\n")
        .file("/etc/fstab", fstab())
        .file(
            "/etc/crypttab",
            format!("# /etc/crypttab: mappings for encrypted partitions.\n#\n# Each mapped device will be created in /dev/mapper, so your /etc/fstab\n# should use the device names in /dev/mapper.\n#\n# <name>               <device>                         <password> <options>\n{m:21} {:<45} none luks\n", format!("UUID={LUKS}")),
        )
        .file("/usr/lib/os-release", crate::osrel::tests::OPENMAMBA)
        .symlink("/etc/os-release", "../usr/lib/os-release")
        .symlink("/lib", "usr/lib")
        .file("/etc/selinux/config", "SELINUX=disabled\nSELINUXTYPE=targeted\n")
        .file(
            "/etc/default/grub",
            format!("GRUB_TIMEOUT=5\nGRUB_DISTRIBUTOR='openmamba'\nGRUB_DEFAULT=saved\nGRUB_SAVEDEFAULT=false\nGRUB_DISABLE_OS_PROBER=false\nGRUB_CMDLINE_LINUX_DEFAULT='quiet rd.luks.uuid={LUKS} splash'\nGRUB_CMDLINE_LINUX=\"\"\nGRUB_ENABLE_CRYPTODISK=y\n"),
        )
        .file(
            "/etc/dracut.conf.d/calamares-luks.conf",
            "# Configuration file automatically written by the Calamares system installer\n# (This file is written once at install time and should be safe to edit.)\n# Enables support for LUKS full disk encryption with single sign on from GRUB.\n\n# force installing /etc/crypttab even if hostonly=\"no\", install the keyfile\ninstall_items+=\" /etc/crypttab /crypto_keyfile.bin \"\n",
        )
        .file("/crypto_keyfile.bin", vec![7u8; 2048])
        .file("/etc/snapper/configs/root", "SUBVOLUME=\"/\"\nFSTYPE=\"btrfs\"\nALLOW_GROUPS=\"sysadmin\"\nSYNC_ACL=\"yes\"\nTIMELINE_CREATE=\"no\"\nNUMBER_LIMIT=\"2-10\"\nNUMBER_LIMIT_IMPORTANT=\"4-10\"\n")
        .file("/etc/sysconfig/snapper", "SNAPPER_CONFIGS=\"root\"\n")
        .file("/.snapshots/1/info.xml", "<?xml version=\"1.0\"?>\n<snapshot>\n  <type>single</type>\n  <num>1</num>\n  <description>after installation</description>\n  <userdata>\n    <key>important</key>\n    <value>yes</value>\n  </userdata>\n</snapshot>\n")
        .file(&format!("/boot/vmlinuz-{KV}"), "k")
        .file(&format!("/boot/initramfs-{KV}.img"), "host-only")
        .file("/boot/intel-ucode.img", "u")
        .dir(&format!("/usr/lib/modules/{KV}/kernel/fs/btrfs"))
        .file("/boot/grub/x86_64-efi/normal.mod", "x")
        .file(
            "/boot/grub/grub.cfg",
            format!("set lang=en_US\ninsmod part_gpt\ninsmod cryptodisk\ninsmod luks\ninsmod btrfs\ncryptomount -u {hex}\nsearch --no-floppy --fs-uuid --set=root {ROOT}\nmenuentry 'openmamba' --class openmamba {{\n\tlinux\t/@/boot/vmlinuz-{KV} {cmdline}\n\tinitrd\t/@/boot/intel-ucode.img /@/boot/initramfs-{KV}.img\n}}\nsubmenu 'openmamba snapshots' {{\n}}\n"),
        )
        .file("/boot/efi/EFI/openmamba/grubx64.efi", &grub)
        .file("/boot/efi/EFI/boot/bootx64.efi", &grub)
        .dir("/var/lib/rpm")
        .file("/proc/sys/kernel/osrelease", format!("{KV}\n"))
        .file("/proc/sys/kernel/hostname", "mambatest\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=/@/boot/vmlinuz-{KV} {cmdline}\n"));
    t
}

/// What rpm, btrfs and cryptsetup answer on openmamba T: a few of the
/// storage and boot stack's packages (dnf5's rpm database; the release
/// fields as openmamba spells them, the versions the snapshot's: dracut
/// 113, GRUB 2.16, cryptsetup 2.8.6, snapper 0.13), the six top-level
/// subvolumes and snapshot 1 of @ in @snapshots, read-only; and
/// `/crypto_keyfile.bin` opening the root's LUKS1 container (nvme0n1p2),
/// as the dump's `cryptsetup open --test-passphrase` finds
/// (`boot.initramfs.dracut_key.opens`).
fn openmamba_runner(t: &Tree) -> FakeRunner {
    let rpms: String = [
        ("dracut", "113-1mamba"),
        ("grub", "2.16-1mamba"),
        ("grub-btrfs", "4.14-1mamba"),
        ("cryptsetup", "2.8.6-1mamba"),
        ("snapper", "0.13.2-1mamba"),
        ("efibootmgr", "18-1mamba"),
        ("dosfstools", "4.2-1mamba"),
        ("os-prober", "1.83-1mamba"),
    ]
    .iter()
    .map(|(n, v)| format!("{n}\t{v}\tx86_64\n"))
    .collect();
    let uu = |n: u32| format!("3a3bb7f5-0000-4000-8000-000000000{n}");
    let mut list = String::new();
    for (sv, _, id) in SUBVOLS {
        list.push_str(&format!("ID {id} gen 900 parent 5 top level 5 parent_uuid - uuid {} path <FS_TREE>/{sv}\n", uu(id)));
    }
    let (snap, sid) = SNAPSHOT;
    list.push_str(&format!("ID {sid} gen 640 parent 260 top level 260 parent_uuid {} uuid {} path <FS_TREE>/{snap}\n", uu(256), uu(sid)));
    let ro = format!("ID {sid} gen 640 top level 260 path <FS_TREE>/{snap}\n");
    let mut r = FakeRunner::default()
        .with("rpm -qa --qf %{NAME}\t%{VERSION}-%{RELEASE}\t%{ARCH}\n", &rpms)
        .with("btrfs subvolume list -a -p -u -q /", &list)
        .with("btrfs subvolume get-default /", "ID 5 (FS_TREE)\n")
        .with("btrfs subvolume list -a -r /", &ro)
        .with("btrfs property get -t s /.snapshots/1/snapshot", "ro=true\n")
        .with("btrfs property get -t i /.snapshots/1/snapshot", "")
        .with(&test_key("/dev/nvme0n1p2"), "Key slot 1 unlocked.\nCommand successful.\n");
    for (_, at, _) in SUBVOLS {
        r = r
            .with(&format!("btrfs property get -t s {at}"), "ro=false\n")
            .with(&format!("btrfs property get -t i {at}"), "");
    }
    r
}

/// The dump's `cryptsetup open --test-passphrase` of the tree's
/// `/crypto_keyfile.bin` on DEV (keyboard.rs `dracut_key_opens`).
fn test_key(dev: &str) -> String {
    format!("cryptsetup open --test-passphrase --verbose --key-file=/crypto_keyfile.bin {}", crate::lukscopy::fake_node(dev))
}

/// The dump V without its record of the key files that open its containers
/// (`content.key_files`), as a build before that field made it.
fn without_key_files(v: &Value) -> Value {
    let mut v = v.clone();
    for (d, p) in [("0", "1"), ("1", "0")] {
        v = super::mocaccino::without_in(&v, &["storage", "disks", d, "partitions", p, "content"], "key_files");
    }
    v
}

/// The dump of `openmamba()`, and its plan, the source disk nvme0n1 going to
/// nvme1n1.
fn openmamba_plan() -> (Value, Built) {
    let t = openmamba();
    plan_of(run(&t, true, openmamba_runner(&t)))
}

/// The plan of the dump V, nvme0n1 going to nvme1n1.
fn plan_of(v: Value) -> (Value, Built) {
    plan_to(v, &[("nvme0n1", "nvme1n1")])
}

/// The plan of the dump V, each source disk going to its pair's target.
fn plan_to(v: Value, pairs: &[(&str, &str)]) -> (Value, Built) {
    plan_with(v, pairs, &[])
}

/// The plan of the dump V, each source disk going to its pair's target,
/// with EXTRA arguments.
fn plan_with(v: Value, pairs: &[(&str, &str)], extra: &[&str]) -> (Value, Built) {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v.clone()).unwrap();
    let args: Vec<String> = ["l.json", "--repo", "/srv/repo", "--password-file", "/run/pw"].iter().chain(extra).map(ToString::to_string).collect();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
        unreachable!()
    };
    let b = commands::build(
        &l,
        &o,
        &Mapping {
            pairs: pairs.iter().map(|(a, b)| ((*a).to_string(), (*b).to_string())).collect(),
            ..Mapping::default()
        },
    );
    (v, b)
}

/// openmamba read back (docs/design/openmamba.md): supported by its ID at a
/// snapshot's `VERSION_ID`; UEFI, GRUB from `BootCurrent`'s entry, no shim,
/// in /boot/grub; dracut as the generator; the ESP's fallback loader a copy
/// of GRUB's image; the LUKS1 container with both keyslots, crypttab's
/// entry with no key file; the btrfs's six subvolumes and the read-only
/// snapshot; the swap file.
#[test]
fn openmamba_dump() {
    let (v, _) = openmamba_plan();
    assert_eq!(s(&v, &["os", "id"]), "openmamba");
    assert_eq!(s(&v, &["os", "version_id"]), "2026.11");
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "grub", "{}", l.compact());
    assert_eq!(l.get("via_shim"), Some(&Value::Bool(false)));
    assert_eq!(s(&v, &["boot", "grub", "dir"]), "/boot/grub");
    assert_eq!(s(&v, &["boot", "grub", "default_grub", "GRUB_ENABLE_CRYPTODISK"]), "y");
    assert_eq!(s(&v, &["boot", "efi", "boot_current"]), "0001");
    let e = &arr(&v, &["boot", "efi", "entries"])[0];
    assert_eq!((s(e, &["description"]), s(e, &["file"])), (ENTRY, LOADER));
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "dracut");
    for (p, ver) in [("dracut", "113-1mamba"), ("grub", "2.16-1mamba"), ("cryptsetup", "2.8.6-1mamba"), ("snapper", "0.13.2-1mamba")] {
        assert_eq!(s(&v, &["boot", "packages", p]), ver, "{p}");
    }
    let k = arr(&v, &["boot", "kernels", "installed"]);
    assert_eq!(k.iter().map(|k| s(k, &["version"])).collect::<Vec<_>>(), [KV], "{}", v.at(&["boot", "kernels"]).unwrap().compact());
    let esp = &arr(&v, &["boot", "esps"])[0];
    assert_eq!(s(esp, &["mounted_at"]), "/boot/efi");
    let files: Vec<(&str, Option<&str>)> = arr(esp, &["contents", "files"])
        .iter()
        .map(|f| (s(f, &["path"]), f.get("same_as").and_then(Value::as_str)))
        .collect();
    assert_eq!(
        files,
        [
            ("EFI/boot/bootx64.efi", Some("EFI/openmamba/grubx64.efi")),
            ("EFI/openmamba/grubx64.efi", Some("EFI/boot/bootx64.efi"))
        ]
    );
    let parts = arr(&v, &["storage", "disks", "0", "partitions"]);
    assert_eq!((s(&parts[0], &["partlabel"]), s(&parts[1], &["partlabel"])), ("EFI", "root"));
    let c = parts[1].get("content").unwrap();
    assert_eq!((s(c, &["type"]), s(c, &["uuid"]), s(c, &["version"])), ("crypto_LUKS", LUKS, "1"), "{}", c.compact());
    assert_eq!(u(c, &["key_bits"]), 512);
    assert_eq!(u(c, &["keyslots_active"]), 2);
    let tab = &arr(&v, &["storage", "crypttab"])[0];
    assert_eq!(s(tab, &["name"]), mapper(), "{}", tab.compact());
    assert!(tab.get("key_file").is_some_and(Value::is_null), "{}", tab.compact());
    // calamares-luks.conf's install_items key file, for the rd.luks.uuid=
    // container, which it opened when the dump tried it.
    assert_eq!(
        v.at(&["boot", "initramfs", "dracut_key"]).map(Value::compact),
        Some(format!(r#"{{"file":"/crypto_keyfile.bin","present":true,"luks_uuid":["{LUKS}"],"opens":{{"{LUKS}":true}}}}"#))
    );
    let subs: Vec<(&str, bool)> = arr(&v, &["storage", "btrfs", "0", "subvolumes"])
        .iter()
        .map(|x| (s(x, &["path"]), x.get("readonly") == Some(&Value::Bool(true))))
        .collect();
    let mut want: Vec<(String, bool)> = SUBVOLS.iter().map(|x| (format!("<FS_TREE>/{}", x.0), false)).collect();
    want.push((format!("<FS_TREE>/{}", SNAPSHOT.0), true));
    assert_eq!(subs, want.iter().map(|(p, r)| (p.as_str(), *r)).collect::<Vec<_>>());
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
}

/// openmamba planned (docs/design/openmamba.md, "What bko-holt has"): the
/// LUKS1 container made again as LUKS1 with its UUID, cipher, key size,
/// hash, payload offset and slot 0's iterations (GRUB opens it as fast as
/// before), its new passphrase asked for, and the restored
/// /crypto_keyfile.bin's keyslot added back in the boot stage; the six subvolumes, snapshot 1
/// shared from @ and read-only again; the ESP, then the boot stage: dracut
/// host-only for each kernel (`OPENMAMBA_DRACUT_EACH_KERNEL_TAB`), GRUB's
/// grub-install into EFI/openmamba under the plain names, its fallback copy
/// renewed, grub.cfg remade with os-prober off and the source's LANG, and
/// the NVRAM entry made again.
#[test]
fn openmamba_restore() {
    let (_, b) = openmamba_plan();
    let m = mapper();
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let keys: Vec<(String, &str, bool)> = b.keys.iter().map(|k| (k.names[0].clone(), k.unlock, k.given)).collect();
    assert_eq!(keys, [(m.clone(), "passphrase", false)]);
    // LUKS1 kept LUKS1 (GRUB 2.16's cryptodisk opens it with PBKDF2), with
    // luks1_header's parameters.  /crypto_keyfile.bin had slot 1 (dracut's
    // calamares-luks.conf `install_items`; the dump found it opens the
    // container, `dracut_key.opens`): luksFormat takes a temporary key, the
    // new passphrase gets a keyslot of its own (at slot 0's cost), and the
    // boot stage adds the restored key file's keyslot with the temporary
    // key, then removes that.  The key is a passphrase still (crypttab
    // names none), asked for; no note on the key file.
    let tmp = format!("{RUN_DIR}/keys/{m}");
    let asm = plan_text_of(b.stage(Stage::Assemble));
    let vk = format!("{RUN_DIR}/keys/{m}.volume-key");
    let fl: Vec<&str> = asm.lines().filter(|l| l.starts_with("cryptsetup luksFormat")).collect();
    assert_eq!(
        fl,
        [format!("cryptsetup luksFormat --batch-mode --type=luks1 --volume-key-file={vk} --cipher=aes-xts-plain64 --key-size=512 --hash=sha256 --offset=4096 --pbkdf-force-iterations=7598376 --uuid={LUKS} --key-slot=7 --key-file={tmp} /dev/nvme1n1p2")],
        "{asm}"
    );
    assert!(asm.contains(&format!(" luks1-digest /dev/nvme1n1p2 {vk} 452753\n")), "{asm}");
    assert!(asm.contains(&format!("cryptsetup open --key-file={tmp} /dev/nvme1n1p2 {m}\n")), "{asm}");
    assert!(!asm.contains("--type=luks2"), "{asm}");
    let dd = asm
        .find(&format!("# {m}: the source had a keyslot of the key file /crypto_keyfile.bin, which dracut's install_items carries into the initramfs; until that's restored, a temporary key, and a new passphrase beside it\ndd if=/dev/urandom of={tmp} bs=64 count=1 status=none\n"))
        .expect(&asm);
    let format = asm.find("cryptsetup luksFormat").unwrap();
    let ask = asm
        .find(&format!("# {m}: crypttab gives it no key file, and dracut's install_items carries /crypto_keyfile.bin, whose keyslot the source had: asks for the new passphrase, a keyslot beside the key file's, as the source had\ncryptsetup luksAddKey --key-file={tmp} --key-slot=0 --pbkdf-force-iterations=7598376 /dev/nvme1n1p2\n"))
        .expect(&asm);
    assert!(dd < format && format < ask, "{asm}");
    assert_eq!(asm.matches("luksAddKey").count(), 1, "{asm}");
    assert!(!b.notes.iter().any(|n| n.contains("/crypto_keyfile.bin")), "{:?}", b.notes);
    let bt = plan_text_of(b.stage(Stage::Boot));
    let add = bt
        .find(&format!("# {m}: the restored key file /crypto_keyfile.bin (dracut's install_items, which carries it into the initramfs), a keyslot beside the new passphrase (unless it opens /dev/nvme1n1p2 already), added with the temporary key, which is then removed (or, with it gone, with that passphrase, asked for)\n"))
        .expect(&bt);
    assert!(bt.contains(&format!("then cryptsetup luksAddKey --key-file={tmp} --key-slot=1 --pbkdf-force-iterations=1000000 /dev/nvme1n1p2 \"$k\"; else cryptsetup luksAddKey --key-slot=1 --pbkdf-force-iterations=1000000 /dev/nvme1n1p2 \"$k\"; fi")), "{bt}");
    assert!(bt.contains(&format!("cryptsetup luksRemoveKey /dev/nvme1n1p2 {tmp}")), "{bt}");
    assert_eq!(bt.matches("luksAddKey --key-file=").count(), 1, "{bt}");
    assert!(add < bt.find("dracut --force").expect(&bt), "{bt}");
    // The six subvolumes in the top level; the snapshot waits for the restore.
    let top = format!("{RUN_DIR}/btrfs/{ROOT}");
    let fmt = plan_text_of(b.stage(Stage::Format));
    assert!(fmt.contains(&format!("/dev/mapper/{m}")) && fmt.contains("mkfs.btrfs"), "{fmt}");
    let made: String = SUBVOLS.iter().map(|x| format!("btrfs subvolume create {top}/{}\n", x.0)).collect();
    assert!(fmt.contains(&made), "{fmt}");
    assert!(!fmt.contains("@snapshots/1"), "{fmt}");
    let mnt = plan_text_of(b.stage(Stage::Mount));
    for (sv, at, _) in SUBVOLS {
        let o = if sv == "@swap" { "noatime" } else { "compress=zstd:1" };
        let to = if at == "/" { "/mnt/bko-target".to_string() } else { format!("/mnt/bko-target{at}") };
        assert!(mnt.contains(&format!("mount -t btrfs -o subvol=/{sv},{o} /dev/mapper/{m} {to}\n")), "{sv}: {mnt}");
    }
    assert!(mnt.contains("mount -t vfat -o umask=0077 /dev/nvme1n1p1 /mnt/bko-target/boot/efi\n"), "{mnt}");
    // snapper's snapshot 1: left out of the main restore, made a snapshot
    // of @, exact from the backup with its extents shared, read-only again
    // (load/shared.rs, Arch's @snapshots mounted).
    let r = plan_text_of(b.stage(Stage::Restore));
    let (snap, sid) = SNAPSHOT;
    assert!(r.contains("!/.snapshots/1/snapshot/**\n"), "{r}");
    assert_shares(
        &plan_text_of(b.stage(Stage::Snapshots)),
        &top,
        [snap, "@", "/.snapshots/1/snapshot"],
        sid.into(),
        ["/", "@"],
    );
    let bt = plan_text_of(b.stage(Stage::Boot));
    // The boot stage: openmamba's host-only dracut once, then GRUB.
    let remake = format!("chroot /mnt/bko-target sh -c {}\n", shell_quote(OPENMAMBA_DRACUT_EACH_KERNEL_TAB));
    assert_eq!(bt.matches(&remake).count(), 1, "{bt}");
    assert!(!bt.contains(&shell_quote(DRACUT_EACH_KERNEL_TAB)) && !bt.contains(&shell_quote(DRACUT_EACH_KERNEL)), "{bt}");
    let dracut = b.stage(Stage::Boot).iter().find(|c| c.shell().contains("dracut --force")).unwrap();
    assert!(dracut.warns, "{bt}");
    let install = bt.find("chroot /mnt/bko-target grub-install --target=x86_64-efi --efi-directory=/boot/efi --bootloader-id=openmamba --no-nvram\n").expect(&bt);
    let fallback = bt.find("cp /mnt/bko-target/boot/efi/EFI/openmamba/grubx64.efi /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI\n").expect(&bt);
    let off = bt.find("[ ! -e /mnt/bko-target/usr/bin/os-prober ] || mount --bind /mnt/bko-target/usr/bin/true /mnt/bko-target/usr/bin/os-prober").expect(&bt);
    let cfg = bt.find("chroot /mnt/bko-target env LANG=en_US.UTF-8 GRUB_BTRFS_GBTRFS_DIRNAME=/run/bko-holt/grub-btrfs grub-mkconfig -o /boot/grub/grub.cfg\n").expect(&bt);
    let nvram = bt.find(&format!("efibootmgr --quiet --create --disk /dev/nvme1n1 --part 1 --label {ENTRY} --loader '{LOADER}'\n")).expect(&bt);
    assert!(bt.find(&remake).unwrap() < install && install < fallback && fallback < off && off < cfg && cfg < nvram, "{bt}");
    assert_eq!(bt.matches("grub-install").count(), 1, "{bt}");
    for x in ["grub2-", "update-grub", "mkinitcpio", "shimx64"] {
        assert!(!bt.contains(x), "{x}: {bt}");
    }
}

/// openmamba's dracut is `DRACUT_EACH_KERNEL`'s (and its crypttab
/// variant's) with `--hostonly` on each dracut run and each kernel's image
/// named, /boot/initramfs-K.img (`i`), where its kernel package's
/// %posttrans puts it, in place of `--kver K` (dracut's own choice of path);
/// lsinitrd reads that same file, never `-k K`'s guess.  Nothing else
/// changed.
#[test]
fn openmamba_dracut_is_the_loop_host_only() {
    const KEEP: &str = "${m:+--add-drivers \"$m\"} ${a:+--add \"$a\"} ${f:+--include \"$f\" /etc/cmdline.d/95resume.conf}";
    let named = |s: &str| {
        s.replace("|| continue; ", "|| continue; i=\"/boot/initramfs-${k##*/}.img\"; ")
            .replace("-k \"${k##*/}\" -f etc/cmdline.d/95resume.conf", "-f etc/cmdline.d/95resume.conf \"$i\"")
            .replace("-k \"${k##*/}\" -f etc/crypttab", "-f etc/crypttab \"$i\"")
            .replace("lsinitrd -k \"${k##*/}\"", "lsinitrd \"$i\"")
            .replace("dracut --force --kver \"${k##*/}\" ", "dracut --force --hostonly ")
            .replace(&format!("{KEEP} $x"), "\u{1}")
            .replace(KEEP, &format!("{KEEP} \"$i\" \"${{k##*/}}\""))
            .replace('\u{1}', &format!("{KEEP} $x \"$i\" \"${{k##*/}}\""))
    };
    assert_eq!(OPENMAMBA_DRACUT_EACH_KERNEL, named(DRACUT_EACH_KERNEL));
    assert_eq!(OPENMAMBA_DRACUT_EACH_KERNEL_TAB, named(DRACUT_EACH_KERNEL_TAB));
    for (s, runs, reads) in [(OPENMAMBA_DRACUT_EACH_KERNEL, 1, 2), (OPENMAMBA_DRACUT_EACH_KERNEL_TAB, 3, 4)] {
        assert_eq!(s.matches("i=\"/boot/initramfs-${k##*/}.img\"; ").count(), 1, "{s}");
        assert_eq!(s.matches("dracut --force ").count(), runs, "{s}");
        assert_eq!(s.matches("dracut --force --hostonly ${m:+").count(), runs, "{s}");
        assert_eq!(s.matches(" \"$i\" \"${k##*/}\"").count(), runs, "{s}");
        assert!(!s.contains("--kver") && !s.contains("-k \""), "{s}");
        // Every lsinitrd reads the image dracut writes.
        let args: Vec<&str> = s.split("lsinitrd ").skip(1).map(|a| a.split(" 2>/dev/null").next().unwrap()).collect();
        assert_eq!(args.len(), reads, "{s}");
        assert!(args.iter().all(|a| a.ends_with("\"$i\"")), "{args:?}");
    }
}

/// Both scripts run by sh over a fake tree (`$R` for the chroot's /), with
/// a lsinitrd that answers only for /boot/initramfs-K.img (a host-only
/// listing with btrfs and the resume module) and a dracut that prints its
/// arguments: dracut writes the image lsinitrd read, by name, host-only,
/// with the modules and resume= it had.
#[test]
fn openmamba_dracut_names_the_image_it_reads() {
    let t = crate::testutil::TempDir::new("openmamba-dracut");
    let (r, bin, tmp) = (t.path().join("root"), t.path().join("bin"), t.path().join("tmp"));
    for d in [r.join(format!("usr/lib/modules/{KV}/kernel/fs/btrfs")), bin.clone(), tmp.clone()] {
        std::fs::create_dir_all(d).unwrap();
    }
    std::os::unix::fs::symlink("usr/lib", r.join("lib")).unwrap();
    std::fs::write(r.join(format!("usr/lib/modules/{KV}/kernel/fs/btrfs/btrfs.ko.zst")), "m").unwrap();
    let img = format!("/boot/initramfs-{KV}.img");
    let lsinitrd = format!(
        "case \"$*\" in\n\
         '{img}') printf 'Image: {img}: 30M\\ndracut modules:\\nsystemd\\nresume\\nbtrfs\\n========\\n-rw-r--r--   1 root root 1 Dec 15 10:00 usr/lib/modules/{KV}/kernel/fs/btrfs/btrfs.ko.zst\\n========\\n' ;;\n\
         '-f etc/cmdline.d/95resume.conf {img}') echo ' resume=UUID=r' ;;\n\
         *) echo \"lsinitrd $*\" >&2; exit 1 ;;\nesac\n"
    );
    for (name, body) in [("lsinitrd", lsinitrd.as_str()), ("dracut", "printf '[%s]' \"$@\"; echo")] {
        let f = bin.join(name);
        std::fs::write(&f, format!("#!/bin/sh\n{body}\n")).unwrap();
        crate::testutil::executable(&f);
    }
    for script in [OPENMAMBA_DRACUT_EACH_KERNEL, OPENMAMBA_DRACUT_EACH_KERNEL_TAB] {
        let script = script.replace("/lib/modules/*", "$R/lib/modules/*").replace("\"/$p\"", "\"$R/$p\"");
        let o = std::process::Command::new("/bin/sh")
            .args(["-c", &script])
            .env("R", &r)
            .env("TMPDIR", &tmp)
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .output()
            .unwrap();
        let (out, err) = (String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        assert!(o.status.success() && err.is_empty(), "{out}{err}");
        let inc = out.split("[--include][").nth(1).and_then(|x| x.split(']').next()).unwrap_or_else(|| panic!("{out}"));
        assert!(inc.starts_with(&*tmp.display().to_string()), "{out}");
        assert_eq!(
            out,
            format!("[--force][--hostonly][--add-drivers][ btrfs][--add][resume][--include][{inc}][/etc/cmdline.d/95resume.conf][{img}][{KV}]\n")
        );
        assert_eq!(std::fs::read_dir(&tmp).unwrap().count(), 0);
    }
}

/// The host-only remake is openmamba's alone, by its os-release ID: the
/// same layout under another ID gets `DRACUT_EACH_KERNEL_TAB`, as before,
/// and no note on the key file's keyslot;
/// and openmamba without a crypttab (a plain btrfs install) gets the loop
/// without the crypttab keeping, host-only too.
#[test]
fn openmamba_dracut_only_for_openmamba() {
    let boot = |b: &Built| -> Vec<Cmd> { b.stage(Stage::Boot).iter().filter(|c| c.shell().contains("dracut --force")).cloned().collect() };
    let (v, _) = openmamba_plan();
    let mut other = v.clone();
    super::set_at(&mut other, &["os", "id"], Value::from("fedora"));
    super::set_at(&mut other, &["os", "version_id"], Value::from("44"));
    let (_, b) = plan_of(other);
    let d = boot(&b);
    assert_eq!(d.len(), 1, "{:?}", b.problems);
    assert_eq!(d[0].argv, ["chroot", "/mnt/bko-target", "sh", "-c", DRACUT_EACH_KERNEL_TAB]);
    assert!(!b.notes.iter().any(|n| n.contains("/crypto_keyfile.bin")), "{:?}", b.notes);
    let mut plain = v;
    super::set_at(&mut plain, &["storage", "crypttab"], Value::Arr(Vec::new()));
    let (_, b) = plan_of(plain);
    let d = boot(&b);
    assert_eq!(d.len(), 1, "{:?}", b.problems);
    assert_eq!(d[0].argv, ["chroot", "/mnt/bko-target", "sh", "-c", OPENMAMBA_DRACUT_EACH_KERNEL]);
    assert!(!d[0].warns);
}

/// The steps that add a keyslot of `/crypto_keyfile.bin`, in any stage of
/// the plan B, and the plan's notes on it.
fn key_file_slots(b: &Built) -> (Vec<String>, Vec<&String>) {
    let adds = [Stage::Assemble, Stage::Boot]
        .iter()
        .flat_map(|st| b.stage(*st).iter())
        .map(Cmd::shell)
        .filter(|c| c.contains("luksAddKey"))
        .collect();
    (adds, b.notes.iter().filter(|n| n.contains("/crypto_keyfile.bin")).collect())
}

/// With `--key-file` (`HoltTest`'s and `BackShot1`'s way): luksFormat makes
/// slot 0 of the given passphrase, nothing is asked, and the boot stage
/// adds the restored `/crypto_keyfile.bin` beside it, slot 1, as the
/// source's slots were; no temporary key made.
#[test]
fn openmamba_key_file_slot_with_key_file() {
    let (v, _) = openmamba_plan();
    let m = mapper();
    let (_, b) = plan_with(v, &[("nvme0n1", "nvme1n1")], &["--key-file", &format!("{m}=/root/disk-passphrase")]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let (asm, bt) = (plan_text_of(b.stage(Stage::Assemble)), plan_text_of(b.stage(Stage::Boot)));
    assert!(asm.contains(&format!(" --uuid={LUKS} --key-file=/root/disk-passphrase /dev/nvme1n1p2\n")), "{asm}");
    let tmp = format!("{RUN_DIR}/keys/{m}");
    assert!(!asm.contains("luksAddKey") && !asm.contains(&format!("of={tmp} ")), "{asm}{bt}");
    assert!(bt.contains(&format!("# {m}: the restored key file /crypto_keyfile.bin (dracut's install_items, which carries it into the initramfs), a keyslot beside --key-file's, unless it opens /dev/nvme1n1p2 already")), "{bt}");
    assert!(bt.contains("cryptsetup luksAddKey --key-file=/root/disk-passphrase --key-slot=1 --pbkdf-force-iterations=1000000 /dev/nvme1n1p2 \"$k\""), "{bt}");
    assert_eq!(key_file_slots(&b).0.len(), 1, "{bt}");
}

/// No keyslot of `/crypto_keyfile.bin` without the evidence: the key file
/// didn't open the container when the dump tried it, the dump didn't try
/// (no `opens`: made before the field, or without root), or there was no
/// key file (no `opens` either); each gets a note and the passphrase
/// alone, whatever the header's keyslot count (2 in each).  Nor where it isn't dracut's
/// (mkinitcpio, initramfs-tools: no `encrypt_key`, no hook key, no note);
/// a dump with no `dracut_key` (an older one) gets no keyslot either, and
/// a note (`openmamba_key_file_unrecorded_note`).
#[test]
fn openmamba_key_file_slot_only_on_evidence() {
    let m = mapper();
    let t = openmamba();
    let note = |b: &Built| -> String {
        let (adds, notes) = key_file_slots(b);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert!(adds.is_empty(), "{adds:?}");
        assert_eq!(notes.len(), 1, "{:?}", b.notes);
        let asm = plan_text_of(b.stage(Stage::Assemble));
        assert!(!asm.contains(&format!("of={RUN_DIR}/keys/{m} ")) && !asm.contains(" --key-file="), "{asm}");
        notes[0].clone()
    };
    // The key file didn't open it.
    let mut r = openmamba_runner(&t);
    let key = test_key("/dev/nvme0n1p2");
    r.answers.remove(&key).unwrap();
    let r = r.exits(&key, 2);
    let no = run(&t, true, r);
    assert_eq!(no.at(&["boot", "initramfs", "dracut_key", "opens"]).map(Value::compact), Some(format!(r#"{{"{LUKS}":false}}"#)));
    assert_eq!(u(no.at(&["storage", "disks", "0", "partitions", "1", "content"]).unwrap(), &["keyslots_active"]), 2);
    let (_, b) = plan_of(no);
    assert_eq!(note(&b), format!("{m}: dracut's install_items carries /crypto_keyfile.bin, but it didn't open the source's container when the dump tried it (cryptsetup open --test-passphrase), so the key file had no keyslot there: no keyslot of it is added"));
    // Not tried: a dump made without root has no `opens` (load refuses
    // such a dump anyway), nor one made before the field; the same dump
    // with the field taken out stands for them.
    let unpriv = run(&t, false, openmamba_runner(&t));
    let k = unpriv.at(&["boot", "initramfs", "dracut_key"]).unwrap();
    assert!(k.get("opens").is_none(), "{}", k.compact());
    let (mut untried, _) = openmamba_plan();
    if let Some(Value::Obj(x)) = untried.at_mut(&["boot", "initramfs", "dracut_key"]) {
        x.retain(|(k, _)| k != "opens");
    }
    let (_, b) = plan_of(without_key_files(&untried));
    assert_eq!(note(&b), format!("{m}: dracut's install_items carries /crypto_keyfile.bin, but the dump didn't try whether it opens the source's container (a dump made before it did, or without root or cryptsetup): no keyslot of it is added, as the source may have had none"));
    // No key file at the dump.
    let gone = openmamba();
    std::fs::remove_file(gone.p("/crypto_keyfile.bin")).unwrap();
    let v = run(&gone, true, openmamba_runner(&gone));
    assert_eq!(v.at(&["boot", "initramfs", "dracut_key", "present"]), Some(&Value::Bool(false)));
    let (_, b) = plan_of(v);
    assert_eq!(note(&b), format!("{m}: dracut's install_items names /crypto_keyfile.bin, but there was no such file when the dump was made: no keyslot of it is added"));
    // Not dracut's: nothing, no note.
    let (v, _) = openmamba_plan();
    let v = without_key_files(&v);
    for g in ["mkinitcpio", "initramfs-tools"] {
        let mut other = v.clone();
        super::set_at(&mut other, &["boot", "initramfs", "generator"], Value::from(g));
        let (_, b) = plan_of(other);
        assert!(b.problems.is_empty(), "{g}: {:?}", b.problems);
        assert_eq!(key_file_slots(&b), (Vec::new(), Vec::new()), "{g}");
    }
    // No field: no keyslot, and the note on the source's two keyslots.
    let (_, b) = plan_of(without_dracut_key(v));
    assert_eq!(note(&b), unrecorded_note());
}

/// The dump V without `boot.initramfs.dracut_key` (nor the key files'
/// record), as a build before the fields made it.
fn without_dracut_key(v: Value) -> Value {
    let mut v = without_key_files(&v);
    if let Some(Value::Obj(x)) = v.at_mut(&["boot", "initramfs"]) {
        x.retain(|(k, _)| k != "dracut_key");
    }
    assert!(v.at(&["boot", "initramfs", "dracut_key"]).is_none());
    v
}

/// `Builder::dracut_key_unrecorded_note`'s words for the root's container.
fn unrecorded_note() -> String {
    format!(
        "{}: the source's LUKS header had 2 keyslots, and the dump recorded no key file for them (no boot.initramfs.dracut_key: a dump from an older bko-holt, or none found in dracut's install_items), so load makes only the new passphrase's: a key file the source opened it with, such as the installer's /crypto_keyfile.bin, opens nothing until its keyslot is added again (on the restored system: cryptsetup luksAddKey /dev/disk/by-uuid/{LUKS} /crypto_keyfile.bin)",
        mapper()
    )
}

/// `Builder::lost_keyslot_notes`'s words for the container opened as DM, its
/// LUKS1 header's UUID UUID: two keyslots, the new passphrase's alone back.
fn lost_note(dm: &str, uuid: &str) -> String {
    format!(
        "{dm}: the source's LUKS header had 2 keyslots a passphrase or key file opens, and only 1 comes back (the new passphrase): any other passphrase or key file that opened it on the source won't open it on the restored system until you add it there again (cryptsetup luksAddKey /dev/disk/by-uuid/{uuid}). A keyslot that doesn't come back may also have held the same passphrase as another: the dump can't tell"
    )
}

/// A dump without `dracut_key` (an older build's, or one whose dump found
/// no key file in `install_items`): no keyslot of the key file, the
/// passphrase's alone, and a note that the source's header had two, on
/// openmamba (`dracut_key_restored`'s set; its other member, `MocaccinoOS`,
/// is os/mocaccino's, and load refuses it on this branch).  Not that note
/// under another ID, where the header had one keyslot, where crypttab
/// names a key file, or for a container not under / (a second container
/// beside the root's, its header with two keyslots too): there, and under
/// the other ID, the count's (`lost_keyslot_notes`) where one is lost.
#[test]
fn openmamba_key_file_unrecorded_note() {
    let (v, _) = openmamba_plan();
    let old = without_dracut_key(v);
    let plan = |v: Value| {
        let (_, b) = plan_of(v);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let asm = plan_text_of(b.stage(Stage::Assemble));
        assert!(!asm.contains("luksAddKey") && !asm.contains(" --key-file="), "{asm}");
        assert!(key_file_slots(&b).0.is_empty(), "{asm}");
        b
    };
    let notes = |b: &Built| -> Vec<String> { b.notes.iter().filter(|n| n.contains("keyslot")).cloned().collect() };
    assert_eq!(notes(&plan(old.clone())), [unrecorded_note()]);
    let mut fedora = old.clone();
    super::set_at(&mut fedora, &["os", "id"], Value::from("fedora"));
    super::set_at(&mut fedora, &["os", "version_id"], Value::from("44"));
    assert_eq!(notes(&plan(fedora)), [lost_note(&mapper(), LUKS)]);
    let mut one = old.clone();
    *one.at_mut(&["storage", "disks", "0", "partitions", "1", "content", "keyslots_active"]).unwrap() = Value::from(1u64);
    assert_eq!(notes(&plan(one)), Vec::<String>::new());
    // crypttab's key file: crypttab's keyslot (`restored_key_files`), no note.
    let mut tab = old.clone();
    *tab.at_mut(&["storage", "crypttab", "0", "key_file"]).unwrap() = Value::from("/crypto_keyfile.bin");
    let (_, b) = plan_of(tab);
    assert!(!b.notes.iter().any(|n| n.contains("dracut_key")), "{:?}", b.notes);
    // Not for a container not under /: the root's own note only; the other's
    // is the count's.
    let t = openmamba();
    let dm = second_container(&t);
    let (v, b) = plan_to(without_dracut_key(run(&t, true, openmamba_runner(&t))), &[("nvme0n1", "nvme1n1"), ("sda", "sdb")]);
    let sda = arr(&v, &["storage", "disks"]).iter().find(|x| s(x, &["name"]) == "sda").unwrap().clone();
    assert_eq!(u(&sda, &["partitions", "0", "content", "keyslots_active"]), 2);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(notes(&b), [unrecorded_note(), lost_note(&dm, DATA)]);
    assert!(key_file_slots(&b).0.is_empty());
}

/// The keyslot is openmamba's (and `MocaccinoOS`'s) alone, by os.id
/// (`Builder::dracut_key_restored`): the same dump, its `dracut_key`
/// and `opens` the same, under another ID gets no keyslot and no note of the
/// key file, the plan it had before the field: the whole plan (every stage's steps,
/// the open stage's, the notes, problems and keys) the same as for that
/// dump without `dracut_key`.
#[test]
fn openmamba_key_file_slot_only_for_openmamba() {
    let (v, b) = openmamba_plan();
    assert_eq!(key_file_slots(&b).0.len(), 2);
    // (By the key files' own record, `content.key_files`, any system gets
    // it back: taken out.)
    let mut other = without_key_files(&v);
    super::set_at(&mut other, &["os", "id"], Value::from("fedora"));
    super::set_at(&mut other, &["os", "version_id"], Value::from("44"));
    assert!(other.at(&["boot", "initramfs", "dracut_key", "opens"]).is_some());
    let (_, b) = plan_of(other.clone());
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(key_file_slots(&b), (Vec::new(), Vec::new()));
    let asm = plan_text_of(b.stage(Stage::Assemble));
    assert!(!asm.contains(&format!("of={RUN_DIR}/keys/{} ", mapper())) && !asm.contains(" --key-file="), "{asm}");
    let (_, a) = plan_of(without_dracut_key(other));
    assert_eq!(super::plan_text(&a), super::plan_text(&b));
    assert_eq!((&a.stages, &a.open, &a.keys), (&b.stages, &b.open, &b.keys));
    assert_eq!((&a.notes, &a.problems, &a.codes, &a.note_codes), (&b.notes, &b.problems, &b.codes, &b.note_codes));
}

/// A second LUKS1 container beside the root's, on another disk (sda1,
/// mapped `luks-DATA`, ext4 at /data, crypttab with no key file), whose
/// header also had two keyslots (a second passphrase of the user's), and
/// no `rd.luks.uuid=` names it: openmamba's installer's key file isn't
/// its (the dump doesn't try it there), so only the root's container gets
/// the key file's keyslot back.
#[test]
fn openmamba_key_file_slot_only_for_the_root() {
    let t = openmamba();
    let dm = second_container(&t);
    // (A fake runner can't tell the two headers' private copies apart, so
    // the dump is made to have no record of the key files.)
    let (v, b) = plan_to(without_key_files(&run(&t, true, openmamba_runner(&t))), &[("nvme0n1", "nvme1n1"), ("sda", "sdb")]);
    // Both containers read back, each with two keyslots, neither with a
    // crypttab key file; both made again, each asking for a passphrase.
    let c = |d: &str| {
        arr(&v, &["storage", "disks"])
            .iter()
            .find(|x| s(x, &["name"]) == d)
            .map(|x| arr(x, &["partitions"]).last().unwrap().get("content").unwrap().clone())
            .unwrap()
    };
    assert_eq!((s(&c("sda"), &["uuid"]), u(&c("sda"), &["keyslots_active"])), (DATA, 2));
    assert_eq!((s(&c("nvme0n1"), &["uuid"]), u(&c("nvme0n1"), &["keyslots_active"])), (LUKS, 2));
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let mut keys: Vec<(String, &str)> = b.keys.iter().map(|k| (k.names[0].clone(), k.unlock)).collect();
    keys.sort();
    let mut want = vec![(mapper(), "passphrase"), (dm.clone(), "passphrase")];
    want.sort();
    assert_eq!(keys, want);
    assert_eq!(v.at(&["boot", "initramfs", "dracut_key", "opens"]).map(Value::compact), Some(format!(r#"{{"{LUKS}":true}}"#)));
    // The key file's keyslot: the root's container's (nvme1n1p2), once in
    // each of its two steps; none for luks-DATA (sdb1), whose one note is
    // that its second passphrase's doesn't come back.
    let (adds, notes) = key_file_slots(&b);
    assert_eq!(adds.len(), 2, "{adds:?}");
    assert!(adds.iter().all(|c| c.contains("/dev/nvme1n1p2") && !c.contains("sdb")), "{adds:?}");
    assert!(notes.is_empty(), "{:?}", b.notes);
    let of_data: Vec<&String> = b.notes.iter().filter(|n| n.contains(&dm) || n.contains(DATA)).collect();
    assert_eq!(of_data, [&lost_note(&dm, DATA)]);
}

/// The second container's LUKS UUID and its partition's (`second_container`).
const DATA: &str = "3a3bdada-1c2d-4e3f-8a9b-0c1d2e3f4a5b";
const DATA_PARTUUID: &str = "3a3ba0ba-0000-4000-8000-0000000000d1";

/// `openmamba_key_file_slot_only_for_the_root`'s second container, added
/// to T: a LUKS1 container on sda1 (two keyslots, mapped `luks-DATA`),
/// ext4 at /data, crypttab with no key file, no `rd.luks.uuid=` naming it.
/// Its dm name.
fn second_container(t: &Tree) -> String {
    let dm = format!("luks-{DATA}");
    let mut img = vec![0u8; 32 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "3a3ba0ba-0000-4000-8000-00000000da7a",
            parts: vec![(LINUX, DATA_PARTUUID, 2048, 65502, 0, "data")],
        },
    );
    put(&mut img, 2048, &luks1_header(DATA));
    let read = |p: &str| std::fs::read_to_string(t.p(p)).unwrap();
    let mi = read("/proc/self/mountinfo") + &format!("42 26 253:1 / /data rw,relatime shared:11 - ext4 /dev/mapper/{dm} rw\n");
    let tab = read("/etc/crypttab") + &format!("{dm} UUID={DATA} none luks\n");
    let fstab = read("/etc/fstab") + &format!("/dev/mapper/{dm} /data ext4 defaults 0 2\n");
    t.disk("sda", "8:0", &img, 512)
        .partition("sda", "sda1", "8:1", 1, 2048, 63455, &img)
        .file("/sys/block/sda/device/model", "QEMU HARDDISK\n")
        .file("/sys/block/sda/queue/rotational", "0\n")
        .file("/sys/block/sda/sda1/holders/dm-1", "")
        .disk("dm-1", "253:1", &crate::probe::ext::sample::image(0x4, 0x2 | 0x40, 0x1, "data"), 512)
        .file("/sys/block/dm-1/dm/name", format!("{dm}\n"))
        .file("/sys/block/dm-1/dm/uuid", format!("CRYPT-LUKS1-{}-{dm}\n", DATA.replace('-', "")))
        .file("/sys/block/dm-1/slaves/sda1", "")
        .symlink(&format!("/dev/mapper/{dm}"), "../dm-1")
        .symlink(&format!("/dev/disk/by-partuuid/{DATA_PARTUUID}"), "../../sda1")
        .file("/proc/self/mountinfo", mi)
        .file("/etc/crypttab", tab)
        .file("/etc/fstab", fstab);
    dm
}
