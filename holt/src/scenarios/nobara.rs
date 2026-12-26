//! Nobara 44 on btrfs (docs/design/nobara.md, "btrfs" and gap (c)): what
//! its installer leaves for "Erase disk" with "Encrypt system" and btrfs
//! picked, in small.  GPT: the ESP `EFI` (vfat at /boot/efi), `boot` (ext4
//! at /boot, unencrypted), then `root`, LUKS2 with 4096-byte sectors (kpmcore's
//! luksFormat) opened as `luks-<UUID>`, holding an unlabelled btrfs with
//! the subvolumes `@` (/) and `@home` (/home), compress=zstd:1.  fstab names
//! the btrfs by `/dev/mapper/luks-<UUID>`, `subvol=/@` and so on, with the
//! installer's `discard=async,X-fstrim.notrim` and
//! `x-systemd.device-timeout=0`.  With "Swap to file", `@swap` at /swap
//! holds the 512 MiB /swap/swapfile (`chattr +C +m`: NOCOW, which the
//! restore keeps through rustic-bko, not a plan step); with the default
//! `suspend`, p4 is a plain, unencrypted swap partition labelled `swap`
//! beside the LUKS one, the kernel's `resume=`.  After an update,
//! nobara-updater's recovery left `.nobara-updater/JOB/saved` (read-only,
//! a snapshot of `@`) and `.nobara-updater/JOB/root` (a snapshot of that)
//! in the top level, mounted nowhere (`update_recovery.py:578-637`).  GRUB
//! through shim (Fedora's EFI/fedora, the firmware's "Fedora" entry that
//! fbx64 made), BLS entries, dracut, `SELinux` disabled.  The UUIDs are made
//! up.

use super::{arr, efi_load_option, put, run_tz, s};
use crate::json::Value;
use crate::load::commands::{Built, Cmd};
use crate::load::layout::Layout;
use crate::load::{RUN_DIR, Stage};
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{btrfs, ext, fat, luks, misc};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

const MIB: usize = 1 << 20;
const LINUX: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
const SWAP: &str = "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f";
const KV: &str = "7.3.7-201.nobara.fc44.x86_64";
const MACHINE_ID: &str = "44ab0000000040008000000000000a44";
const ESP_PART: &str = "44ab0000-0000-4000-8000-000000000001";
const LUKS: &str = "44ab0000-0001-4000-8000-0000000000a1";
const BOOT_EXT4: &str = "44ab0000-b007-4000-8000-0000000000b1";
const ROOT_BTRFS: &str = "44ab0000-b007-4000-8000-0000000000b2";
/// `misc::sample::swap`'s UUID.
const SWAP_UUID: &str = "c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf";
/// nobara-updater's job ID (`update_recovery.py:585`: 32 hex digits).
const JOB: &str = "5d1c0ffee0dd4a7e9b3c2a1f0e9d8c7b";
/// The ESP's, /boot's and the LUKS partition's (start, sectors), with a
/// swap file: the LUKS partition runs to the last usable sector.
const PARTS: [(u64, u64); 3] = [(2048, 71680), (73728, 131_072), (204_800, 57_311)];
/// With `suspend`: the LUKS partition, then p4, the swap.
const PARTS_SUSPEND: [(u64, u64); 2] = [(204_800, 40_960), (245_760, 16_351)];

/// Nobara 44's os-release (osrel.rs's NOBARA44, from the ISO's root).
const OS_RELEASE: &str = "NAME=\"Nobara Linux\"\nVERSION=\"44 (KDE Plasma Desktop Edition)\"\nID=nobara\nID_LIKE=\"rhel centos fedora\"\nVERSION_ID=44\nPLATFORM_ID=\"platform:f44\"\nPRETTY_NAME=\"Nobara Linux 44 (KDE Plasma Desktop Edition)\"\nVARIANT=\"KDE Plasma Desktop Edition\"\nVARIANT_ID=kde\n";

/// A UUID's 16 bytes in the order ext4 and btrfs write them.
fn uuid_bytes(u: &str) -> Vec<u8> {
    let h = u.replace('-', "");
    (0..16)
        .map(|i| u8::from_str_radix(&h[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

fn boot_ext4() -> Vec<u8> {
    let mut img = ext::sample::image(
        0x4 | 0x8 | 0x10 | 0x20 | 0x1000,
        0x2 | 0x4 | 0x40 | 0x80 | 0x200,
        0x1 | 0x2 | 0x8 | 0x20 | 0x40,
        "",
    );
    img[1024 + 104..1024 + 120].copy_from_slice(&uuid_bytes(BOOT_EXT4));
    img
}

/// The btrfs: unlabelled (kpmcore's label job sets ""), btrfs-progs'
/// defaults, and zstd, which compress=zstd:1 sets.
fn root_btrfs() -> Vec<u8> {
    let mut img = btrfs::sample::image("", 0x1 | 0x10 | 0x20 | 0x40 | 0x100 | 0x200);
    img[0x10020..0x10030].copy_from_slice(&uuid_bytes(ROOT_BTRFS));
    img[0x100b4..0x100bc].copy_from_slice(&0xbu64.to_le_bytes());
    img
}

/// kpmcore's `luksFormat --sector-size 4096`: `luks::sample::luks2` (one
/// argon2id keyslot, 4096-byte sectors) without its token or the
/// persistent allow-discards (crypttab's `discard` asks for it at open).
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
            (r#","flags":["allow-discards"]"#, ""),
        ] {
            assert!(json.contains(from), "{from}: {json}");
            json = json.replace(from, to);
        }
        assert!(json.contains(r#""sector_size":4096"#), "{json}");
        area.fill(0);
        area[..json.len()].copy_from_slice(json.as_bytes());
    }
    luks::sample::seal(&mut img);
    img
}

fn var(n: &str) -> String {
    format!("/sys/firmware/efi/efivars/{n}-{}", crate::efi::GLOBAL)
}

/// The installed system after one update, with a swap file (`file`) or
/// with the swap partition p4 (`suspend`).
fn nobara(swap_file: bool) -> (Tree, FakeRunner) {
    let t = Tree::new(if swap_file {
        "scn-nobara-file"
    } else {
        "scn-nobara-suspend"
    });
    let mut img = vec![0u8; 128 * MIB];
    let mut parts: Vec<(u64, u64)> = PARTS.to_vec();
    if !swap_file {
        parts[2] = PARTS_SUSPEND[0];
        parts.push(PARTS_SUSPEND[1]);
    }
    let names = ["EFI", "boot", "root", ""];
    let types = [ESP, LINUX, LINUX, SWAP];
    let ids = [
        ESP_PART,
        "44ab0000-0000-4000-8000-000000000002",
        "44ab0000-0000-4000-8000-000000000003",
        "44ab0000-0000-4000-8000-000000000004",
    ];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "44ab0000-0000-4000-8000-00000000d15c",
            parts: parts
                .iter()
                .enumerate()
                .map(|(i, &(start, n))| (types[i], ids[i], start, start + n - 1, 0, names[i]))
                .collect(),
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(71680, 0x44ab_0001, ""));
    put(&mut img, 73728, &boot_ext4());
    put(&mut img, 204_800, &luks2());
    if !swap_file {
        put(
            &mut img,
            PARTS_SUSPEND[1].0 as usize,
            &misc::sample::swap(2000, "swap"),
        );
    }
    t.disk("vda", "254:0", &img, 512);
    for (i, (start, n)) in parts.iter().enumerate() {
        let i = i + 1;
        let (name, devno) = (format!("vda{i}"), format!("254:{i}"));
        t.partition("vda", &name, &devno, i as u32, *start, *n, &img);
    }
    let dm = format!("luks-{LUKS}");
    let luks_dev = format!("/dev/mapper/{dm}");
    t.disk("dm-0", "252:0", &root_btrfs(), 512)
        .file("/sys/block/dm-0/dm/name", format!("{dm}\n"))
        .file(
            "/sys/block/dm-0/dm/uuid",
            format!("CRYPT-LUKS2-{}-{dm}\n", LUKS.replace('-', "")),
        )
        .file("/sys/block/dm-0/slaves/vda3", "")
        .file("/sys/block/vda/vda3/holders/dm-0", "")
        .symlink(&luks_dev, "../dm-0")
        .symlink(&format!("/dev/disk/by-partuuid/{ESP_PART}"), "../../vda1")
        .file(
            "/proc/swaps",
            if swap_file {
                "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/swap/swapfile                          file\t\t524284\t\t0\t\t-2\n"
            } else {
                "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/dev/vda4                               partition\t8172\t\t0\t\t-2\n"
            },
        );
    for p in ["data/single", "metadata/dup", "system/dup"] {
        t.dir(&format!("/sys/fs/btrfs/{ROOT_BTRFS}/allocation/{p}"));
    }
    let sup = "rw,relatime,compress=zstd:1,ssd,discard=async,space_cache=v2";
    let mut mountinfo = format!(
        "26 1 0:39 /@ / rw,relatime shared:1 - btrfs {luks_dev} {sup},subvolid=256,subvol=/@\n\
         27 26 0:39 /@home /home rw,relatime shared:2 - btrfs {luks_dev} {sup},subvolid=257,subvol=/@home\n\
         28 26 254:2 / /boot rw,relatime shared:3 - ext4 /dev/vda2 rw\n\
         29 28 254:1 / /boot/efi rw,relatime shared:4 - vfat /dev/vda1 rw,fmask=0077,dmask=0077,codepage=437,iocharset=ascii,shortname=winnt,errors=remount-ro\n\
         40 26 0:5 / /dev rw - devtmpfs devtmpfs rw\n"
    );
    // The installer's fstab module: the ESP and /boot, then each subvolume
    // by the mapper name (`fstab/main.py:197-304`).
    let opts = "defaults,relatime,compress=zstd:1,discard=async,X-fstrim.notrim,x-systemd.device-timeout=0";
    let mut fstab = format!(
        "UUID=44AB-0001 /boot/efi vfat umask=0077 0 2\n\
         UUID={BOOT_EXT4} /boot ext4 defaults 1 2\n\
         {luks_dev} / btrfs subvol=/@,{opts} 0 0\n\
         {luks_dev} /home btrfs subvol=/@home,{opts} 0 0\n"
    );
    let mut subvols = format!(
        "ID 256 gen 210 parent 5 top level 5 parent_uuid - uuid 44ab0000-5ab0-4000-8000-000000000256 path <FS_TREE>/@\n\
         ID 257 gen 190 parent 5 top level 5 parent_uuid - uuid 44ab0000-5ab0-4000-8000-000000000257 path <FS_TREE>/@home\n"
    );
    let first = if swap_file { 259 } else { 258 };
    if swap_file {
        mountinfo.push_str(&format!("30 26 0:39 /@swap /swap rw,relatime shared:5 - btrfs {luks_dev} {sup},subvolid=258,subvol=/@swap\n"));
        fstab.push_str(&format!(
            "{luks_dev} /swap btrfs subvol=/@swap,defaults,relatime,discard=async,X-fstrim.notrim 0 0\n/swap/swapfile swap swap defaults 0 0\n"
        ));
        subvols.push_str("ID 258 gen 12 parent 5 top level 5 parent_uuid - uuid 44ab0000-5ab0-4000-8000-000000000258 path <FS_TREE>/@swap\n");
    } else {
        fstab.push_str(&format!("UUID={SWAP_UUID} swap swap defaults 0 0\n"));
    }
    // nobara-updater's job: `saved`, read-only, a snapshot of @; `root`, a
    // snapshot of `saved` (update_recovery.py:625-626).
    let (sv, rt) = (first, first + 1);
    subvols.push_str(&format!(
        "ID {sv} gen 200 parent 5 top level 5 parent_uuid 44ab0000-5ab0-4000-8000-000000000256 uuid 44ab0000-5ab0-4000-8000-000000000{sv} path <FS_TREE>/.nobara-updater/{JOB}/saved\n\
         ID {rt} gen 201 parent 5 top level 5 parent_uuid 44ab0000-5ab0-4000-8000-000000000{sv} uuid 44ab0000-5ab0-4000-8000-000000000{rt} path <FS_TREE>/.nobara-updater/{JOB}/root\n"
    ));
    let resume = if swap_file {
        String::new()
    } else {
        format!(" resume=UUID={SWAP_UUID}")
    };
    let words = format!(
        "quiet rhgb rd.luks.uuid={LUKS} rd.luks.options={LUKS}=discard,x-initrd.attach splash{resume}"
    );
    let cmdline = format!("root=UUID={ROOT_BTRFS} ro rootflags=subvol=@ {words}");
    t.file(
        &format!("/boot/loader/entries/{MACHINE_ID}-{KV}.conf"),
        format!("title Nobara Linux ({KV}) 44 (KDE Plasma Desktop Edition)\nversion {KV}\nlinux /vmlinuz-{KV}\ninitrd /initramfs-{KV}.img $tuned_initrd\noptions {cmdline}\ngrub_users $grub_users\ngrub_arg --unrestricted\ngrub_class nobara\n"),
    )
    .file(&format!("/boot/vmlinuz-{KV}"), vec![b'k'; 20])
    .file(&format!("/boot/initramfs-{KV}.img"), vec![b'i'; 21]);
    let shim = vec![1u8; 300];
    t.file("/etc/os-release", OS_RELEASE)
        .file("/etc/machine-id", format!("{MACHINE_ID}\n"))
        .symlink("/lib", "usr/lib")
        .file("/etc/fstab", fstab)
        .file(
            "/etc/crypttab",
            format!("{dm} UUID={LUKS}                                     none                    luks,discard,x-initrd.attach\n"),
        )
        .file("/proc/self/mountinfo", mountinfo)
        .file("/etc/selinux/config", "SELINUX=disabled\nSELINUXTYPE=targeted\n")
        .file("/etc/kernel/cmdline", format!("{cmdline}\n"))
        .file(
            "/etc/default/grub",
            format!("GRUB_TIMEOUT=5\nGRUB_DISTRIBUTOR='Nobara'\nGRUB_DEFAULT=saved\nGRUB_DISABLE_SUBMENU=true\nGRUB_TERMINAL_OUTPUT=\"console\"\nGRUB_CMDLINE_LINUX_DEFAULT='{words}'\nGRUB_DISABLE_RECOVERY=\"true\"\nGRUB_ENABLE_BLSCFG=true\n"),
        )
        .file("/boot/grub2/grub.cfg", format!("set pager=1\ninsmod part_gpt\ninsmod ext2\nsearch --no-floppy --fs-uuid --set=root {BOOT_EXT4}\ninsmod blscfg\nblscfg\n"))
        .file(
            "/boot/grub2/grubenv",
            format!("# GRUB Environment Block\nsaved_entry={MACHINE_ID}-{KV}\nboot_success=0\n{}", "#".repeat(900)),
        )
        .file(&format!("/boot/config-{KV}"), "")
        .file(&format!("/boot/System.map-{KV}"), "")
        .dir(&format!("/usr/lib/modules/{KV}/kernel"))
        .file("/proc/sys/kernel/osrelease", format!("{KV}\n"))
        .file("/proc/sys/kernel/hostname", "nbtest\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=(hd0,gpt2)/vmlinuz-{KV} {cmdline}\n"))
        .dir("/usr/lib/sysimage/rpm")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(
            &var("Boot0001"),
            efi_load_option("Fedora", 1, 2048, 71680, ESP_PART, "\\EFI\\fedora\\shimx64.efi"),
        )
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 1, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file("/boot/efi/EFI/fedora/shimx64.efi", &shim)
        .file("/boot/efi/EFI/fedora/grubx64.efi", vec![2u8; 400])
        .file("/boot/efi/EFI/fedora/mmx64.efi", vec![3u8; 200])
        .file("/boot/efi/EFI/fedora/BOOTX64.CSV", "shimx64.efi,Fedora,,This is the boot entry for Fedora\n")
        .file(
            "/boot/efi/EFI/fedora/grub.cfg",
            format!("search --no-floppy --root-dev-only --fs-uuid --set=dev {BOOT_EXT4}\nset prefix=($dev)/grub2\nexport $prefix\nconfigfile $prefix/grub.cfg\n"),
        )
        .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", &shim)
        .file("/boot/efi/EFI/BOOT/fbx64.efi", vec![4u8; 100]);
    let rpms: String = [
        ("grub2-common", "2.12-40.fc44", "noarch"),
        ("grub2-tools", "2.12-40.fc44", "x86_64"),
        ("grub2-efi-x64", "2.12-40.fc44", "x86_64"),
        ("shim-x64", "16.1-5", "x86_64"),
        ("efibootmgr", "18-11.fc44", "x86_64"),
        ("dracut", "110-3.fc44", "x86_64"),
        ("cryptsetup", "2.8.8-1.fc44", "x86_64"),
        ("btrfs-progs", "6.17-1.fc44", "x86_64"),
        ("e2fsprogs", "1.47.3-2.fc44", "x86_64"),
        ("dosfstools", "4.2-16.fc44", "x86_64"),
        ("kernel-core", "7.3.7-201.nobara.fc44", "x86_64"),
    ]
    .iter()
    .map(|(n, v, a)| format!("{n}\t{v}\t{a}\n"))
    .collect();
    let mut runner = FakeRunner::default()
        .with(
            "rpm -qa --qf %{NAME}\t%{VERSION}-%{RELEASE}\t%{ARCH}\n",
            &rpms,
        )
        .with("btrfs subvolume list -a -p -u -q /", &subvols)
        .with("btrfs subvolume get-default /", "ID 5 (FS_TREE)\n")
        .with(
            "btrfs subvolume list -a -r /",
            &format!("ID {sv} gen 200 top level 5 path <FS_TREE>/.nobara-updater/{JOB}/saved\n"),
        );
    let mounted: &[&str] = if swap_file {
        &["/", "/home", "/swap"]
    } else {
        &["/", "/home"]
    };
    for p in mounted {
        runner = runner.with(&format!("btrfs property get -t i {p}"), "");
    }
    (t, runner)
}

fn dump(t: &Tree, runner: FakeRunner) -> Value {
    run_tz(t, true, runner, Some(0))
}

/// V's plan with the source disk vda going to vdb.
fn plan(v: &Value) -> Built {
    use crate::load::{Parsed, commands, target::Mapping};
    let l = Layout::from_json(v.clone()).unwrap();
    let args = vec!["l.json".to_string()];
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

fn stage(b: &Built, st: Stage) -> String {
    b.stage(st).iter().map(Cmd::shell).collect()
}

/// The dump: no warning; LUKS2 with 4096-byte sectors holding the btrfs;
/// its subvolumes, the updater's `saved` read-only, with no properties for
/// the two mounted nowhere; fstab's btrfs lines by the mapper name.
fn check_dump(v: &Value, swap_file: bool) {
    assert!(arr(v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    let c = v
        .at(&["storage", "disks", "0", "partitions", "2", "content"])
        .unwrap();
    assert_eq!((s(c, &["version"]), s(c, &["uuid"])), ("2", LUKS));
    let dm = v.at(&["storage", "dm_devices", "0"]).unwrap();
    assert_eq!(
        (s(dm, &["dm", "luks_uuid"]), s(dm, &["content", "type"])),
        (LUKS, "btrfs")
    );
    let subs: Vec<(&str, bool, bool)> = arr(v, &["storage", "btrfs", "0", "subvolumes"])
        .iter()
        .map(|x| {
            (
                s(x, &["path"]),
                x.get("readonly") == Some(&Value::Bool(true)),
                x.get("properties").is_some_and(|p| !p.is_null()),
            )
        })
        .collect();
    let saved = format!("<FS_TREE>/.nobara-updater/{JOB}/saved");
    let root = format!("<FS_TREE>/.nobara-updater/{JOB}/root");
    let mut want = vec![
        ("<FS_TREE>/@", false, true),
        ("<FS_TREE>/@home", false, true),
    ];
    if swap_file {
        want.push(("<FS_TREE>/@swap", false, true));
    }
    want.extend([(saved.as_str(), true, false), (root.as_str(), false, false)]);
    assert_eq!(subs, want);
    let fstab: Vec<(&str, &str)> = arr(v, &["storage", "fstab"])
        .iter()
        .filter(|e| e.get("type").and_then(Value::as_str) == Some("btrfs"))
        .map(|e| (s(e, &["spec"]), s(e, &["resolves_to"])))
        .collect();
    let mapper = format!("/dev/mapper/luks-{LUKS}");
    assert_eq!(fstab.len(), if swap_file { 3 } else { 2 }, "{fstab:?}");
    assert!(
        fstab.iter().all(|&(sp, r)| sp == mapper && r == "dm-0"),
        "{fstab:?}"
    );
    let swaps = arr(v, &["storage", "swaps"]);
    assert_eq!(swaps.len(), 1);
    if swap_file {
        assert_eq!(
            (s(&swaps[0], &["file"]), s(&swaps[0], &["type"])),
            ("/swap/swapfile", "file")
        );
    } else {
        assert_eq!(s(&swaps[0], &["device"]), "vda4");
    }
}

/// The plan's storage: LUKS2 made with 4096-byte sectors and opened under
/// crypttab's name; the btrfs with @, @home (and @swap), not the updater's
/// snapshots, which one note names; the mounts with fstab's options but
/// the userspace-only x-* and X-* (and defaults); no read-only flag.
fn check_plan(b: &Built, swap_file: bool) {
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let luks_dev = format!("/dev/mapper/luks-{LUKS}");
    let asm = stage(b, Stage::Assemble);
    let f: Vec<&str> = asm
        .lines()
        .filter(|l| l.starts_with("cryptsetup luksFormat "))
        .collect();
    assert_eq!(f.len(), 1, "{asm}");
    for a in [
        "--type=luks2",
        "--sector-size=4096",
        &format!("--uuid={LUKS}"),
    ] {
        assert!(f[0].split(' ').any(|w| w == a), "{a}: {asm}");
    }
    assert!(f[0].ends_with(" /dev/vdb3"), "{asm}");
    assert!(
        asm.lines().any(|l| l.starts_with("cryptsetup open ")
            && l.ends_with(&format!(" /dev/vdb3 luks-{LUKS}"))),
        "{asm}"
    );

    let fmt = stage(b, Stage::Format);
    let top = format!("{RUN_DIR}/btrfs/{ROOT_BTRFS}");
    assert!(
        fmt.lines().any(|l| l.starts_with("mkfs.btrfs ")
            && l.contains(&format!(" -U {ROOT_BTRFS} "))
            && !l.contains(" -L ")
            && l.ends_with(&format!(" {luks_dev}"))),
        "{fmt}"
    );
    let mut made = format!(
        "mount -t btrfs -o subvolid=5 {luks_dev} {top}\nbtrfs subvolume create {top}/@\nbtrfs subvolume create {top}/@home\n"
    );
    if swap_file {
        made.push_str(&format!("btrfs subvolume create {top}/@swap\n"));
    }
    made.push_str(&format!("umount {top}\n"));
    assert!(fmt.contains(&made), "{made}: {fmt}");
    if swap_file {
        assert!(!fmt.contains("mkswap"), "{fmt}");
    } else {
        assert!(
            fmt.lines().any(|l| l.starts_with("mkswap ")
                && l.contains(&format!("-U {SWAP_UUID}"))
                && l.contains("-L swap")
                && l.ends_with(" /dev/vdb4")),
            "{fmt}"
        );
    }

    let mnt = stage(b, Stage::Mount);
    let o = "relatime,compress=zstd:1,discard=async";
    for (sub, at) in [("@", ""), ("@home", "/home")] {
        let w = format!("mount -t btrfs -o subvol=/{sub},{o} {luks_dev} /mnt/bko-target{at}\n");
        assert!(mnt.contains(&w), "{w}: {mnt}");
    }
    if swap_file {
        let w = format!(
            "mount -t btrfs -o subvol=/@swap,relatime,discard=async {luks_dev} /mnt/bko-target/swap\n"
        );
        assert!(mnt.contains(&w), "{w}: {mnt}");
    }
    assert!(!mnt.contains("X-") && !mnt.contains("x-"), "{mnt}");

    // The updater's snapshots: nowhere in the plan, but in one note.
    let all: String = Stage::ALL.iter().map(|&st| stage(b, st)).collect();
    assert!(
        !all.contains(".nobara-updater") && !all.contains(JOB),
        "{all}"
    );
    assert!(!stage(b, Stage::Boot).contains("ro true"));
    let n = b.notes.join("\n");
    assert!(
        n.contains(&format!(
            "btrfs {ROOT_BTRFS}: 1 nobara-updater recovery job ({JOB}): its snapshots are not in the backup; not made"
        )),
        "{n}"
    );
    // Its recovery entry, on /boot, boots nothing once restored.
    assert!(
        n.contains(&format!(
            "btrfs {ROOT_BTRFS}: nobara-updater's recovery entry (/boot/loader/entries/nobara-recovery-{JOB}.conf and /boot/nobara-updater/{JOB}/), restored with /boot, boots nothing"
        )),
        "{n}"
    );
    assert!(
        !n.contains("made empty") && !n.contains("snapshot of"),
        "{n}"
    );
}

/// Nobara 44 on btrfs with "Swap to file", after an update, read back and
/// planned.
#[test]
fn nobara44_btrfs_swap_file() {
    let (t, runner) = nobara(true);
    let v = dump(&t, runner);
    assert_eq!(
        (s(&v, &["os", "id"]), s(&v, &["os", "version_id"])),
        ("nobara", "44")
    );
    check_dump(&v, true);
    let b = plan(&v);
    check_plan(&b, true);
    let bt = stage(&b, Stage::Boot);
    assert!(
        bt.contains("chroot /mnt/bko-target env LANG=C grub2-mkconfig -o /boot/grub2/grub.cfg\n"),
        "{bt}"
    );
}

/// The same with the installer's default `suspend`: the plain swap
/// partition p4 beside the LUKS one, made again with its UUID and label
/// (the kernel's `resume=UUID=`), and no @swap.
#[test]
fn nobara44_btrfs_swap_partition() {
    let (t, runner) = nobara(false);
    let v = dump(&t, runner);
    check_dump(&v, false);
    check_plan(&plan(&v), false);
}
