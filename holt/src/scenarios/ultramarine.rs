//! Ultramarine Linux 45, KDE Plasma edition (docs/design/ultramarine.md):
//! what its installer leaves for "Use entire disk" with "Encrypt", in small.
//! GPT: the ESP (vfat at /boot/efi), /boot (ext4), then one LUKS2 partition
//! opened as `luks-<UUID>`, with Anaconda's persistent `allow-discards`,
//! holding the btrfs `ultramarine` with the subvolumes `root` (/) and `home`
//! (/home), `compress=zstd:1`; swap on zram only.  shim and GRUB in
//! EFI/fedora (Fedora's packages) with the NVRAM entry "Ultramarine",
//! grub2-mkconfig with BLS entries, dracut, SELinux enforcing.  The values
//! are those of `BackShot1`'s dump on g3 (run
//! ultramarine-45-20261214-183514), the UUIDs made up.  Also the same machine
//! with Fedora 45's os-release (the same plan), and the system after
//! `BackShot1`'s bs1-adopt: crypttab with the backup drive's key, and NVRAM
//! as g3's firmware kept it.

use super::{arr, efi_load_option, plan_text, put, run_tz, s, unflag_exe};
use crate::json::Value;
use crate::load::commands::{Built, Cmd, DRACUT_EACH_KERNEL_TAB};
use crate::load::layout::Layout;
use crate::load::{RUN_DIR, Stage, shell_quote};
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{btrfs, ext, fat, luks, misc};
use crate::sys::{FakeRunner, Sys};
use crate::testutil::Tree;

const MIB: usize = 1 << 20;
const LINUX: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
const KV: &str = "7.3.6-300.fc45.x86_64";
const MACHINE_ID: &str = "45cd0000000040008000000000000a45";
const ESP_PART: &str = "45cd0000-0000-4000-8000-000000000001";
const LUKS: &str = "45cd0000-0001-4000-8000-0000000000a1";
const BOOT_EXT4: &str = "45cd0000-b007-4000-8000-0000000000b1";
const ROOT_BTRFS: &str = "45cd0000-b007-4000-8000-0000000000b2";
/// The ESP's, /boot's and the LUKS partition's (start, sectors).
const PARTS: [(u64, u64); 3] = [(2048, 71680), (73728, 131_072), (204_800, 57_311)];

/// Ultramarine 45's /etc/os-release: ID, `VERSION_ID`, the codename and
/// `PRETTY_NAME` as the dump on g3 has them, NAME and VERSION as its BLS
/// entries' titles.
const OS_RELEASE: &str = "NAME=\"Ultramarine\"\nVERSION=\"45 (Cyberdyne)\"\nID=ultramarine\nID_LIKE=fedora\nVERSION_ID=45\nVERSION_CODENAME=\"cyberdyne\"\nPLATFORM_ID=\"platform:f45\"\nPRETTY_NAME=\"Ultramarine 45\"\n";
/// Fedora 45 KDE's, for the same machine.
const FEDORA45: &str = "NAME=\"Fedora Linux\"\nVERSION=\"45 (KDE Plasma Desktop Edition)\"\nRELEASE_TYPE=stable\nID=fedora\nVERSION_ID=45\nVERSION_CODENAME=\"\"\nPLATFORM_ID=\"platform:f45\"\nPRETTY_NAME=\"Fedora Linux 45 (KDE Plasma Desktop Edition)\"\nVARIANT=\"KDE Plasma Desktop Edition\"\nVARIANT_ID=kde\n";

/// A UUID's 16 bytes in the order ext4 and btrfs write them.
fn uuid_bytes(u: &str) -> Vec<u8> {
    let h = u.replace('-', "");
    (0..16)
        .map(|i| u8::from_str_radix(&h[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

/// /boot: `mke2fs -t ext4` with Fedora 45's mke2fs.conf, mounted (the
/// features of g3's, `needs_recovery` and `orphan_present` among them).
fn boot_ext4() -> Vec<u8> {
    let mut img = ext::sample::image(
        0x4 | 0x8 | 0x10 | 0x20 | 0x1000,
        0x2 | 0x4 | 0x40 | 0x80 | 0x200 | 0x2000,
        0x1 | 0x2 | 0x8 | 0x20 | 0x40 | 0x400 | 0x10000,
        "",
    );
    img[1024 + 104..1024 + 120].copy_from_slice(&uuid_bytes(BOOT_EXT4));
    img
}

/// The btrfs `ultramarine`: btrfs-progs 7.1's defaults (the free space tree
/// and the block group tree), and zstd, which compress=zstd:1 sets.
fn root_btrfs() -> Vec<u8> {
    let mut img = btrfs::sample::image("ultramarine", 0x1 | 0x10 | 0x20 | 0x40 | 0x100 | 0x200);
    img[0x10020..0x10030].copy_from_slice(&uuid_bytes(ROOT_BTRFS));
    img[0x100b4..0x100bc].copy_from_slice(&0xbu64.to_le_bytes());
    img
}

/// The LUKS2 header as Anaconda's blivet made it on g3: `luks::sample::luks2`
/// (one argon2id keyslot, the persistent allow-discards) with 512-byte
/// sectors, g3's memory cost and no token, in both header copies.
fn luks2() -> Vec<u8> {
    let mut img = luks::sample::luks2(LUKS, "");
    for off in [4096usize, 16384 + 4096] {
        let area = &mut img[off..off + 12288];
        let end = area.iter().position(|&b| b == 0).unwrap();
        let mut json = String::from_utf8(area[..end].to_vec()).unwrap();
        for (from, to) in [
            (
                r#""tokens":{"0":{"type":"systemd-tpm2","keyslots":["0"]}}"#,
                r#""tokens":{}"#,
            ),
            (r#""sector_size":4096"#, r#""sector_size":512"#),
            (r#""memory":1048576"#, r#""memory":923040"#),
        ] {
            assert!(json.contains(from), "{from}: {json}");
            json = json.replace(from, to);
        }
        area.fill(0);
        area[..json.len()].copy_from_slice(json.as_bytes());
    }
    luks::sample::seal(&mut img);
    img
}

fn var(n: &str) -> String {
    format!("/sys/firmware/efi/efivars/{n}-{}", crate::efi::GLOBAL)
}

/// The installed system, as its first boots saw it.
fn ultramarine() -> (Tree, FakeRunner) {
    let t = Tree::new("scn-ultramarine");
    let mut img = vec![0u8; 128 * MIB];
    let part = |i: usize, ty, uuid, name| {
        let (start, n) = PARTS[i];
        (ty, uuid, start, start + n - 1, 0, name)
    };
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "45cd0000-0000-4000-8000-00000000d15c",
            parts: vec![
                part(0, ESP, ESP_PART, "EFI System Partition"),
                part(1, LINUX, "45cd0000-0000-4000-8000-000000000002", ""),
                part(2, LINUX, "45cd0000-0000-4000-8000-000000000003", ""),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(71680, 0x45cd_0001, ""));
    put(&mut img, 73728, &boot_ext4());
    put(&mut img, 204_800, &luks2());
    t.disk("vda", "254:0", &img, 512);
    for (i, (start, n)) in PARTS.iter().enumerate() {
        let i = i + 1;
        let (name, devno) = (format!("vda{i}"), format!("254:{i}"));
        t.partition("vda", &name, &devno, i as u32, *start, *n, &img);
    }
    // The opened container, and zram-generator's swap.
    let dm = format!("luks-{LUKS}");
    t.disk("dm-0", "252:0", &root_btrfs(), 512)
        .file("/sys/block/dm-0/dm/name", format!("{dm}\n"))
        .file(
            "/sys/block/dm-0/dm/uuid",
            format!("CRYPT-LUKS2-{}-{dm}\n", LUKS.replace('-', "")),
        )
        .file("/sys/block/dm-0/slaves/vda3", "")
        .file("/sys/block/vda/vda3/holders/dm-0", "")
        .symlink(&format!("/dev/mapper/{dm}"), "../dm-0")
        .symlink(&format!("/dev/disk/by-partuuid/{ESP_PART}"), "../../vda1")
        .disk("zram0", "251:0", &misc::sample::swap(16, "zram0"), 4096)
        .file(
            "/proc/swaps",
            "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/dev/zram0                              partition\t64\t\t0\t\t100\n",
        );
    for p in ["data/single", "metadata/dup", "system/dup"] {
        t.dir(&format!("/sys/fs/btrfs/{ROOT_BTRFS}/allocation/{p}"));
    }
    let sup = "rw,seclabel,compress=zstd:1,ssd,discard=async,space_cache=v2";
    let mountinfo = format!(
        "26 1 0:39 /root / rw,relatime shared:1 - btrfs /dev/mapper/{dm} {sup},subvolid=256,subvol=/root\n\
         27 26 0:39 /home /home rw,relatime shared:2 - btrfs /dev/mapper/{dm} {sup},subvolid=257,subvol=/home\n\
         28 26 254:2 / /boot rw,relatime shared:3 - ext4 /dev/vda2 rw,seclabel\n\
         29 28 254:1 / /boot/efi rw,relatime shared:4 - vfat /dev/vda1 rw,fmask=0077,dmask=0077,codepage=437,iocharset=ascii,shortname=winnt,errors=remount-ro\n\
         40 26 0:5 / /dev rw - devtmpfs devtmpfs rw\n"
    );
    // libmount's form: a blank line first, one space between the fields.
    let fstab = format!(
        "\nUUID={ROOT_BTRFS} / btrfs subvol=root,compress=zstd:1,x-systemd.device-timeout=0 0 0\n\
         UUID={BOOT_EXT4} /boot ext4 defaults 1 2\n\
         UUID=45CD-0001 /boot/efi vfat umask=0077,shortname=winnt 0 2\n\
         UUID={ROOT_BTRFS} /home btrfs subvol=home,compress=zstd:1,x-systemd.device-timeout=0 0 0\n"
    );
    let words = format!("rd.luks.uuid=luks-{LUKS} rhgb quiet");
    let opts = format!("root=UUID={ROOT_BTRFS} ro rootflags=subvol=root {words}");
    let rescue = format!("0-rescue-{MACHINE_ID}");
    for (k, initrd) in [
        (KV, format!("/initramfs-{KV}.img $tuned_initrd")),
        (rescue.as_str(), format!("/initramfs-{rescue}.img")),
    ] {
        // kernel-install names the rescue entry MACHINE_ID-0-rescue.
        let conf = if k == KV { KV } else { "0-rescue" };
        t.file(
            &format!("/boot/loader/entries/{MACHINE_ID}-{conf}.conf"),
            format!("title Ultramarine ({k}) 45 (Cyberdyne)\nversion {k}\nlinux /vmlinuz-{k}\ninitrd {initrd}\noptions {opts}\ngrub_users $grub_users\ngrub_arg --unrestricted\ngrub_class ultramarine\n"),
        )
        .file(&format!("/boot/vmlinuz-{k}"), vec![b'k'; 20])
        .file(&format!("/boot/initramfs-{k}.img"), vec![b'i'; 21]);
    }
    let (shim, shim32) = (vec![1u8; 300], vec![5u8; 250]);
    t.file("/etc/os-release", OS_RELEASE)
        .file("/etc/machine-id", format!("{MACHINE_ID}\n"))
        .symlink("/lib", "usr/lib")
        .file("/etc/fstab", fstab)
        .file(
            "/etc/crypttab",
            format!("luks-{LUKS} UUID={LUKS} none discard,x-initrd.attach\n"),
        )
        .file("/proc/self/mountinfo", mountinfo)
        .file("/etc/selinux/config", "SELINUX=enforcing\nSELINUXTYPE=targeted\n")
        .file("/etc/kernel/cmdline", format!("{opts}\n"))
        .file("/etc/default/grub", format!("GRUB_TIMEOUT=5\nGRUB_DISTRIBUTOR=\"$(sed 's, release .*$,,g' /etc/system-release)\"\nGRUB_DEFAULT=saved\nGRUB_DISABLE_SUBMENU=true\nGRUB_TERMINAL_OUTPUT=\"console\"\nGRUB_CMDLINE_LINUX=\"{words}\"\nGRUB_DISABLE_RECOVERY=\"true\"\nGRUB_ENABLE_BLSCFG=true\n"))
        .file("/boot/grub2/grub.cfg", format!("set pager=1\ninsmod part_gpt\ninsmod ext2\nsearch --no-floppy --fs-uuid --set=root {BOOT_EXT4}\ninsmod blscfg\nblscfg\nmenuentry 'UEFI Firmware Settings' $menuentry_id_option 'uefi-firmware' {{\n\tfwsetup\n}}\n"))
        .file(
            "/boot/grub2/grubenv",
            format!("# GRUB Environment Block\nsaved_entry={MACHINE_ID}-{KV}\nmenu_auto_hide=1\nboot_success=0\nboot_indeterminate=0\n{}", "#".repeat(850)),
        )
        .file(&format!("/boot/config-{KV}"), "")
        .file(&format!("/boot/System.map-{KV}"), "")
        .file(&format!("/boot/.vmlinuz-{KV}.hmac"), "")
        .dir(&format!("/usr/lib/modules/{KV}/kernel"))
        .file("/proc/sys/kernel/osrelease", format!("{KV}\n"))
        .file("/proc/sys/kernel/hostname", "umtest\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=(hd0,gpt2)/vmlinuz-{KV} {opts}\n"))
        .dir("/usr/lib/sysimage/rpm")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(
            &var("Boot0001"),
            efi_load_option("Ultramarine", 1, 2048, 71680, ESP_PART, "\\EFI\\fedora\\shimx64.efi"),
        )
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 1, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0])
        // Fedora's shim and GRUB, the 32-bit ones too.
        .file("/boot/efi/EFI/fedora/shimx64.efi", &shim)
        .file("/boot/efi/EFI/fedora/shim.efi", &shim)
        .file("/boot/efi/EFI/fedora/shimia32.efi", &shim32)
        .file("/boot/efi/EFI/fedora/grubx64.efi", vec![2u8; 400])
        .file("/boot/efi/EFI/fedora/grubia32.efi", vec![6u8; 350])
        .file("/boot/efi/EFI/fedora/mmx64.efi", vec![3u8; 200])
        .file("/boot/efi/EFI/fedora/BOOTX64.CSV", "shimx64.efi,Fedora,,This is the boot entry for Fedora\n")
        .file(
            "/boot/efi/EFI/fedora/grub.cfg",
            format!("search --no-floppy --root-dev-only --fs-uuid --set=dev {BOOT_EXT4}\nset prefix=($dev)/grub2\nexport $prefix\nconfigfile $prefix/grub.cfg\n"),
        )
        .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", &shim)
        .file("/boot/efi/EFI/BOOT/BOOTIA32.EFI", &shim32)
        .file("/boot/efi/EFI/BOOT/fbx64.efi", vec![4u8; 100]);
    let rpms: String = [
        ("grub2-common", "2.12-83.fc45", "noarch"),
        ("grub2-tools", "2.12-83.fc45", "x86_64"),
        ("grub2-pc", "2.12-83.fc45", "x86_64"),
        ("grub2-efi-x64", "2.12-83.fc45", "x86_64"),
        ("shim-x64", "16.1-7", "x86_64"),
        ("efibootmgr", "18-13.fc45", "x86_64"),
        ("os-prober", "1.81-13.fc45", "x86_64"),
        ("dracut", "111-5.fc45", "x86_64"),
        ("cryptsetup", "2.8.9-1.fc45", "x86_64"),
        ("lvm2", "2.03.43-2.fc45", "x86_64"),
        ("btrfs-progs", "7.1-1.fc45", "x86_64"),
        ("e2fsprogs", "1.47.4-2.fc45", "x86_64"),
        ("dosfstools", "4.2-19.fc45", "x86_64"),
        ("kernel-core", "7.3.6-300.fc45", "x86_64"),
        ("selinux-policy-targeted", "45.27-1.fc45", "noarch"),
    ]
    .iter()
    .map(|(n, v, a)| format!("{n}\t{v}\t{a}\n"))
    .collect();
    let mut runner = FakeRunner::default()
        .with(
            "rpm -qa --qf %{NAME}\t%{VERSION}-%{RELEASE}\t%{ARCH}\n",
            &rpms,
        )
        .with("btrfs subvolume list -a -p -u -q /", "ID 256 gen 28 parent 5 top level 5 parent_uuid - uuid 45cd0000-5ab0-4000-8000-000000000256 path <FS_TREE>/root\nID 257 gen 15 parent 5 top level 5 parent_uuid - uuid 45cd0000-5ab0-4000-8000-000000000257 path <FS_TREE>/home\n")
        .with("btrfs subvolume get-default /", "ID 5 (FS_TREE)\n")
        .with("btrfs subvolume list -a -r /", "");
    for p in ["/", "/home"] {
        runner = runner
            .with(&format!("btrfs property get -t s {p}"), "ro=false\n")
            .with(&format!("btrfs property get -t i {p}"), "");
    }
    (t, runner)
}

/// T's dump under a kernel whose `sys_tz` is UTC, as g3's was.
fn dump(t: &Tree, runner: FakeRunner) -> Value {
    run_tz(t, true, runner, Some(0))
}

/// V's plan with the source disk vda going to vdb, and ARGS after LAYOUT.
fn plan(v: &Value, args: &[&str]) -> Built {
    use crate::load::{Parsed, commands, target::Mapping};
    let l = Layout::from_json(v.clone()).unwrap();
    let args: Vec<String> = [&["l.json"], args]
        .concat()
        .iter()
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

/// What `bko-holt load l.json --map vda=vdb` prints for V on a rescue system
/// with a blank 1 GiB vdb.
fn printed(v: &Value) -> String {
    use crate::load::Parsed;
    let t = Tree::new("scn-ultramarine-rescue");
    t.disk("vdb", "253:16", &[], 512)
        .file("/sys/block/vdb/size", "2097152\n")
        .file("/proc/self/mountinfo", "")
        .file("/proc/swaps", "Filename\tType\tSize\tUsed\tPriority\n");
    let args: Vec<String> = ["l.json", "--map", "vda=vdb"].map(String::from).into();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
        unreachable!()
    };
    let sys = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
    crate::load::plan::run(&Layout::from_json(v.clone()).unwrap(), &o, &sys).1
}

fn stage(b: &Built, st: Stage) -> String {
    b.stage(st).iter().map(Cmd::shell).collect()
}

/// The dump's side, whatever the os-release: no warning; the three
/// partitions; LUKS2 with its flag, holding the btrfs with both subvolumes;
/// crypttab's line; GRUB through shim from `BootCurrent`; dracut; the BLS
/// entries' kernels; zram's swap apart from the disks.
fn check_dump(v: &Value) {
    assert!(arr(v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    let parts: Vec<(&str, &str, &str, &str)> = arr(v, &["storage", "disks", "0", "partitions"])
        .iter()
        .map(|p| {
            (
                s(p, &["name"]),
                s(p, &["type"]),
                s(p, &["partlabel"]),
                s(p, &["content", "type"]),
            )
        })
        .collect();
    assert_eq!(
        parts,
        [
            ("vda1", ESP, "EFI System Partition", "vfat"),
            ("vda2", LINUX, "", "ext4"),
            ("vda3", LINUX, "", "crypto_LUKS")
        ]
    );
    let c = v
        .at(&["storage", "disks", "0", "partitions", "2", "content"])
        .unwrap();
    assert_eq!((s(c, &["version"]), s(c, &["uuid"])), ("2", LUKS));
    assert_eq!(
        c.get("config_flags"),
        Some(&Value::from(vec!["allow-discards"]))
    );
    let dm = v.at(&["storage", "dm_devices", "0"]).unwrap();
    assert_eq!(
        (
            s(dm, &["dm", "luks_uuid"]),
            s(dm, &["content", "type"]),
            s(dm, &["content", "label"])
        ),
        (LUKS, "btrfs", "ultramarine")
    );
    let subs: Vec<&str> = arr(v, &["storage", "btrfs", "0", "subvolumes"])
        .iter()
        .map(|x| s(x, &["path"]))
        .collect();
    assert_eq!(subs, ["<FS_TREE>/root", "<FS_TREE>/home"]);
    let tab = arr(v, &["storage", "crypttab"]);
    assert_eq!(tab.len(), 1);
    assert_eq!(
        (s(&tab[0], &["name"]), s(&tab[0], &["resolves_to"])),
        (format!("luks-{LUKS}").as_str(), "vda3")
    );
    assert_eq!(s(v, &["storage", "swaps", "0", "device"]), "zram0");
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(
        (s(l, &["name"]), s(l, &["firmware"]), l.get("via_shim")),
        ("grub", "uefi", Some(&Value::Bool(true)))
    );
    assert_eq!(
        (s(l, &["package"]), s(l, &["shim_package"])),
        ("grub2-efi-x64", "shim-x64")
    );
    assert_eq!(s(v, &["boot", "grub", "dir"]), "/boot/grub2");
    assert_eq!(s(v, &["boot", "initramfs", "generator"]), "dracut");
    let esp = v.at(&["boot", "esps", "0"]).unwrap();
    assert_eq!(
        (s(esp, &["device"]), s(esp, &["mounted_at"])),
        ("vda1", "/boot/efi")
    );
    let entries: Vec<(&str, &str)> = arr(v, &["boot", "systemd_boot", "entries"])
        .iter()
        .map(|e| (s(e, &["version"]), s(e, &["grub_class"])))
        .collect();
    let rescue = format!("0-rescue-{MACHINE_ID}");
    assert_eq!(
        entries,
        [(rescue.as_str(), "ultramarine"), (KV, "ultramarine")]
    );
}

/// The partition, assemble, format and mount stages of B: the system's own,
/// with KEY (load's --key-file= argument and a space, or nothing) on
/// cryptsetup's lines.
fn check_storage(b: &Built, key: &str) {
    let luks_dev = format!("/dev/mapper/luks-{LUKS}");
    // The partition table: sizes, types, PARTUUIDs and the ESP's name.
    let pt = stage(b, Stage::Partition);
    for (i, ty, name) in [
        (
            1,
            "C12A7328-F81F-11D2-BA4B-00A0C93EC93B",
            ", name=\"EFI System Partition\"",
        ),
        (2, "0FC63DAF-8483-4772-8E79-3D69D8477DE4", ""),
        (3, "0FC63DAF-8483-4772-8E79-3D69D8477DE4", ""),
    ] {
        let (start, n) = PARTS[i - 1];
        let want = format!(
            "/dev/vdb{i} : start={start}, size={n}, type={ty}, uuid=45CD0000-0000-4000-8000-00000000000{i}{name}"
        );
        assert!(pt.lines().any(|l| l == want), "{want}: {pt}");
    }
    assert!(
        pt.contains("label: gpt\nlabel-id: 45cd0000-0000-4000-8000-00000000d15c\n"),
        "{pt}"
    );

    // One LUKS2 container with the header's own figures, opened under
    // crypttab's name with its flag made persistent and read back.
    let asm = stage(b, Stage::Assemble);
    let f: Vec<&str> = asm
        .lines()
        .filter(|l| l.starts_with("cryptsetup luksFormat "))
        .collect();
    assert_eq!(f.len(), 1, "{asm}");
    assert!(f[0].ends_with(&format!(" {key}/dev/vdb3")), "{asm}");
    for a in [
        "--type=luks2",
        "--cipher=aes-xts-plain64",
        "--key-size=512",
        "--sector-size=512",
        "--offset=32768",
        "--pbkdf=argon2id",
        "--pbkdf-memory=923040",
        "--pbkdf-parallel=4",
        "--pbkdf-force-iterations=4",
        "--hash=sha256",
        "--luks2-metadata-size=16384",
        "--luks2-keyslots-size=16744448",
        &format!("--uuid={LUKS}"),
    ] {
        assert!(f[0].split(' ').any(|w| w == a), "{a}: {asm}");
    }
    assert!(
        asm.contains(&format!(
            "cryptsetup open {key}--persistent --allow-discards /dev/vdb3 luks-{LUKS}\n"
        )),
        "{asm}"
    );
    assert!(
        asm.contains("# check: /dev/vdb3's LUKS2 header has exactly the source's persistent flags (allow-discards)"),
        "{asm}"
    );
    assert!(
        !asm.contains("pvcreate") && !asm.contains("luksAddKey"),
        "{asm}"
    );

    // The ESP, /boot, and the btrfs with its label, features and profiles,
    // and its two subvolumes; no swap (zram's is the system's own to make).
    let fmt = stage(b, Stage::Format);
    assert!(
        fmt.lines()
            .any(|l| l.starts_with("mkfs.fat -F 32 -i 45CD0001 ") && l.ends_with(" /dev/vdb1")),
        "{fmt}"
    );
    assert!(
        fmt.lines().any(|l| l.starts_with("mke2fs -F -q -t ext4 -O none,has_journal,ext_attr,resize_inode,dir_index,orphan_file,filetype,extent,64bit,flex_bg,metadata_csum_seed,sparse_super,large_file,huge_file,dir_nlink,extra_isize,metadata_csum ")
            && l.contains(&format!(" -U {BOOT_EXT4} -b 4096 -I 256 "))
            && l.contains(" /dev/vdb2")),
        "{fmt}"
    );
    assert!(
        fmt.lines().any(|l| l.starts_with("mkfs.btrfs -f -O extref,skinny-metadata,no-holes,^raid56,^raid1c34,^zoned,^squota,free-space-tree,block-group-tree ")
            && l.contains(&format!(" -U {ROOT_BTRFS} -L ultramarine --csum crc32c -n 16384 -s 4096 -d single -m dup "))
            && l.ends_with(&format!(" {luks_dev}"))),
        "{fmt}"
    );
    let top = format!("{RUN_DIR}/btrfs/{ROOT_BTRFS}");
    assert!(
        fmt.contains(&format!(
            "mount -t btrfs -o subvolid=5 {luks_dev} {top}\nbtrfs subvolume create {top}/root\nbtrfs subvolume create {top}/home\n"
        )),
        "{fmt}"
    );
    assert!(
        !fmt.contains("mkswap") && !fmt.contains("set-default"),
        "{fmt}"
    );

    // Both subvolumes with fstab's compress option, so the restore writes
    // through it; the ESP with fstab's options and the source's time zone.
    let mnt = stage(b, Stage::Mount);
    let at: Vec<usize> = [
        format!("mount -t btrfs -o subvol=root,compress=zstd:1 {luks_dev} /mnt/bko-target\n"),
        "mount -t ext4 -o defaults /dev/vdb2 /mnt/bko-target/boot\n".into(),
        "mount -t vfat -o umask=0077,shortname=winnt,tz=UTC /dev/vdb1 /mnt/bko-target/boot/efi\n"
            .into(),
    ]
    .iter()
    .map(|w| mnt.find(w).unwrap_or_else(|| panic!("{w}: {mnt}")))
    .collect();
    assert!(at.is_sorted(), "{mnt}");
    assert!(
        mnt.contains(&format!(
            "mount -t btrfs -o subvol=home,compress=zstd:1 {luks_dev} /mnt/bko-target/home\n"
        )),
        "{mnt}"
    );
    assert!(!mnt.contains("zram") && !mnt.contains("swapon"), "{mnt}");
}

/// Ultramarine 45 read back and planned.  The boot stage is Fedora's:
/// dracut for each kernel with the restored crypttab, no grub2-install
/// (shim and the signed GRUB come back with the ESP), grub2-mkconfig (the
/// BLS entries are restored files), the NVRAM entry "Ultramarine" for
/// \EFI\fedora\shimx64.efi, then the SELinux labels of what it wrote.
#[test]
fn ultramarine45_guest() {
    let (t, runner) = ultramarine();
    let v = dump(&t, runner);
    assert_eq!(
        (
            s(&v, &["os", "id"]),
            s(&v, &["os", "version_id"]),
            s(&v, &["os", "pretty_name"])
        ),
        ("ultramarine", "45", "Ultramarine 45")
    );
    check_dump(&v);
    let opts: Vec<&str> = arr(&v, &["storage", "crypttab", "0", "options"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(opts, ["discard", "x-initrd.attach"]);

    let b = plan(&v, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    check_storage(&b, "");
    assert_eq!(b.notes.len(), 1, "{:?}", b.notes);
    assert!(
        b.notes[0].starts_with("UEFI GRUB 2 through shim (Fedora, Rocky, openSUSE)"),
        "{:?}",
        b.notes
    );

    let bt = stage(&b, Stage::Boot);
    let at: Vec<usize> = [
        "mount -o remount,atime,relatime /mnt/bko-target\n",
        &format!("chroot /mnt/bko-target sh -c {}\n", shell_quote(DRACUT_EACH_KERNEL_TAB)),
        "chroot /mnt/bko-target env LANG=C grub2-mkconfig -o /boot/grub2/grub.cfg\n",
        " efi-dedupe /dev/vdb 1 '\\EFI\\fedora\\shimx64.efi'\n",
        "efibootmgr --quiet --create --disk /dev/vdb --part 1 --label Ultramarine --loader '\\EFI\\fedora\\shimx64.efi'\n",
        "# SELinux labels for the files the boot stage wrote\n",
        "# SELinux labels for the mount points load made, which the mounts hide from the restore\n",
    ]
    .iter()
    .map(|w| bt.find(w).unwrap_or_else(|| panic!("{w}: {bt}")))
    .collect();
    assert!(at.is_sorted(), "{at:?}: {bt}");
    // Both by setfiles with the restored policy's contexts, in the chroot.
    for c in [
        "the files the boot stage wrote\n",
        "hide from the restore\n",
    ] {
        let after = bt.split_once(c).unwrap().1;
        let cmd = after.lines().next().unwrap();
        assert!(
            cmd.starts_with("chroot /mnt/bko-target sh -c ") && cmd.contains("setfiles "),
            "{cmd}"
        );
    }
    assert_eq!(bt.matches("efibootmgr --quiet --create").count(), 1, "{bt}");
    // A crypttab line dracut's image still lacks is said on the terminal.
    assert_eq!(super::dracut_warns(&b), [true]);
    // crypttab, the BLS entries and the kernel command line are the restored
    // files as they are: nothing writes them, or another system's loader.
    for no in [
        "grub2-install",
        "grub-install",
        "grub-mkconfig",
        "update-grub",
        "shim-install",
        "grubby",
        "kernel-install",
        "/boot/loader/entries",
        "luksAddKey",
        "--label Fedora",
        "/.autorelabel",
        "> /etc/crypttab",
        "/mnt/bko-target/etc/crypttab",
    ] {
        assert!(!bt.contains(no), "{no}: {bt}");
    }
}

/// The same machine with Fedora 45's os-release: the same dump but for its
/// `os`, the same commands and notes, and the same printed plan, word for
/// word, but for the system's name in its `# Source:` line.
#[test]
fn ultramarine45_plans_as_fedora45() {
    let (t, runner) = ultramarine();
    let v = dump(&t, runner);
    let (t, runner) = ultramarine();
    t.file("/etc/os-release", FEDORA45);
    // With `run_tz`'s redaction check, which passes (tried under the holt-warm
    // tag linux-og-um45), unless this test binary's path holds `ultramarine`
    // (such a tag): as Fedora the btrfs label is an owner's name, and the
    // plan names the binary.  The same binary in a directory of that name
    // failed it with that one name left in the plan.
    let f = if unflag_exe().contains("ultramarine") {
        let sys = Sys::new(t.root(), Box::new(runner), true).with_sys_tz(Some(0));
        let os = crate::osrel::read(&sys);
        crate::osrel::check_supported(os.as_ref()).unwrap();
        crate::report::build(&sys, os.as_ref(), s(&v, &["generated"]))
    } else {
        dump(&t, runner)
    };
    assert_eq!(
        (s(&f, &["os", "id"]), s(&f, &["os", "version_id"])),
        ("fedora", "45")
    );
    check_dump(&f);
    // Every top-level key but `os`.  (The mounts' space is the test
    // machine's own, and moves.)
    let same = |v: &Value| {
        let mut v = v.clone();
        v.put("os", Value::Null);
        let mounts = v.at_mut(&["storage", "mounts"]).unwrap();
        for m in mounts.as_array_mut().unwrap() {
            for k in ["size_bytes", "used_bytes", "available_bytes"] {
                m.put(k, Value::Null);
            }
        }
        v.pretty()
    };
    assert_eq!(same(&v), same(&f));
    let (b, fb) = (plan(&v, &[]), plan(&f, &[]));
    assert!(fb.problems.is_empty(), "{:?}", fb.problems);
    assert_eq!(plan_text(&b), plan_text(&fb));
    assert_eq!(b.notes, fb.notes);

    let (p, fp) = (printed(&v), printed(&f));
    assert!(p.contains("\n# ---- boot ----\n"), "{p}");
    assert_eq!(p.lines().count(), fp.lines().count());
    let differ: Vec<(&str, &str)> = p.lines().zip(fp.lines()).filter(|(a, b)| a != b).collect();
    assert_eq!(differ.len(), 1, "{differ:?}");
    let (a, b) = differ[0];
    assert!(
        a.starts_with("# Source: umtest, Ultramarine 45, UEFI boot with grub, "),
        "{a}"
    );
    assert_eq!(
        a.replace(
            "Ultramarine 45",
            "Fedora Linux 45 (KDE Plasma Desktop Edition)"
        ),
        b
    );
}

/// The system as `BackShot1` backed it up on g3, after `bs1-adopt` (family
/// S): crypttab's line has the backup drive's key file and
/// `keyfile-timeout=30s`, tab-separated as bs1-luks writes it, beside
/// dracut's 90-backshot1.conf and the record.  NVRAM as g3's firmware kept
/// it: the installer's entry with its path in capitals, and the firmware's
/// own "Fedora" for EFI/fedora/shim.efi, its 4 bytes of optional data `BO`.
/// The volume is made and opened with load's --key-file under crypttab's
/// name; the key on the drive gets no step and no keyslot of its own; both
/// NVRAM entries are made again, "Ultramarine" last, so first in the boot
/// order as on the source.  The rest of the plan is the installer's
/// system's.
#[test]
fn ultramarine45_backshot1_adopted() {
    const KEY: &str = "/backshot1/keys/disk-passphrase:LABEL=bs1-g3";
    let (t, runner) = ultramarine();
    let plain = dump(&t, runner);
    let (t, runner) = ultramarine();
    let mut fedora = efi_load_option(
        "Fedora",
        1,
        2048,
        71680,
        ESP_PART,
        "\\EFI\\FEDORA\\SHIM.EFI",
    );
    fedora.extend(b"\0\0BO");
    t.file(
        "/etc/crypttab",
        format!("luks-{LUKS}\tUUID={LUKS}\t{KEY}\tdiscard,x-initrd.attach,keyfile-timeout=30s\n"),
    )
    .file(
        "/etc/dracut.conf.d/90-backshot1.conf",
        "# BackShot1 (bs1-adopt): what reading the LUKS key from the backup drive takes.\n# TESTBED ONLY; bs1-adopt --luks-off removes it.\nadd_drivers+=\" usb_storage uas xhci_pci \"\nfilesystems+=\" ext4 \"\n",
    )
    .file(
        "/etc/backshot1/luks-unlock",
        format!("family=S\ngenerator=dracut\nvolumes=luks-{LUKS}:{LUKS}:S\nlabel=bs1-g3\npath=/backshot1/keys/disk-passphrase\nfstype=ext4\n"),
    )
    .file(
        &var("Boot0001"),
        efi_load_option("Ultramarine", 1, 2048, 71680, ESP_PART, "\\EFI\\FEDORA\\SHIMX64.EFI"),
    )
    .file(&var("Boot0002"), fedora)
    .file(&var("BootOrder"), [7u8, 0, 0, 0, 1, 0, 2, 0]);
    let v = dump(&t, runner);
    check_dump(&v);
    let e = v.at(&["storage", "crypttab", "0"]).unwrap();
    assert_eq!(s(e, &["key_file"]), KEY);
    assert_eq!(
        e.get("options"),
        Some(&Value::from(vec![
            "discard",
            "x-initrd.attach",
            "keyfile-timeout=30s"
        ]))
    );

    let kf = format!("luks-{LUKS}=/root/disk-passphrase");
    let args = ["--key-file", kf.as_str()];
    let b = plan(&v, &args);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    check_storage(&b, "--key-file=/root/disk-passphrase ");
    let all = plan_text(&b);
    for no in [
        "luksAddKey",
        "--test-passphrase",
        "luksRemoveKey",
        "90-backshot1",
        "/etc/backshot1",
        "/backshot1/keys",
    ] {
        assert!(!all.contains(no), "{no}: {all}");
    }
    let bt = stage(&b, Stage::Boot);
    let created: Vec<&str> = bt
        .lines()
        .filter(|l| l.starts_with("efibootmgr --quiet --create "))
        .collect();
    assert_eq!(
        created,
        [
            format!("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label Fedora --loader '\\EFI\\FEDORA\\SHIM.EFI' --append-binary-args {RUN_DIR}/efi-optional-data-0002").as_str(),
            "efibootmgr --quiet --create --disk /dev/vdb --part 1 --label Ultramarine --loader '\\EFI\\FEDORA\\SHIMX64.EFI'",
        ],
        "{bt}"
    );
    assert_eq!(super::dracut_warns(&b), [true]);
    // But for NVRAM's, every command is the installer's system's.
    let plain = plan(&plain, &args);
    for st in Stage::ALL {
        if st != Stage::Boot {
            assert_eq!(stage(&b, st), stage(&plain, st), "{st:?}");
        }
    }
    let rest = |t: &str| -> Vec<String> {
        t.lines()
            .filter(|l| {
                !l.contains("efi-") && !l.contains("efibootmgr") && !l.contains("UEFI entry")
            })
            .filter(|l| !l.starts_with("# NVRAM's entries"))
            .map(String::from)
            .collect()
    };
    assert_eq!(rest(&bt), rest(&stage(&plain, Stage::Boot)));
}
