//! CentOS Stream 10 (docs/design/centos.md, "bko-holt support"): Anaconda's
//! "Standard Partition" with "Encrypt my data" in small.  GPT: the ESP (vfat
//! at /boot/efi), /boot (xfs), then /, swap and /home, each on its own LUKS2
//! partition opened as `luks-<UUID>`, no LVM; / and /home xfs.  blivet gives
//! / the Discoverable Partitions type Linux root (x86-64) and /home Linux
//! /home (`933ac7e1-...`), so systemd-gpt-auto-generator opens /home's
//! partition as `home` too, and its unit and crypttab's race for it at each
//! boot: /home is mounted from /dev/mapper/home when gpt-auto's won (the
//! main test), from crypttab's `luks-<UUID>` when crypttab's did (the race
//! test: the plan is the same).  crypttab as EL10 writes it: `discard`, and on the root's
//! line Anaconda's `x-initrd.attach` and kdump's `link-volume-key`.  Each
//! LUKS2 header has Anaconda's persistent `allow-discards`.  shim and GRUB in
//! EFI/centos (and shim as EFI/BOOT/BOOTX64.EFI), grub2-mkconfig with BLS
//! entries, dracut, SELinux enforcing.  Also the same system after
//! BackShot1's bs1-adopt (the A100 run's source): every crypttab line the
//! backup drive's key, /home's named `home`.

use super::{arr, efi_load_option, plan_text, put, run, s};
use crate::json::Value;
use crate::load::commands::{Built, Cmd};
use crate::load::{Stage, shell_quote};
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, write_gpt};
use crate::probe::{fat, luks, misc, xfs};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

const MIB: usize = 1 << 20;
const LINUX: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
/// The Discoverable Partitions types blivet gives / and /home.
const ROOT_X86_64: &str = "4f68bce3-e8cd-4db1-96e7-fbcaf984b709";
const HOME_TYPE: &str = "933ac7e1-2eb4-4f13-b844-0e14e2aef915";
const KV: &str = "6.12.0-170.el10.x86_64";
const MACHINE_ID: &str = "ce07050000004000800000000000000a";
const ESP_PART: &str = "ce070500-0000-4000-8000-000000000001";
/// The three LUKS2 volumes' UUIDs.
const ROOT_LUKS: &str = "ce070500-0001-4000-8000-0000000000a1";
const SWAP_LUKS: &str = "ce070500-0001-4000-8000-0000000000a2";
const HOME_LUKS: &str = "ce070500-0001-4000-8000-0000000000a3";
/// The xfs filesystems' UUIDs (/boot, /, /home), and the swap's
/// (`misc::sample::swap`'s).
const BOOT_XFS: &str = "ce070500-b007-4000-8000-0000000000b1";
const ROOT_XFS: &str = "ce070500-b007-4000-8000-0000000000b2";
const HOME_XFS: &str = "ce070500-b007-4000-8000-0000000000b3";
const SWAP_UUID: &str = "c0c1c2c3-c4c5-c6c7-c8c9-cacbcccdcecf";
/// CentOS Stream 10's /etc/os-release.
const OS_RELEASE: &str = "NAME=\"CentOS Stream\"\nVERSION=\"10 (Coughlan)\"\nRELEASE_TYPE=development\nID=\"centos\"\nID_LIKE=\"rhel fedora\"\nVERSION_ID=\"10\"\nPLATFORM_ID=\"platform:el10\"\nPRETTY_NAME=\"CentOS Stream 10 (Coughlan)\"\nANSI_COLOR=\"0;31\"\nLOGO=\"fedora-logo-icon\"\nCPE_NAME=\"cpe:/o:centos:centos:10\"\nHOME_URL=\"https://centos.org/\"\nVENDOR_NAME=\"CentOS\"\nVENDOR_URL=\"https://centos.org/\"\nBUG_REPORT_URL=\"https://issues.redhat.com/\"\nREDHAT_SUPPORT_PRODUCT=\"Red Hat Enterprise Linux 10\"\nREDHAT_SUPPORT_PRODUCT_VERSION=\"CentOS Stream\"\n";

/// A UUID's 16 bytes in the order they are written (xfs's sb_uuid).
fn uuid_bytes(u: &str) -> Vec<u8> {
    let h = u.replace('-', "");
    (0..16)
        .map(|i| u8::from_str_radix(&h[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

/// `xfs::sample::image` with UUID as its filesystem UUID.
fn xfs_fs(uuid: &str) -> Vec<u8> {
    let mut s = xfs::sample::image("");
    s[32..48].copy_from_slice(&uuid_bytes(uuid));
    s
}

/// A LUKS2 header as Anaconda's blivet leaves it: `luks::sample::luks2`
/// (argon2id, one keyslot, the persistent allow-discards) without its
/// systemd-tpm2 token, in both header copies.
fn luks2(uuid: &str) -> Vec<u8> {
    let mut img = luks::sample::luks2(uuid, "");
    for off in [4096usize, 16384 + 4096] {
        let area = &mut img[off..off + 12288];
        let end = area.iter().position(|&b| b == 0).unwrap();
        let json = String::from_utf8(area[..end].to_vec()).unwrap().replace(
            r#""tokens":{"0":{"type":"systemd-tpm2","keyslots":["0"]}}"#,
            r#""tokens":{}"#,
        );
        assert!(!json.contains("tpm2"), "{json}");
        area.fill(0);
        area[..json.len()].copy_from_slice(json.as_bytes());
    }
    luks::sample::seal(&mut img);
    img
}

/// The swap (dm-1) and the two xfs on LUKS (dm-0 /, dm-2 /home): each
/// opened container's (`dm` name, LUKS UUID, partition, its content), /home
/// open as HOME (`home`: gpt-auto's unit won the race at this boot;
/// `luks-<UUID>`: crypttab's did).
fn volumes(home: &str) -> [(String, &'static str, &'static str, Vec<u8>); 3] {
    [
        (
            format!("luks-{ROOT_LUKS}"),
            ROOT_LUKS,
            "vda3",
            xfs_fs(ROOT_XFS),
        ),
        (
            format!("luks-{SWAP_LUKS}"),
            SWAP_LUKS,
            "vda4",
            misc::sample::swap(1024, ""),
        ),
        (home.to_string(), HOME_LUKS, "vda5", xfs_fs(HOME_XFS)),
    ]
}

/// The installed system, as the rehearsal's boot 2 saw it
/// (docs/design/centos.md, "What Anaconda makes"; "Rehearsal 2"), /home
/// open as HOME.
fn centos(home: &str) -> (Tree, FakeRunner) {
    use crate::efi::GLOBAL;
    let t = Tree::new(&format!("scn-centos-{home}"));
    let mut img = vec![0u8; 192 * MIB];
    // (start, last) sectors: the ESP, /boot, /, swap, /home.
    let parts: [(&str, &str, u64, u64); 5] = [
        (ESP, ESP_PART, 2048, 73727),
        (
            LINUX,
            "ce070500-0000-4000-8000-000000000002",
            73728,
            139_263,
        ),
        (
            ROOT_X86_64,
            "ce070500-0000-4000-8000-000000000003",
            139_264,
            221_183,
        ),
        (
            LINUX,
            "ce070500-0000-4000-8000-000000000004",
            221_184,
            270_335,
        ),
        (
            HOME_TYPE,
            "ce070500-0000-4000-8000-000000000005",
            270_336,
            393_182,
        ),
    ];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "ce070500-0000-4000-8000-00000000d15c",
            parts: parts.iter().map(|p| (p.0, p.1, p.2, p.3, 0, "")).collect(),
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(71680, 0xce07_0001, ""));
    put(&mut img, 73728, &xfs_fs(BOOT_XFS));
    put(&mut img, 139_264, &luks2(ROOT_LUKS));
    put(&mut img, 221_184, &luks2(SWAP_LUKS));
    put(&mut img, 270_336, &luks2(HOME_LUKS));
    t.disk("vda", "254:0", &img, 512);
    for (i, (_, _, start, last)) in parts.iter().enumerate() {
        let n = i + 1;
        t.partition(
            "vda",
            &format!("vda{n}"),
            &format!("254:{n}"),
            n as u32,
            *start,
            last - start + 1,
            &img,
        );
    }
    t.file("/sys/block/vda/device/model", "")
        .symlink(&format!("/dev/disk/by-partuuid/{ESP_PART}"), "../../vda1");
    for (i, (name, uuid, part, content)) in volumes(home).iter().enumerate() {
        let dm = format!("dm-{i}");
        t.disk(&dm, &format!("253:{i}"), content, 512)
            .file(&format!("/sys/block/{dm}/dm/name"), format!("{name}\n"))
            .file(
                &format!("/sys/block/{dm}/dm/uuid"),
                format!("CRYPT-LUKS2-{}-{name}\n", uuid.replace('-', "")),
            )
            .file(&format!("/sys/block/{dm}/slaves/{part}"), "")
            .file(&format!("/sys/block/vda/{part}/holders/{dm}"), "")
            .symlink(&format!("/dev/mapper/{name}"), &format!("../{dm}"));
    }
    let xfs_opts = "rw,seclabel,attr2,inode64,logbufs=8,logbsize=32k,noquota";
    let mountinfo = format!(
        "26 1 253:0 / / rw,relatime shared:1 - xfs /dev/mapper/luks-{ROOT_LUKS} {xfs_opts}\n\
         27 26 254:2 / /boot rw,relatime shared:2 - xfs /dev/vda2 {xfs_opts}\n\
         28 27 254:1 / /boot/efi rw,relatime shared:3 - vfat /dev/vda1 rw,fmask=0077,dmask=0077,codepage=437,iocharset=ascii,shortname=winnt,errors=remount-ro\n\
         29 26 253:2 / /home rw,relatime shared:4 - xfs /dev/mapper/{home} {xfs_opts}\n\
         40 26 0:5 / /dev rw - devtmpfs devtmpfs rw\n"
    );
    // Anaconda's fstab: each by its filesystem's UUID.
    let fstab = format!(
        "\n#\n# /etc/fstab\n# Created by anaconda\n#\n\
         UUID={ROOT_XFS} /                       xfs     defaults,x-systemd.device-timeout=0 0 0\n\
         UUID={BOOT_XFS} /boot                   xfs     defaults        0 0\n\
         UUID=CE07-0001          /boot/efi               vfat    umask=0077,shortname=winnt 0 2\n\
         UUID={HOME_XFS} /home                   xfs     defaults,x-systemd.device-timeout=0 0 0\n\
         UUID={SWAP_UUID} none                    swap    defaults,x-systemd.device-timeout=0 0 0\n"
    );
    // EL10's crypttab (rehearsal 2): discard, and on the root's line
    // Anaconda's x-initrd.attach and kdump-utils' link-volume-key.
    let crypttab = format!(
        "luks-{ROOT_LUKS} UUID={ROOT_LUKS} none discard,x-initrd.attach,link-volume-key=@u::%logon:kdump-cryptsetup:vk-{ROOT_LUKS}\n\
         luks-{SWAP_LUKS} UUID={SWAP_LUKS} none discard\n\
         luks-{HOME_LUKS} UUID={HOME_LUKS} none discard\n"
    );
    let opts = format!(
        "root=UUID={ROOT_XFS} ro crashkernel=2G-64G:256M,64G-:512M resume=UUID={SWAP_UUID} rd.luks.uuid=luks-{ROOT_LUKS} rd.luks.uuid=luks-{SWAP_LUKS} rhgb quiet"
    );
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let (shim, grub, mm, fb) = (
        vec![1u8; 300],
        vec![2u8; 400],
        vec![3u8; 200],
        vec![4u8; 100],
    );
    let k = KV;
    t.file("/etc/os-release", OS_RELEASE)
        .file("/etc/redhat-release", "CentOS Stream release 10 (Coughlan)\n")
        .file("/etc/centos-release", "CentOS Stream release 10 (Coughlan)\n")
        .file("/etc/machine-id", format!("{MACHINE_ID}\n"))
        .symlink("/lib", "usr/lib")
        .file("/etc/fstab", fstab)
        .file("/etc/crypttab", crypttab)
        .file("/proc/self/mountinfo", mountinfo)
        .file(
            "/proc/swaps",
            "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/dev/dm-1                               partition\t4194300\t\t0\t\t-2\n",
        )
        .file("/etc/selinux/config", "SELINUX=enforcing\nSELINUXTYPE=targeted\n")
        .file("/etc/kernel/cmdline", format!("{opts}\n"))
        .file("/etc/default/grub", format!("GRUB_TIMEOUT=5\nGRUB_DISTRIBUTOR=\"$(sed 's, release .*$,,g' /etc/system-release)\"\nGRUB_DEFAULT=saved\nGRUB_DISABLE_SUBMENU=true\nGRUB_TERMINAL_OUTPUT=\"console\"\nGRUB_CMDLINE_LINUX=\"crashkernel=2G-64G:256M,64G-:512M resume=UUID={SWAP_UUID} rd.luks.uuid=luks-{ROOT_LUKS} rd.luks.uuid=luks-{SWAP_LUKS} rhgb quiet\"\nGRUB_DISABLE_RECOVERY=\"true\"\nGRUB_ENABLE_BLSCFG=true\n"))
        .file("/boot/grub2/grub.cfg", format!("set pager=1\ninsmod part_gpt\ninsmod xfs\nsearch --no-floppy --fs-uuid --set=boot {BOOT_XFS}\ninsmod blscfg\nblscfg\n"))
        .file(
            "/boot/grub2/grubenv",
            format!("# GRUB Environment Block\n# WARNING: Do not edit this file by tools other than grub-editenv!!!\nsaved_entry={MACHINE_ID}-{k}\nboot_success=0\n{}", "#".repeat(900)),
        )
        .file(
            &format!("/boot/loader/entries/{MACHINE_ID}-{k}.conf"),
            format!("title CentOS Stream ({k}) 10 (Coughlan)\nversion {k}\nlinux /vmlinuz-{k}\ninitrd /initramfs-{k}.img $tuned_initrd\noptions {opts}\ngrub_users $grub_users\ngrub_arg --unrestricted\ngrub_class centos\n"),
        )
        .file(&format!("/boot/vmlinuz-{k}"), vec![b'k'; 20])
        .file(&format!("/boot/initramfs-{k}.img"), vec![b'i'; 21])
        .file(&format!("/boot/config-{k}"), "")
        .file(&format!("/boot/System.map-{k}"), "")
        .file(&format!("/boot/.vmlinuz-{k}.hmac"), "")
        .dir(&format!("/usr/lib/modules/{k}/kernel"))
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/sys/kernel/hostname", "centest\n")
        .file("/proc/cmdline", format!("BOOT_IMAGE=(hd0,gpt2)/vmlinuz-{k} {opts}\n"))
        .dir("/usr/lib/sysimage/rpm")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(
            &var("Boot0001"),
            efi_load_option("CentOS Stream", 1, 2048, 71680, ESP_PART, "\\EFI\\centos\\shimx64.efi"),
        )
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 1, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file("/boot/efi/EFI/centos/shimx64.efi", &shim)
        .file("/boot/efi/EFI/centos/grubx64.efi", &grub)
        .file("/boot/efi/EFI/centos/mmx64.efi", &mm)
        .file("/boot/efi/EFI/centos/BOOTX64.CSV", "shimx64.efi,CentOS Stream,,This is the boot entry for CentOS Stream\n")
        .file(
            "/boot/efi/EFI/centos/grub.cfg",
            format!("search --no-floppy --root-dev-only --fs-uuid --set=dev {BOOT_XFS}\nset prefix=($dev)/grub2\nexport $prefix\nconfigfile $prefix/grub.cfg\n"),
        )
        .file("/boot/efi/EFI/BOOT/BOOTX64.EFI", &shim)
        .file("/boot/efi/EFI/BOOT/fbx64.efi", &fb);
    let rpms: String = [
        ("grub2-common", "2.12-28.el10", "noarch"),
        ("grub2-tools", "2.12-28.el10", "x86_64"),
        ("grub2-efi-x64", "2.12-28.el10", "x86_64"),
        ("shim-x64", "16.1-5.el10", "x86_64"),
        ("kernel", "6.12.0-170.el10", "x86_64"),
        ("kernel-core", "6.12.0-170.el10", "x86_64"),
        ("dracut", "107-8.el10", "x86_64"),
        ("efibootmgr", "18-11.el10", "x86_64"),
        ("cryptsetup", "2.8.1-1.el10", "x86_64"),
        ("xfsprogs", "6.15.0-1.el10", "x86_64"),
        ("dosfstools", "4.2-14.el10", "x86_64"),
        ("kdump-utils", "1.0.58-1.el10", "x86_64"),
        ("selinux-policy-targeted", "42.1.7-1.el10", "noarch"),
        ("policycoreutils", "3.9-1.el10", "x86_64"),
    ]
    .iter()
    .map(|(n, v, a)| format!("{n}\t{v}\t{a}\n"))
    .collect();
    let runner = FakeRunner::default().with(
        "rpm -qa --qf %{NAME}\t%{VERSION}-%{RELEASE}\t%{ARCH}\n",
        &rpms,
    );
    (t, runner)
}

/// The dump, and its plan with the source disk vda going to vdb, /home open
/// as HOME.
fn centos_plan(home: &str) -> (Value, Built) {
    let (t, runner) = centos(home);
    let v = run(&t, true, runner);
    let b = plan(&v);
    (v, b)
}

/// r2bugreport-4 (audit 2026-12-14): another package manager's database
/// beside rpm's (the dpkg package itself ships an empty /var/lib/dpkg/status;
/// pacman's database directory): the dump still lists rpm's packages and
/// knows the initramfs generator, and load plans the restore.  The control
/// has neither.
#[test]
#[ignore = "r2bugreport-4: dpkg's database hides rpm's packages"]
fn r2bugreport_4_a_foreign_package_database_does_not_hide_rpms() {
    let mut wrong = Vec::new();
    for tool in [
        None,
        Some("/var/lib/dpkg/status"),
        Some("/var/lib/pacman/local"),
    ] {
        let (t, runner) = centos("home");
        match tool {
            Some(p @ "/var/lib/dpkg/status") => {
                t.file(p, "");
            }
            Some(p) => {
                t.dir(p);
            }
            None => {}
        }
        let v = run(&t, true, runner);
        let b = plan(&v);
        let generator = v
            .at(&["boot", "initramfs", "generator"])
            .and_then(Value::as_str);
        let dracut = v.at(&["boot", "packages", "dracut"]).map(Value::compact);
        let ok = generator == Some("dracut") && dracut.is_some() && b.problems.is_empty();
        match tool {
            None => assert!(ok, "control: {generator:?} {dracut:?} {:?}", b.problems),
            Some(p) if !ok => wrong.push(format!(
                "with {p}: generator {generator:?}, boot.packages {}, load's problems {:?}, dump warnings {}",
                v.at(&["boot", "packages"]).map(Value::compact).unwrap_or_default(),
                b.problems,
                v.at(&["warnings"]).map(Value::compact).unwrap_or_default(),
            )),
            Some(_) => {}
        }
    }
    assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
}

fn plan(v: &Value) -> Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v.clone()).unwrap();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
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

/// The dump's side: supported by its ID; GPT with the five partitions'
/// types (/home's Linux /home, the root's Linux root (x86-64)); three LUKS2
/// containers on plain partitions, no LVM, /home's open as gpt-auto's `home`
/// and found in crypttab by its UUID; crypttab's options as EL10 writes
/// them; GRUB through shim from `BootCurrent`, grub2-efi-x64 and shim-x64;
/// dracut; the ESP's files.  HOME: the name /home is open as.
fn check_dump(v: &Value, home: &str) {
    assert_eq!(
        (s(v, &["os", "id"]), s(v, &["os", "version_id"])),
        ("centos", "10")
    );
    assert!(arr(v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));
    let types: Vec<(&str, &str)> = arr(v, &["storage", "disks", "0", "partitions"])
        .iter()
        .map(|p| (s(p, &["name"]), s(p, &["type"])))
        .collect();
    assert_eq!(
        types,
        [
            ("vda1", ESP),
            ("vda2", LINUX),
            ("vda3", ROOT_X86_64),
            ("vda4", LINUX),
            ("vda5", HOME_TYPE)
        ]
    );
    for (i, luks) in [(2, ROOT_LUKS), (3, SWAP_LUKS), (4, HOME_LUKS)] {
        let c = v
            .at(&[
                "storage",
                "disks",
                "0",
                "partitions",
                &i.to_string(),
                "content",
            ])
            .unwrap();
        assert_eq!(
            (s(c, &["type"]), s(c, &["version"]), s(c, &["uuid"])),
            ("crypto_LUKS", "2", luks)
        );
        assert_eq!(
            c.get("config_flags"),
            Some(&Value::from(vec!["allow-discards"]))
        );
    }
    assert!(arr(v, &["storage", "lvm", "volume_groups"]).is_empty());
    let dms: Vec<(&str, &str)> = arr(v, &["storage", "dm_devices"])
        .iter()
        .map(|d| (s(d, &["dm", "dm_name"]), s(d, &["dm", "luks_uuid"])))
        .collect();
    assert!(dms.contains(&(home, HOME_LUKS)), "{dms:?}");
    let tab: Vec<(&str, &str)> = arr(v, &["storage", "crypttab"])
        .iter()
        .map(|e| (s(e, &["name"]), s(e, &["resolves_to"])))
        .collect();
    let (r, w, h) = (
        format!("luks-{ROOT_LUKS}"),
        format!("luks-{SWAP_LUKS}"),
        format!("luks-{HOME_LUKS}"),
    );
    assert_eq!(
        tab,
        [
            (r.as_str(), "vda3"),
            (w.as_str(), "vda4"),
            (h.as_str(), "vda5")
        ]
    );
    let root_opts: Vec<&str> = arr(v, &["storage", "crypttab", "0", "options"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(
        root_opts,
        [
            "discard".to_string(),
            "x-initrd.attach".into(),
            format!("link-volume-key=@u::%logon:kdump-cryptsetup:vk-{ROOT_LUKS}")
        ]
    );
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
    let files: Vec<&str> = arr(esp, &["contents", "files"])
        .iter()
        .map(|f| s(f, &["path"]))
        .collect();
    for f in [
        "EFI/BOOT/BOOTX64.EFI",
        "EFI/centos/shimx64.efi",
        "EFI/centos/grubx64.efi",
        "EFI/centos/grub.cfg",
    ] {
        assert!(files.contains(&f), "{f}: {files:?}");
    }
}

/// CentOS Stream 10 read back and planned (docs/design/centos.md, "bko-holt
/// support").  The partition table again with each partition's type (so the
/// restored /home is gpt-auto's `home` again) and PARTUUID; each LUKS2
/// container made again with its UUID, cipher, sector size and keyslot
/// cost, opened under its crypttab name (/home's luks-<UUID>, not the
/// `home` it was open as) with `--persistent --allow-discards`, its header's
/// flags read back; the xfs filesystems and the swap with their UUIDs.  The
/// boot stage is Rocky's and AlmaLinux's: dracut for each kernel (the
/// restored crypttab is the one it reads), no grub2-install (shim and the
/// signed GRUB come back with the ESP), grub2-mkconfig, the "CentOS Stream"
/// entry for \EFI\centos\shimx64.efi, then the SELinux labels.
#[test]
fn centos10_guest() {
    let (v, b) = centos_plan("home");
    check_dump(&v, "home");
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    // The partition table: every type and PARTUUID as the source's.
    let pt = stage(&b, Stage::Partition);
    for (n, ty) in [
        (1, "C12A7328-F81F-11D2-BA4B-00A0C93EC93B"),
        (2, "0FC63DAF-8483-4772-8E79-3D69D8477DE4"),
        (3, "4F68BCE3-E8CD-4DB1-96E7-FBCAF984B709"),
        (4, "0FC63DAF-8483-4772-8E79-3D69D8477DE4"),
        (5, "933AC7E1-2EB4-4F13-B844-0E14E2AEF915"),
    ] {
        let want = format!("type={ty}, uuid=CE070500-0000-4000-8000-00000000000{n}");
        assert!(
            pt.lines()
                .any(|l| l.starts_with(&format!("/dev/vdb{n} : ")) && l.contains(&want)),
            "vdb{n}: {pt}"
        );
    }
    // Three LUKS2 containers, each with its UUID, opened under crypttab's
    // name with its persistent flag, and the flag read back.
    let asm = stage(&b, Stage::Assemble);
    assert!(
        !asm.contains("pvcreate") && !asm.contains("vgcreate"),
        "{asm}"
    );
    for (n, luks) in [(3, ROOT_LUKS), (4, SWAP_LUKS), (5, HOME_LUKS)] {
        let f = asm
            .lines()
            .find(|l| {
                l.starts_with("cryptsetup luksFormat ") && l.ends_with(&format!(" /dev/vdb{n}"))
            })
            .expect(&asm);
        // The header's own figures (luks::sample::luks2's): the cipher,
        // key size and sector size, the data offset, the metadata and
        // keyslot areas, and the keyslot's argon2id cost.
        for a in [
            "--type=luks2",
            "--cipher=aes-xts-plain64",
            "--key-size=512",
            "--sector-size=4096",
            "--offset=32768",
            "--pbkdf=argon2id",
            "--pbkdf-memory=1048576",
            "--pbkdf-parallel=4",
            "--pbkdf-force-iterations=4",
            "--hash=sha256",
            "--luks2-metadata-size=16384",
            "--luks2-keyslots-size=16744448",
            &format!("--uuid={luks}"),
        ] {
            assert!(f.split(' ').any(|w| w == a), "{a}: {f}");
        }
        assert!(
            asm.contains(&format!(
                "cryptsetup open --persistent --allow-discards /dev/vdb{n} luks-{luks}\n"
            )),
            "{asm}"
        );
        assert!(
            asm.contains(&format!("# check: /dev/vdb{n}'s LUKS2 header has exactly the source's persistent flags (allow-discards)")),
            "{asm}"
        );
    }
    assert!(
        !asm.contains(" home\n") && !asm.contains("mapper/home"),
        "{asm}"
    );
    // The filesystems and the swap with their UUIDs, /home on crypttab's name.
    let fmt = stage(&b, Stage::Format);
    for (fs, dev) in [
        (BOOT_XFS, "/dev/vdb2".to_string()),
        (ROOT_XFS, format!("/dev/mapper/luks-{ROOT_LUKS}")),
        (HOME_XFS, format!("/dev/mapper/luks-{HOME_LUKS}")),
    ] {
        assert!(
            fmt.lines().any(|l| l.starts_with("mkfs.xfs ")
                && l.contains(&format!("uuid={fs},"))
                && l.ends_with(&format!(" {dev}"))),
            "{fs} on {dev}: {fmt}"
        );
    }
    assert!(
        fmt.contains(&format!(
            "mkswap -U {SWAP_UUID} --pagesize 4096 /dev/mapper/luks-{SWAP_LUKS}\n"
        )),
        "{fmt}"
    );
    assert!(fmt.contains("mkfs.fat -F 32 -i CE070001 "), "{fmt}");
    let mnt = stage(&b, Stage::Mount);
    assert!(
        mnt.contains(&format!(
            "mount -t xfs -o defaults /dev/mapper/luks-{HOME_LUKS} /mnt/bko-target/home\n"
        )),
        "{mnt}"
    );
    // The boot stage: Rocky's and AlmaLinux's arm.
    let bt = stage(&b, Stage::Boot);
    for no in [
        "grub2-install",
        "grub-install",
        "shim-install",
        "update-grub",
        "grub-mkconfig",
        "luksAddKey",
    ] {
        assert!(!bt.contains(no), "{no}: {bt}");
    }
    let d = bt
        .find(&format!(
            "chroot /mnt/bko-target sh -c {}\n",
            shell_quote(crate::load::commands::DRACUT_EACH_KERNEL_TAB)
        ))
        .expect(&bt);
    let cfg = bt
        .find("chroot /mnt/bko-target env LANG=C grub2-mkconfig -o /boot/grub2/grub.cfg\n")
        .expect(&bt);
    let dedupe = bt
        .find(" efi-dedupe /dev/vdb 1 '\\EFI\\centos\\shimx64.efi'\n")
        .expect(&bt);
    let nvram = bt
        .find("efibootmgr --quiet --create --disk /dev/vdb --part 1 --label 'CentOS Stream' --loader '\\EFI\\centos\\shimx64.efi'\n")
        .expect(&bt);
    let selinux = bt
        .find("# SELinux labels for the files the boot stage wrote\n")
        .expect(&bt);
    assert!(
        d < cfg && cfg < dedupe && dedupe < nvram && nvram < selinux,
        "{bt}"
    );
    assert_eq!(bt.matches("efibootmgr --quiet --create").count(), 1, "{bt}");
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("UEFI GRUB 2 through shim (Fedora, Rocky, openSUSE)")),
        "{:?}",
        b.notes
    );
    // Load takes it by its osrel row only: another ID is refused.
    let other = v
        .compact()
        .replace(r#""id":"centos""#, r#""id":"centos-stream""#);
    assert_ne!(other, v.compact());
    let e = crate::load::layout::Layout::from_json(crate::json::parse(&other).unwrap())
        .err()
        .expect("refused");
    assert!(
        e.contains("the source system is centos-stream 10") && e.contains("CentOS Stream 10"),
        "{e}"
    );
}

/// gpt-auto's unit and crypttab's race for /home's partition at each boot
/// (docs/design/centos.md, "Rehearsal 2"): whichever won, the plan is the
/// same, crypttab's names throughout.
#[test]
fn centos10_home_race_plans_the_same() {
    let (_, a) = centos_plan("home");
    let h = format!("luks-{HOME_LUKS}");
    let (v, b) = centos_plan(&h);
    check_dump(&v, &h);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert_eq!(plan_text(&a), plan_text(&b));
    assert_eq!(a.notes, b.notes);
}

/// The key BackShot1's bs1-adopt gives every volume (family S, the
/// backup drive mybig512's key file; docs/design/centos.md "BackShot1's
/// unlock: family S"), as crypttab's key field.
const BS1_KEY: &str = "/backshot1/keys/disk-passphrase:LABEL=mybig512";

/// The system as the A100 run backs it up: CentOS Stream 10 after
/// `bs1-adopt` (rehearsals 4 and 5).  crypttab's three lines have the
/// drive's key and `keyfile-timeout=30s` after the installer's options,
/// tab-separated as bs1-luks writes them, and /home's line is named `home`,
/// gpt-auto's name, so /home is open as `home` at every boot.  Beside it,
/// bs1-adopt's own files: dracut's 90-backshot1.conf (the drive's drivers
/// and file system, the keydev module), the 98backshot1-keydev module that
/// makes /run/systemd/cryptsetup/keydev-home under SELinux, the record and
/// the sleep drop-in.  The plan is load's with each volume's
/// `--key-file NAME=FILE`.
fn centos_adopted_plan() -> (Value, Built) {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let (t, runner) = centos("home");
    let line = |name: &str, uuid: &str, opts: &str| {
        format!("{name}\tUUID={uuid}\t{BS1_KEY}\t{opts},keyfile-timeout=30s\n")
    };
    let tab = [
        line(
            &format!("luks-{ROOT_LUKS}"),
            ROOT_LUKS,
            &format!(
                "discard,x-initrd.attach,link-volume-key=@u::%logon:kdump-cryptsetup:vk-{ROOT_LUKS}"
            ),
        ),
        line(&format!("luks-{SWAP_LUKS}"), SWAP_LUKS, "discard"),
        line("home", HOME_LUKS, "discard"),
    ]
    .concat();
    t.file("/etc/crypttab", tab)
        .file(
            "/etc/dracut.conf.d/90-backshot1.conf",
            "# BackShot1 (bs1-adopt): what reading the LUKS key from the backup drive takes.\n# TESTBED ONLY; bs1-adopt --luks-off removes it.\nadd_drivers+=\" usb_storage uas xhci_pci \"\nfilesystems+=\" xfs \"\nadd_dracutmodules+=\" backshot1-keydev \"\n",
        )
        .file(
            "/usr/lib/dracut/modules.d/98backshot1-keydev/module-setup.sh",
            "#!/bin/bash\n# BackShot1 (bs1-adopt): /run/systemd/cryptsetup/keydev-home, made by the initramfs.\ncheck() { return 255; }\ninstall() { inst_simple \"$moddir/backshot1-keydev.conf\" /usr/lib/tmpfiles.d/backshot1-keydev.conf; }\n",
        )
        .file(
            "/etc/backshot1/luks-unlock",
            format!("family=S\ngenerator=dracut\nlabel=mybig512\npath=/backshot1/keys/disk-passphrase\nfstype=xfs\nrenamed=home:{HOME_LUKS}:luks-{HOME_LUKS}\n"),
        )
        .file(
            "/etc/systemd/sleep.conf.d/90-backshot1.conf",
            "[Sleep]\nAllowHibernation=no\n",
        );
    let v = run(&t, true, runner);
    let l = Layout::from_json(v.clone()).unwrap();
    let args: Vec<String> = [
        "l.json".to_string(),
        "--key-file".into(),
        format!("luks-{ROOT_LUKS}=/root/disk-passphrase"),
        "--key-file".into(),
        format!("luks-{SWAP_LUKS}=/root/disk-passphrase"),
        "--key-file".into(),
        "home=/root/disk-passphrase".into(),
    ]
    .into();
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&args) else {
        unreachable!()
    };
    let b = commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            ..Mapping::default()
        },
    );
    (v, b)
}

/// The BackShot1-adopted system the A100 run restores: no problem; each
/// volume made and opened with its --key-file under crypttab's name, /home's
/// `home` (crypttab's now, not only gpt-auto's), and formatted and mounted
/// there; crypttab's drive key (PATH:LABEL=, a key on another device) gets
/// no keyslot from load and no key-file step; the plan has no word of
/// bs1-adopt's files (90-backshot1.conf, the 98backshot1-keydev module,
/// /etc/backshot1, the sleep drop-in): they come back as files with the
/// rest of the backup, and the boot stage's dracut reads them there.
#[test]
fn centos10_backshot1_adopted() {
    let (v, b) = centos_adopted_plan();
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let tab: Vec<(&str, &str, &str)> = arr(&v, &["storage", "crypttab"])
        .iter()
        .map(|e| (s(e, &["name"]), s(e, &["key_file"]), s(e, &["resolves_to"])))
        .collect();
    let (r, w) = (format!("luks-{ROOT_LUKS}"), format!("luks-{SWAP_LUKS}"));
    assert_eq!(
        tab,
        [
            (r.as_str(), BS1_KEY, "vda3"),
            (w.as_str(), BS1_KEY, "vda4"),
            ("home", BS1_KEY, "vda5")
        ]
    );
    for i in 0..3 {
        let o: Vec<&str> = arr(&v, &["storage", "crypttab", &i.to_string(), "options"])
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert_eq!(o.last(), Some(&"keyfile-timeout=30s"), "{o:?}");
        assert_eq!(o.first(), Some(&"discard"), "{o:?}");
    }
    let asm = stage(&b, Stage::Assemble);
    for (n, name) in [(3, r.as_str()), (4, w.as_str()), (5, "home")] {
        assert!(
            asm.lines().any(|l| l.starts_with("cryptsetup luksFormat ")
                && l.ends_with(&format!(" --key-file=/root/disk-passphrase /dev/vdb{n}"))),
            "vdb{n}: {asm}"
        );
        assert!(
            asm.contains(&format!(
                "cryptsetup open --key-file=/root/disk-passphrase --persistent --allow-discards /dev/vdb{n} {name}\n"
            )),
            "{name}: {asm}"
        );
    }
    assert!(!asm.contains(&format!("luks-{HOME_LUKS}")), "{asm}");
    let fmt = stage(&b, Stage::Format);
    assert!(
        fmt.lines().any(|l| l.starts_with("mkfs.xfs ")
            && l.contains(&format!("uuid={HOME_XFS},"))
            && l.ends_with(" /dev/mapper/home")),
        "{fmt}"
    );
    assert!(
        stage(&b, Stage::Mount)
            .contains("mount -t xfs -o defaults /dev/mapper/home /mnt/bko-target/home\n"),
        "{}",
        stage(&b, Stage::Mount)
    );
    let all = plan_text(&b);
    for no in [
        "luksAddKey",
        "--test-passphrase",
        "luksRemoveKey",
        "90-backshot1",
        "backshot1-keydev",
        "/etc/backshot1",
        "/backshot1/keys",
    ] {
        assert!(!all.contains(no), "{no}: {all}");
    }
    // The boot stage is the installer's system's: dracut for each kernel in
    // the chroot, where the restored dracut.conf.d and modules.d are.
    let bt = stage(&b, Stage::Boot);
    assert!(
        bt.contains(&format!(
            "chroot /mnt/bko-target sh -c {}\n",
            shell_quote(crate::load::commands::DRACUT_EACH_KERNEL_TAB)
        )),
        "{bt}"
    );
    assert_eq!(
        bt,
        stage(&centos_plan("home").1, Stage::Boot),
        "the boot stage as the installer's system's"
    );
    // A crypttab line dracut's image still lacks is said on the terminal;
    // with no crypttab the command is the plain one, and says nothing.
    assert_eq!(super::dracut_warns(&b), [true]);
    let mut none = v;
    none.at_mut(&["storage"])
        .unwrap()
        .put("crypttab", Value::Arr(Vec::new()));
    let none = plan(&none);
    assert_eq!(super::dracut_warns(&none), [false]);
    assert!(stage(&none, Stage::Boot).contains(&format!(
        "chroot /mnt/bko-target sh -c {}\n",
        shell_quote(crate::load::commands::DRACUT_EACH_KERNEL)
    )));
}
