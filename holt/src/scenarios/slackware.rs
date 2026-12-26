use super::{LINUX, MIB, arr, efi_load_option, put, run, s, set_at};
use crate::bootcode::samples as grub;
use crate::json::Value;
use crate::load::RUN_DIR;
use crate::parttable::ESP;
use crate::parttable::build::{GptSpec, mbr_entry, write_gpt};
use crate::probe::{ext, fat, misc};
use crate::sys::FakeRunner;
use crate::testutil::Tree;

const SLACK_KV: &str = "5.15.161";

/// Slackware 15.0's /etc/os-release (aaa_base-15.0).
const SLACK_OS_RELEASE: &str = "NAME=Slackware\nVERSION=\"15.0\"\nID=slackware\nVERSION_ID=15.0\nPRETTY_NAME=\"Slackware 15.0 x86_64\"\nANSI_COLOR=\"0;34\"\nCPE_NAME=\"cpe:/o:slackware:slackware_linux:15.0\"\nHOME_URL=\"http://slackware.com/\"\nVERSION_CODENAME=stable\n";

const SLACK_ESP: &str = "51ac0000-0000-4000-8000-000000000001";

/// What Slackware's installer leaves on both guests: os-release and
/// slackware-version, pkgtools' database (series a's loaders, mkinitrd and
/// kernels), sysvinit's rc.d (rc.M and rc.sshd on, rc.bind off), the huge
/// and generic kernels with /boot's links, their modules, and `fstab`.
fn slackware_common(t: &Tree, fstab: &str) {
    let k = SLACK_KV;
    t.file("/etc/os-release", SLACK_OS_RELEASE)
        .file("/etc/slackware-version", "Slackware 15.0\n")
        .file("/etc/fstab", format!("{fstab}/dev/fd0         /mnt/floppy      auto        noauto,owner     0   0\ndevpts           /dev/pts         devpts      gid=5,mode=620   0   0\nproc             /proc            proc        defaults         0   0\ntmpfs            /dev/shm         tmpfs       nosuid,nodev     0   0\n"))
        .file("/etc/inittab", "id:3:initdefault:\nsi:S:sysinit:/etc/rc.d/rc.S\nrc:2345:wait:/etc/rc.d/rc.M\n")
        .file("/sbin/init", "sysvinit")
        .file(&format!("/boot/vmlinuz-huge-{k}"), "huge kernel")
        .file(&format!("/boot/vmlinuz-generic-{k}"), "generic kernel")
        .file(&format!("/boot/System.map-huge-{k}"), "")
        .file(&format!("/boot/config-huge-{k}.x64"), "")
        .symlink("/boot/vmlinuz", &format!("vmlinuz-huge-{k}"))
        .symlink("/boot/vmlinuz-huge", &format!("vmlinuz-huge-{k}"))
        .symlink("/boot/vmlinuz-generic", &format!("vmlinuz-generic-{k}"))
        .dir(&format!("/lib/modules/{k}/kernel"))
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/sys/kernel/hostname", "darkstar\n");
    for f in ["rc.S", "rc.M", "rc.inet1", "rc.sshd", "rc.bind"] {
        t.file(&format!("/etc/rc.d/{f}"), "#!/bin/sh\n");
        let mode = if f == "rc.bind" { 0o644 } else { 0o755 };
        std::fs::set_permissions(
            t.p(&format!("/etc/rc.d/{f}")),
            <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(mode),
        )
        .unwrap();
    }
    for p in [
        "aaa_base-15.0-x86_64-3",
        "lilo-24.2-x86_64-6",
        "elilo-3.16-x86_64-6",
        "mkinitrd-1.4.11-x86_64-31",
        "kernel-huge-5.15.161-x86_64-1",
        "kernel-generic-5.15.161-x86_64-1",
        "kernel-modules-5.15.161-x86_64-1",
        "sysvinit-3.01-x86_64-1",
        "efibootmgr-17-x86_64-1",
        "grub-2.06-x86_64-5_slack15.0",
        "slackpkg-15.0.10-noarch-1",
        "e2fsprogs-1.46.5-x86_64-1",
        "xfsprogs-5.13.0-x86_64-3",
        "dosfstools-4.2-x86_64-1",
        "rpm-4.16.1.3-x86_64-3",
    ] {
        t.file(
            &format!("/var/lib/pkgtools/packages/{p}"),
            format!("PACKAGE NAME:     {p}\n"),
        );
    }
    // A full install's rpm (series ap) has its directory too.
    t.symlink("/var/log/packages", "../lib/pkgtools/packages")
        .dir("/var/lib/rpm");
}

/// The slackware15 guest (docs/design/slackware.md, decision 1), in small:
/// BIOS, MBR with vda1 swap and vda2 ext4 /, LILO's first stage in the MBR
/// and liloconfig's lilo.conf (boot=/dev/vda, the huge kernel by
/// /boot/vmlinuz, root by name), no initrd; fstab by device name.
pub(super) fn slackware15() -> Tree {
    slackware15_on("vda", "vda", 254)
}

/// `slackware15` on disk D (its partitions P1, P2: "vda" or "nvme0n1p"),
/// its devices numbered in major MAJOR, the command line's root= the
/// number lilo writes for P2 there.
fn slackware15_on(d: &str, p: &str, major: u32) -> Tree {
    let t = Tree::new(&if d == "vda" { "scn-slackware15".to_string() } else { format!("scn-slackware15-{d}") });
    let mut img = vec![0u8; 48 * MIB];
    img[..512].copy_from_slice(&crate::bootcode::samples::lilo_first_stage());
    img[440..444].copy_from_slice(&0x51ac_0015u32.to_le_bytes());
    mbr_entry(&mut img[..512], 0, 0, 0x82, 2048, 8192);
    mbr_entry(&mut img[..512], 1, 0x80, 0x83, 10240, 88064);
    put(&mut img, 2048, &misc::sample::swap(1024, ""));
    put(
        &mut img,
        10240,
        &ext::sample::image(
            0x4 | 0x8 | 0x10 | 0x20,
            0x2 | 0x40 | 0x80 | 0x200,
            0x1 | 0x2 | 0x400,
            "",
        ),
    );
    t.disk(d, &format!("{major}:0"), &img, 512)
        .partition(d, &format!("{p}1"), &format!("{major}:1"), 1, 2048, 8192, &img)
        .partition(d, &format!("{p}2"), &format!("{major}:2"), 2, 10240, 88064, &img)
        .file(&format!("/sys/block/{d}/device/model"), "")
        .file("/proc/self/mountinfo", format!("26 1 {major}:2 / / rw,relatime shared:1 - ext4 /dev/{p}2 rw\n"))
        .file("/proc/swaps", format!("Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/dev/{p}1                               partition\t4092\t\t0\t\t-2\n"))
        .file("/proc/cmdline", format!("BOOT_IMAGE=Linux ro root={:x} vt.default_utf8=0\n", (major << 8) | 2))
        .file(
            "/etc/lilo.conf",
            format!("# LILO configuration file\n# generated by 'liloconfig'\n#\n# Start LILO global section\n# Append any additional kernel parameters:\nappend=\" vt.default_utf8=0\"\nboot = /dev/{d}\n\n#compact        # faster, but won't work on all systems.\n\n# Standard menu.\nmessage = /boot/boot_message.txt\nprompt\ntimeout = 50\n# Override dangerous defaults that rewrite the partition table:\nchange-rules\n  reset\n# Normal VGA console\nvga = normal\n# End LILO global section\n# Linux bootable partition config begins\nimage = /boot/vmlinuz\n  root = /dev/{p}2\n  label = Linux\n  read-only\n# Linux bootable partition config ends\n"),
        )
        .file("/boot/map", "lilo map")
        .file("/boot/boot_message.txt", "Welcome to the LILO Boot Loader!\n");
    slackware_common(
        &t,
        &format!("/dev/{p}1        swap             swap        defaults         0   0\n/dev/{p}2        /                ext4        defaults         1   1\n"),
    );
    t
}

/// The slackware15-uefi guest, in small: GPT with vda1 the ESP at
/// /boot/efi, vda2 swap and vda3 XFS /; the generic kernel with mkinitrd's
/// /boot/initrd.gz (made by the command `mkinitrd_command_generator.sh`
/// gives); eliloconfig's EFI/Slackware (elilo.efi, elilo.conf, the kernel
/// and the initrd, copies of /boot's) and the guest's fallback copy of it
/// in EFI/BOOT; booted at the fallback path under blank NVRAM, as vm-run
/// boots it.
pub(super) fn slackware15_uefi() -> Tree {
    use crate::efi::GLOBAL;
    const SWAP: &str = "0657fd6d-a4ab-43c4-84e5-0933c84b4f4f";
    let t = Tree::new("scn-slackware15-uefi");
    let k = SLACK_KV;
    let mut img = vec![0u8; 48 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "51ac0000-0000-4000-8000-00000000d15c",
            parts: vec![
                (ESP, SLACK_ESP, 2048, 34815, 0, ""),
                (
                    SWAP,
                    "51ac0000-0000-4000-8000-000000000002",
                    34816,
                    43007,
                    0,
                    "",
                ),
                (
                    LINUX,
                    "51ac0000-0000-4000-8000-000000000003",
                    43008,
                    98270,
                    0,
                    "",
                ),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(32768, 0x51ac_0001, ""));
    put(&mut img, 34816, &misc::sample::swap(1024, ""));
    put(&mut img, 43008, &crate::probe::xfs::sample::image(""));
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let (elilo, kernel, initrd) = (
        vec![5u8; 300],
        b"generic kernel".to_vec(),
        b"mkinitrd's initrd".to_vec(),
    );
    let conf = "chooser=simple\ndelay=1\ntimeout=1\n#\nimage=vmlinuz\n        label=vmlinuz\n        initrd=initrd.gz\n        read-only\n        append=\"root=/dev/vda3 vga=normal ro\"\n";
    t.disk("vda", "254:0", &img, 512)
        .partition("vda", "vda1", "254:1", 1, 2048, 32768, &img)
        .partition("vda", "vda2", "254:2", 2, 34816, 8192, &img)
        .partition("vda", "vda3", "254:3", 3, 43008, 55263, &img)
        .file("/sys/block/vda/device/model", "")
        .symlink(&format!("/dev/disk/by-partuuid/{SLACK_ESP}"), "../../vda1")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("Boot0002"), efi_load_option("UEFI Misc Device", 1, 2048, 32768, SLACK_ESP, "\\EFI\\BOOT\\BOOTX64.EFI"))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 2, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 2, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file("/proc/self/mountinfo", "26 1 254:3 / / rw,relatime shared:1 - xfs /dev/vda3 rw,attr2,inode64\n27 26 254:1 / /boot/efi rw,relatime shared:2 - vfat /dev/vda1 rw,fmask=0022,dmask=0022\n")
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n/dev/vda2                               partition\t4092\t\t0\t\t-2\n")
        .file("/proc/cmdline", "BOOT_IMAGE=vmlinuz root=/dev/vda3 vga=normal ro\n")
        .file(crate::boot::ELILO_EFI, &elilo)
        .file(&format!("/boot/vmlinuz-generic-{k}"), &kernel)
        .file("/boot/initrd.gz", &initrd)
        .file("/boot/initrd-tree/command_line", format!("/sbin/mkinitrd -c -k {k} -f xfs -r /dev/vda3 -m xfs -u -o /boot/initrd.gz\n"))
        .file("/boot/initrd-tree/init", "#!/bin/ash\n");
    for d in ["Slackware", "BOOT"] {
        let efi = if d == "BOOT" {
            "BOOTX64.EFI"
        } else {
            "elilo.efi"
        };
        t.file(&format!("/boot/efi/EFI/{d}/{efi}"), &elilo)
            .file(&format!("/boot/efi/EFI/{d}/elilo.conf"), conf)
            .file(&format!("/boot/efi/EFI/{d}/vmlinuz"), &kernel)
            .file(&format!("/boot/efi/EFI/{d}/initrd.gz"), &initrd);
    }
    slackware_common(
        &t,
        "/dev/vda2        swap             swap        defaults         0   0\n/dev/vda3        /                xfs         defaults         1   1\n/dev/vda1        /boot/efi        vfat        defaults         1   0\n",
    );
    // The generic kernel is /boot/vmlinuz here (eliloconfig copied it).
    std::fs::remove_file(t.p("/boot/vmlinuz")).unwrap();
    t.symlink("/boot/vmlinuz", &format!("vmlinuz-generic-{k}"));
    t
}

/// A Slackware plan: the source disk vda going to `to`, with load's `args`.
fn slackware_plan(t: &Tree, to: &str, args: &[&str]) -> (Value, crate::load::commands::Built) {
    slackware_plan_map(t, &[("vda", to)], args)
}

/// A Slackware plan with each (source disk, target disk) of `pairs`.
fn slackware_plan_map(
    t: &Tree,
    pairs: &[(&str, &str)],
    args: &[&str],
) -> (Value, crate::load::commands::Built) {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let v = run(t, true, FakeRunner::default());
    let l = Layout::from_json(v.clone()).unwrap();
    let mut a = vec!["l.json".to_string()];
    a.extend(args.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    // --reformat: the layout every stage works from, as load::run edits it.
    let l = crate::load::reformat::edited(&l, &o.reformats).unwrap_or(l);
    (
        v,
        commands::build(
            &l,
            &o,
            &Mapping {
                pairs: pairs
                    .iter()
                    .map(|(s, t)| (s.to_string(), t.to_string()))
                    .collect(),
                ..Mapping::default()
            },
        ),
    )
}

/// slackware15 read back and planned (docs/design/slackware.md, S2):
/// pkgtools' packages, LILO from the MBR's first stage and lilo.conf, no
/// initrd, slackware-rc; fstab's /dev/vda2 resolved to vda2 and mounted as
/// the target's.  load runs lilo -t, then lilo, after the (empty) initrd
/// step; no GRUB, nothing for an initramfs; the device names are a note
/// on disks with the same names, a problem on others.
#[test]
fn slackware15_guest() {
    use crate::load::{Stage, commands::Cmd};
    let (v, b) = slackware_plan(&slackware15(), "vda", &[]);
    assert_eq!(s(&v, &["os", "id"]), "slackware");
    assert_eq!(s(&v, &["os", "version_id"]), "15.0");
    assert_eq!(s(&v, &["firmware", "mode"]), "bios");
    assert_eq!(
        s(&v, &["storage", "disks", "0", "boot_code", "kind"]),
        "lilo"
    );
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "lilo");
    assert_eq!(s(l, &["package"]), "lilo");
    for (p, ver) in [
        ("lilo", "24.2-6"),
        ("elilo", "3.16-6"),
        ("mkinitrd", "1.4.11-31"),
        ("kernel-huge", "5.15.161-1"),
        ("kernel-modules", "5.15.161-1"),
        ("slackpkg", "15.0.10-1"),
        ("grub", "2.06-5_slack15.0"),
    ] {
        assert_eq!(s(&v, &["boot", "packages", p]), ver, "{p}");
    }
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "none");
    assert!(
        arr(&v, &["boot", "initramfs", "evidence"])
            .iter()
            .any(|e| e.as_str() == Some("no /boot/initrd.gz"))
    );
    assert!(v.at(&["boot", "initramfs", "mkinitrd"]).is_none());
    let lilo = v.at(&["boot", "lilo"]).unwrap();
    assert_eq!(s(lilo, &["conf"]), "/etc/lilo.conf");
    assert_eq!(s(lilo, &["boot"]), "/dev/vda");
    assert_eq!(s(lilo, &["append"]), " vt.default_utf8=0");
    assert_eq!(s(lilo, &["images", "0", "path"]), "/boot/vmlinuz");
    assert_eq!(s(lilo, &["images", "0", "root"]), "/dev/vda2");
    assert_eq!(s(lilo, &["images", "0", "label"]), "Linux");
    assert_eq!(
        lilo.at(&["images", "0", "exists"]),
        Some(&Value::Bool(true))
    );
    assert_eq!(lilo.get("map_exists"), Some(&Value::Bool(true)));
    assert!(v.at(&["boot", "elilo"]).is_none());
    let sl = v.at(&["boot", "slackware"]).unwrap();
    assert_eq!(s(sl, &["version"]), "Slackware 15.0");
    assert_eq!(s(sl, &["init"]), "slackware-rc");
    let rc: Vec<&str> = arr(sl, &["rc_enabled"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert_eq!(rc, ["rc.M", "rc.S", "rc.inet1", "rc.sshd"]);
    let ks: Vec<(&str, &str)> = arr(sl, &["kernels"])
        .iter()
        .map(|k| (s(k, &["flavor"]), s(k, &["version"])))
        .collect();
    assert_eq!(ks, [("generic", SLACK_KV), ("huge", SLACK_KV)]);
    assert_eq!(s(sl, &["links", "/boot/vmlinuz"]), "vmlinuz-huge-5.15.161");
    assert_eq!(s(&v, &["storage", "fstab", "0", "resolves_to"]), "vda1");
    assert_eq!(s(&v, &["storage", "fstab", "1", "resolves_to"]), "vda2");
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));

    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let m: String = b.stage(Stage::Mount).iter().map(Cmd::shell).collect();
    assert!(
        m.contains("mount -t ext4 -o defaults /dev/vda2 /mnt/bko-target\n"),
        "{m}"
    );
    let f: String = b.stage(Stage::Format).iter().map(Cmd::shell).collect();
    assert!(f.contains("mke2fs ") && f.contains("mkswap "), "{f}");
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    // lilo runs on a copy of lilo.conf that gives lilo root= as the
    // source's number for it (the source's command line's root=fe02; lilo
    // would write /dev/vda2 as the rescue kernel's 254:2), then the copy
    // goes; the restored lilo.conf isn't written.  The source's line, from
    // a stock lilo.conf, has no root= by name, so the copy adds none: the
    // map gives the restored kernel the source's line.  -S /dev/null: no
    // /boot/boot.NNNN backup.
    let c = bt
        .find("cat > /mnt/bko-target/etc/lilo.conf.bko-holt <<'EOF'\n")
        .expect(&bt);
    let t = bt
        .find("chroot /mnt/bko-target lilo -C /etc/lilo.conf.bko-holt -S /dev/null -t -v\n")
        .expect(&bt);
    let w = bt
        .find("chroot /mnt/bko-target lilo -C /etc/lilo.conf.bko-holt -S /dev/null -v\n")
        .expect(&bt);
    let r = bt
        .find("rm -f /mnt/bko-target/etc/lilo.conf.bko-holt\n")
        .expect(&bt);
    assert!(c < t && t < w && w < r, "{bt}");
    // The copy is 0600 when written: lilo.conf can hold password=.
    assert!(
        b.stage(Stage::Boot).iter().any(|c| c.write.as_deref()
            == Some("/mnt/bko-target/etc/lilo.conf.bko-holt")
            && c.private),
        "{bt}"
    );
    assert!(bt.contains("\nimage=\"/boot/vmlinuz\"\n  root=\"0xfe02\"\n  label=\"Linux\"\n  read-only\nEOF\n"), "{bt}");
    assert!(bt.contains("with root= as the device number the source's map has (Linux's root=/dev/vda2 as 0xfe02)"), "{bt}");
    assert!(bt.contains("and with no root= by name added to append= where the source's command line has none (Linux: root=/dev/vda2)"), "{bt}");
    assert!(!bt.contains("root= by name at the end of append="), "{bt}");
    assert!(bt.contains("\nappend=\" vt.default_utf8=0\"\nboot=\"/dev/vda\"\nmessage=\"/boot/boot_message.txt\"\nprompt\ntimeout=\"50\"\nchange-rules\nreset\nvga=\"normal\"\nimage="), "{bt}");
    assert!(
        !bt.contains("cat > /mnt/bko-target/etc/lilo.conf <<") && !bt.contains("lilo -t -v\n"),
        "{bt}"
    );
    assert!(
        !bt.contains("grub-")
            && !bt.contains("mkinitrd")
            && !bt.contains("update-initramfs")
            && !bt.contains("dracut")
            && !bt.contains("efibootmgr"),
        "{bt}"
    );
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("Slackware: no initrd")),
        "{:?}",
        b.notes
    );
    assert!(b.notes.iter().any(|n| n.starts_with("Slackware: lilo.conf, elilo.conf and fstab name devices by their kernel names (/dev/vda, /dev/vda2, /dev/vda1)")), "{:?}", b.notes);

    // Onto vdb, the rescue's own disk being vda (HoltTest2's rig): vdb is
    // the target's first vd disk, so it boots as vda, and the names hold
    // (decision 5, option (d)).  lilo, run in the rescue, is given vdb.
    let (_, b) = slackware_plan(&slackware15(), "vdb", &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(b.notes.iter().any(|n| n.starts_with("Slackware: lilo.conf, elilo.conf and fstab name devices by their kernel names (/dev/vda, /dev/vda2, /dev/vda1), which the target's disks have at boot")), "{:?}", b.notes);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        bt.contains("\nboot=\"/dev/vdb\"\n") && !bt.contains("boot=\"/dev/vda\""),
        "{bt}"
    );
    assert!(bt.contains("\nimage=\"/boot/vmlinuz\"\n  root=\"0xfe02\"\n  label=\"Linux\"\n  read-only\nEOF\n"), "{bt}");
    assert!(bt.contains("# LILO: /etc/lilo.conf copied with the target's disks by the names the rescue gives them (boot=/dev/vda as /dev/vdb): "), "{bt}");
    assert!(bt.contains("and with root= as the device number the source's map has (Linux's root=/dev/vda2 as 0xfe02)"), "{bt}");
    // A source whose line has root= by name too (the test guests'
    // bootstrap runs lilo once with it, as the corpus's slackware15 has
    // it): the copy adds it again, and the map gives the source's line.
    let t = slackware15();
    t.file(
        "/proc/cmdline",
        "BOOT_IMAGE=Linux ro root=fe02 vt.default_utf8=0 root=/dev/vda2\n",
    );
    let bt: String = slackware_plan(&t, "vdb", &[])
        .1
        .stage(Stage::Boot)
        .iter()
        .map(Cmd::shell)
        .collect();
    assert!(bt.contains("\nimage=\"/boot/vmlinuz\"\n  root=\"0xfe02\"\n  label=\"Linux\"\n  read-only\n  append=\" vt.default_utf8=0 root=/dev/vda2\"\nEOF\n"), "{bt}");
    assert!(bt.contains("# LILO: /etc/lilo.conf copied with root= by name at the end of append= (Linux: root=/dev/vda2): "), "{bt}");
    assert!(bt.contains("and with the target's disks by the names the rescue gives them (boot=/dev/vda as /dev/vdb)"), "{bt}");
    assert!(bt.contains("and with root= as the device number the source's map has (Linux's root=/dev/vda2 as 0xfe02)"), "{bt}");
    assert!(!bt.contains("where the source's command line has none"), "{bt}");
    // The source's command line's number wins over the source kernel's
    // (its devno, 254:2 here): lilo ran under another kernel there.
    let t = slackware15();
    t.file(
        "/proc/cmdline",
        "BOOT_IMAGE=Linux ro root=fd02 vt.default_utf8=0\n",
    );
    let bt: String = slackware_plan(&t, "vdb", &[])
        .1
        .stage(Stage::Boot)
        .iter()
        .map(Cmd::shell)
        .collect();
    assert!(bt.contains("\n  root=\"0xfd02\"\n  label=\"Linux\"\n  read-only\nEOF\n"), "{bt}");
    // With no image of BOOT_IMAGE's label, the devno's, and root= by name:
    // the source's line for that image isn't known.
    t.file(
        "/proc/cmdline",
        "BOOT_IMAGE=Old ro root=fd02 vt.default_utf8=0\n",
    );
    let bt: String = slackware_plan(&t, "vdb", &[])
        .1
        .stage(Stage::Boot)
        .iter()
        .map(Cmd::shell)
        .collect();
    assert!(bt.contains("\n  root=\"0xfe02\"\n  label=\"Linux\"\n  read-only\n  append=\" vt.default_utf8=0 root=/dev/vda2\"\nEOF\n"), "{bt}");
    // A line whose number isn't the device lilo.conf's root= names now
    // (root= moved and lilo run again, the dump taken before the reboot:
    // another minor, or a fixed major that isn't the dump's): root= by
    // name, as the source's next boot would find / by lilo.conf's root=.
    for line in [
        "BOOT_IMAGE=Linux ro root=fe01 vt.default_utf8=0\n",
        "BOOT_IMAGE=Linux ro root=802 vt.default_utf8=0\n",
    ] {
        t.file("/proc/cmdline", line);
        let bt: String = slackware_plan(&t, "vdb", &[])
            .1
            .stage(Stage::Boot)
            .iter()
            .map(Cmd::shell)
            .collect();
        assert!(bt.contains("\n  label=\"Linux\"\n  read-only\n  append=\" vt.default_utf8=0 root=/dev/vda2\"\nEOF\n"), "{line}: {bt}");
        assert!(!bt.contains("where the source's command line has none"), "{line}: {bt}");
    }
    assert!(
        !b.stage(Stage::Boot)
            .iter()
            .any(|c| c.write.as_deref() == Some("/mnt/bko-target/etc/lilo.conf")),
        "{bt}"
    );
    assert!(
        !b.stage(Stage::Boot)
            .iter()
            .any(|c| c.write.as_deref() == Some("/mnt/bko-target/etc/fstab")),
        "{bt}"
    );

    // Onto an NVMe disk: another driver class, so every name is refused.
    let (_, b) = slackware_plan(&slackware15(), "nvme0n1", &[]);
    for want in [
        "/etc/lilo.conf's boot= names /dev/vda, which is /dev/nvme0n1 here, on a disk of the nvme class, where the source's was of the vd class, so the restored kernel will call it /dev/nvme0n1, not /dev/vda",
        "/etc/lilo.conf's root= names /dev/vda2, which is /dev/nvme0n1p2 here",
        "fstab's / names /dev/vda2",
        "fstab's swap names /dev/vda1, which is /dev/nvme0n1p1 here",
    ] {
        assert!(
            b.problems.iter().any(|p| p.contains(want)),
            "{want}: {:?}",
            b.problems
        );
    }
    assert!(b.problems.iter().all(|p| p.ends_with("restore onto vd disks in the source's order (a future opt-in to rewrite them, --rename-devices, isn't built)")), "{:?}", b.problems);
    assert_eq!(b.problems.len(), 4, "{:?}", b.problems);

    // LILO in a partition's boot sector: refused by name.
    let t = slackware15();
    let conf = std::fs::read_to_string(t.p("/etc/lilo.conf")).unwrap();
    t.file(
        "/etc/lilo.conf",
        conf.replace("boot = /dev/vda\n", "boot = /dev/vda2\n"),
    );
    let (_, b) = slackware_plan(&t, "vda", &[]);
    assert!(b.problems.iter().any(|p| p.starts_with("LILO: /etc/lilo.conf has boot=/dev/vda2, partition vda2: LILO in a partition's boot sector")), "{:?}", b.problems);
}

/// slackware15 with a second disk, vdb1 ext4 at /data by name, and LILO's
/// disk= for vda (decision 5, option (d)).
fn slackware15_two_disks() -> Tree {
    let t = slackware15();
    let mut img = vec![0u8; 16 * MIB];
    img[440..444].copy_from_slice(&0x51ac_0016u32.to_le_bytes());
    mbr_entry(&mut img[..512], 0, 0, 0x83, 2048, 30720);
    put(
        &mut img,
        2048,
        &ext::sample::image(
            0x4 | 0x8 | 0x10 | 0x20,
            0x2 | 0x40 | 0x80 | 0x200,
            0x1 | 0x2 | 0x400,
            "",
        ),
    );
    t.disk("vdb", "254:16", &img, 512)
        .partition("vdb", "vdb1", "254:17", 1, 2048, 30720, &img)
        .file("/sys/block/vdb/device/model", "");
    let mi = std::fs::read_to_string(t.p("/proc/self/mountinfo")).unwrap();
    t.file(
        "/proc/self/mountinfo",
        format!("{mi}27 26 254:17 / /data rw,relatime shared:2 - ext4 /dev/vdb1 rw\n"),
    );
    let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap();
    t.file(
        "/etc/fstab",
        format!("{fstab}/dev/vdb1        /data            ext4        defaults         1   2\n"),
    );
    let conf = std::fs::read_to_string(t.p("/etc/lilo.conf")).unwrap();
    t.file(
        "/etc/lilo.conf",
        conf.replace(
            "boot = /dev/vda\n",
            "boot = /dev/vda\ndisk = /dev/vda\n  bios = 0x80\n",
        ),
    );
    t
}

/// slackware15 on an NVMe disk, the command line lilo's stock one with
/// root=10302 (259:2, the dump's devno for nvme0n1p2): the copy still adds
/// root= by name, as the extended major's minors (BLOCK_EXT_MAJOR) are
/// handed out in discovery order and the number may name another device
/// on the restored machine (a second NVMe found first).
#[test]
fn slackware15_nvme_keeps_root_by_name() {
    use crate::load::{Stage, commands::Cmd};
    let t = slackware15_on("nvme0n1", "nvme0n1p", 259);
    let (v, b) = slackware_plan_map(&t, &[("nvme0n1", "nvme0n1")], &[]);
    assert_eq!(s(&v, &["boot", "cmdline", "raw"]), "BOOT_IMAGE=Linux ro root=10302 vt.default_utf8=0");
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(bt.contains("\nimage=\"/boot/vmlinuz\"\n  root=\"0x10302\"\n  label=\"Linux\"\n  read-only\n  append=\" vt.default_utf8=0 root=/dev/nvme0n1p2\"\nEOF\n"), "{bt}");
    assert!(!bt.contains("where the source's command line has none"), "{bt}");
}

/// Decision 5, option (d), on two disks: a name holds when its target is
/// the same kind of disk in the same place among the target's, the
/// rescue's own disk (vda here, never a target) left out.  vda, vdb onto
/// vdb, vdc: they boot as vda, vdb, so no problem, and lilo in the rescue
/// is given vdb for boot= and disk=.  Swapped (vda onto vdc, vdb onto vdb):
/// they boot as each other's names, refused.
#[test]
fn slackware15_device_names_at_boot() {
    use crate::load::{Stage, commands::Cmd};
    let t = slackware15_two_disks();
    let (v, b) = slackware_plan_map(&t, &[("vda", "vdb"), ("vdb", "vdc")], &[]);
    assert_eq!(arr(&v, &["storage", "disks"]).len(), 2);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(b.notes.iter().any(|n| n.contains("kernel names (/dev/vda, /dev/vda2, /dev/vda1, /dev/vdb1), which the target's disks have at boot")), "{:?}", b.notes);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        bt.contains("\nboot=\"/dev/vdb\"\ndisk=\"/dev/vdb\"\nbios=\"0x80\"\n"),
        "{bt}"
    );
    assert!(
        bt.contains("boot=/dev/vda as /dev/vdb, disk=/dev/vda as /dev/vdb"),
        "{bt}"
    );
    // The source's line is lilo's stock one: no root= by name added.
    assert!(
        bt.contains("  root=\"0xfe02\"\n")
            && !bt.contains("append=\" vt.default_utf8=0 root=/dev/vda2\""),
        "{bt}"
    );
    let m: String = b.stage(Stage::Mount).iter().map(Cmd::shell).collect();
    assert!(m.contains("/dev/vdc1 /mnt/bko-target/data\n"), "{m}");

    // Swapped: vdb boots as vda and vdc as vdb.
    let (_, b) = slackware_plan_map(&t, &[("vda", "vdc"), ("vdb", "vdb")], &[]);
    for want in [
        "Slackware: fstab's / names /dev/vda2, which is /dev/vdc2 here, on the second of the target's vd disks (the rescue's own disk and any that isn't a target left out), where the source's was the first, so the restored kernel will call it /dev/vdb2, not /dev/vda2",
        "Slackware: fstab's /data names /dev/vdb1, which is /dev/vdb1 here, on the first of the target's vd disks (the rescue's own disk and any that isn't a target left out), where the source's was the second, so the restored kernel will call it /dev/vda1, not /dev/vdb1",
        "Slackware: /etc/lilo.conf's disk= names /dev/vda, which is /dev/vdc here",
        "Slackware: /etc/lilo.conf's root= names /dev/vda2, which is /dev/vdc2 here",
    ] {
        assert!(
            b.problems.iter().any(|p| p.starts_with(want)),
            "{want}: {:?}",
            b.problems
        );
    }
    assert_eq!(b.problems.len(), 6, "{:?}", b.problems);

    // The source's names exactly (vda, vdb onto vda, vdb): the plain lilo.
    let (_, b) = slackware_plan_map(&t, &[("vda", "vda"), ("vdb", "vdb")], &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        bt.contains("\nboot=\"/dev/vda\"\ndisk=\"/dev/vda\"\nbios=\"0x80\"\n")
            && !bt.contains("the names the rescue gives them"),
        "{bt}"
    );
}

/// ELILO under option (d): onto vdb (the rescue's vda left out), nothing
/// is refused and elilo.conf's append= root= is never rewritten: nothing
/// is written to the ESP's elilo.conf.
#[test]
fn slackware15_uefi_device_names_at_boot() {
    use crate::load::{Stage, commands::Cmd};
    let (_, b) = slackware_plan(&slackware15_uefi(), "vdb", &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        b.notes.iter().any(|n| n.contains(
            "kernel names (/dev/vda3, /dev/vda2, /dev/vda1), which the target's disks have at boot"
        )),
        "{:?}",
        b.notes
    );
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        !bt.contains("elilo.conf")
            && !bt.contains("/dev/vdb3")
            && !b.stage(Stage::Boot).iter().any(|c| c
                .write
                .as_deref()
                .is_some_and(|w| w.ends_with("elilo.conf"))),
        "{bt}"
    );
    // vda3 boots as vda3: the restored initrd stays.
    assert!(
        !bt.contains("mkinitrd")
            && b.notes.iter().any(|n| n.starts_with(
                "Slackware: mkinitrd's /boot/initrd.gz came back as the source made it"
            )),
        "{bt}"
    );
}

/// An other= section (a boot sector lilo chain-loads) with its table=:
/// lilo opens both in the rescue, so onto vdb the copy names them as the
/// rescue does, and they are judged by their names at boot like boot=:
/// onto an `NVMe` disk, refused.
#[test]
fn slackware15_lilo_other() {
    use crate::load::{Stage, commands::Cmd};
    let t = slackware15();
    let conf = std::fs::read_to_string(t.p("/etc/lilo.conf")).unwrap();
    t.file(
        "/etc/lilo.conf",
        format!("{conf}other = /dev/vda1\n  label = Other\n  table = /dev/vda\n"),
    );
    let (_, b) = slackware_plan(&t, "vdb", &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        bt.contains("\nother=\"/dev/vdb1\"\n  label=\"Other\"\n  table=\"/dev/vdb\"\nEOF\n"),
        "{bt}"
    );
    assert!(bt.contains("(Other's other=/dev/vda1 as /dev/vdb1, Other's table=/dev/vda as /dev/vdb, boot=/dev/vda as /dev/vdb)"), "{bt}");
    let (_, b) = slackware_plan(&t, "nvme0n1", &[]);
    for want in [
        "Slackware: /etc/lilo.conf's other= names /dev/vda1, which is /dev/nvme0n1p1 here, on a disk of the nvme class",
        "Slackware: /etc/lilo.conf's table= names /dev/vda, which is /dev/nvme0n1 here, on a disk of the nvme class",
    ] {
        assert!(
            b.problems.iter().any(|p| p.starts_with(want)),
            "{want}: {:?}",
            b.problems
        );
    }
    assert_eq!(b.problems.len(), 6, "{:?}", b.problems);
}

/// LILO's boot= and disk= by a link (/dev/disk/by-id/...): lilo would
/// resolve it on the rescue machine, perhaps to the source's disk, so it
/// is refused.
#[test]
fn slackware15_lilo_links() {
    let t = slackware15();
    let conf = std::fs::read_to_string(t.p("/etc/lilo.conf")).unwrap();
    t.file(
        "/etc/lilo.conf",
        conf.replace(
            "boot = /dev/vda\n",
            "boot = /dev/disk/by-id/virtio-src\ndisk = /dev/disk/by-id/virtio-src bios=0x80\n",
        ),
    );
    let (_, b) = slackware_plan(&t, "vda", &[]);
    for n in [
        "boot=/dev/disk/by-id/virtio-src",
        "disk=/dev/disk/by-id/virtio-src",
    ] {
        assert!(
            b.problems.iter().any(|p| p.starts_with(&format!(
                "LILO: /etc/lilo.conf has {n}, not a kernel device name"
            ))),
            "{n}: {:?}",
            b.problems
        );
    }
}

/// Slackware's stock fstab line `/dev/fd0 /mnt/floppy auto noauto,owner`
/// on a source with a floppy drive (fd0 an `other_device`, the line
/// resolved): noauto, on no disk of the source's, so no Problem, only the
/// mount stage's note; without noauto it would be mounted at boot, and it
/// is refused.  The vda lines are a note on disks with the same names.
#[test]
fn slackware15_fstab_floppy() {
    let t = slackware15();
    t.disk("fd0", "2:0", &[0u8; 4096], 512);
    let (v, b) = slackware_plan(&t, "vda", &[]);
    assert_eq!(s(&v, &["storage", "fstab", "2", "file"]), "/mnt/floppy");
    assert_eq!(s(&v, &["storage", "fstab", "2", "resolves_to"]), "fd0");
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        b.notes
            .iter()
            .any(|n| n == "fstab's /mnt/floppy is on fd0, which isn't restored"),
        "{:?}",
        b.notes
    );
    assert!(b.notes.iter().any(|n| n.starts_with("Slackware: lilo.conf, elilo.conf and fstab name devices by their kernel names (/dev/vda, /dev/vda2, /dev/vda1)")), "{:?}", b.notes);

    let fstab = std::fs::read_to_string(t.p("/etc/fstab")).unwrap();
    t.file("/etc/fstab", fstab.replace("noauto,owner", "owner"));
    let (_, b) = slackware_plan(&t, "vda", &[]);
    assert_eq!(
        b.problems,
        [
            "Slackware: fstab's /mnt/floppy names /dev/fd0, which isn't on the layout's disks, so the restored system couldn't find it at boot"
        ],
        "{:?}",
        b.problems
    );
}

/// mkinitrd with -C (LUKS, out of scope) is refused by name, as is a root
/// on /dev/mapper; -h's resume device is checked as -r's root is.
#[test]
fn slackware15_uefi_mkinitrd_refusals() {
    use crate::load::{Stage, commands::Cmd};
    let t = slackware15_uefi();
    t.file("/boot/initrd-tree/command_line", "/sbin/mkinitrd -c -k 5.15.161 -f xfs -r /dev/mapper/cryptroot -C /dev/vda3 -m xfs -u -o /boot/initrd.gz\n");
    let (_, b) = slackware_plan(&t, "vda", &[]);
    assert!(
        b.problems.iter().any(|p| p.starts_with(
            "Slackware: mkinitrd's initrd unlocks LUKS (-C /dev/vda3, root /dev/mapper/cryptroot)"
        )),
        "{:?}",
        b.problems
    );
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(!bt.contains("chroot /mnt/bko-target mkinitrd"), "{bt}");
    t.file("/boot/initrd-tree/command_line", "/sbin/mkinitrd -c -k 5.15.161 -f xfs -r /dev/mapper/cryptroot -m xfs -u -o /boot/initrd.gz\n");
    let (_, b) = slackware_plan(&t, "vda", &[]);
    assert!(
        b.problems
            .iter()
            .any(|p| p.starts_with("Slackware: mkinitrd's initrd unlocks LUKS")),
        "{:?}",
        b.problems
    );
    // Resume from swap: the name kept is a note; another is a problem.
    t.file("/boot/initrd-tree/command_line", "/sbin/mkinitrd -c -k 5.15.161 -f xfs -r /dev/vda3 -h /dev/vda2 -m xfs -u -o /boot/initrd.gz\n");
    let (v, b) = slackware_plan(&t, "vda", &[]);
    assert_eq!(
        s(&v, &["boot", "initramfs", "mkinitrd", "resumedev"]),
        "/dev/vda2"
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let (_, b) = slackware_plan(&t, "nvme0n1", &[]);
    assert!(b.problems.iter().any(|p| p.contains("mkinitrd's -h (the initrd's resume device) names /dev/vda2, which is /dev/nvme0n1p2 here")), "{:?}", b.problems);
}

/// GRUB on Slackware (decision 3): the generic BIOS arm, grub-install and
/// grub-mkconfig (not update-grub), with no guest.
#[test]
fn slackware15_grub() {
    use crate::load::{Stage, commands::Cmd};
    let t = slackware15();
    let mut img = std::fs::read(t.p("/dev/vda")).unwrap();
    img[..440].copy_from_slice(&grub::grub2_boot_img(1)[..440]);
    put(&mut img, 1, &grub::grub2_diskboot_img());
    std::fs::write(t.p("/dev/vda"), &img).unwrap();
    std::fs::remove_file(t.p("/etc/lilo.conf")).unwrap();
    t.file("/boot/grub/i386-pc/normal.mod", "x").file(
        "/boot/grub/grub.cfg",
        "menuentry 'Slackware 15.0' {\n\tlinux\t/boot/vmlinuz root=/dev/vda2 ro\n}\n",
    );
    let (v, b) = slackware_plan(&t, "vda", &[]);
    assert_eq!(s(&v, &["boot", "loader", "name"]), "grub");
    assert!(v.at(&["boot", "lilo"]).is_none());
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        bt.contains("chroot /mnt/bko-target grub-install --target=i386-pc /dev/vda\n")
            && bt.contains(
                "chroot /mnt/bko-target env LANG=C grub-mkconfig -o /boot/grub/grub.cfg\n"
            ),
        "{bt}"
    );
    assert!(!bt.contains("lilo") && !bt.contains("update-grub"), "{bt}");
}

/// --reformat /=TYPE of slackware15-uefi (docs/design/slackware.md): the
/// restored initrd mounts / as xfs, so it is made again by the source's own
/// command with -f and xfs's place in -m the new type's, and nothing else
/// changed; rewrite runs before it (fstab), the ESP's copies are the new
/// image, and rewrite --check reads the images back last.  What load can't
/// make again for the new type is refused at plan time.
#[test]
fn slackware15_uefi_reformat() {
    use crate::load::{Stage, commands::Cmd};
    let k = SLACK_KV;
    for to in ["ext4", "btrfs"] {
        let t = slackware15_uefi();
        t.file(
            "/var/lib/pkgtools/packages/btrfs-progs-5.16-x86_64-1",
            "PACKAGE NAME:     btrfs-progs-5.16-x86_64-1\n",
        );
        let arg = format!("/={to}");
        let (_, b) = slackware_plan(&t, "vda", &["--reformat", &arg]);
        assert!(b.problems.is_empty(), "{to}: {:?}", b.problems);
        let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
        let rw = bt
            .find(&format!(
                " rewrite l.json /mnt/bko-target --reformat /={to}\n"
            ))
            .expect(&bt);
        let mk = bt.find(&format!("chroot /mnt/bko-target mkinitrd -c -k {k} -f {to} -r /dev/vda3 -m {to} -u -o /boot/initrd.gz\n")).expect(&bt);
        assert!(bt.contains(&format!("for kernel {k}, with --reformat's / as {to}: -f {to}, and {to} for xfs in -m; made again because --reformat makes / {to}, and the initrd mounts it as xfs (its -f) with xfs's module\n")), "{bt}");
        let esp = bt.find("cp /mnt/bko-target/boot/initrd.gz /mnt/bko-target/boot/efi/EFI/Slackware/initrd.gz\n").expect(&bt);
        let check = bt
            .find(&format!(
                " rewrite l.json /mnt/bko-target --check --reformat /={to}\n"
            ))
            .expect(&bt);
        assert!(rw < mk && mk < esp && esp < check, "{bt}");
        assert_eq!(bt.matches("mkinitrd -c").count(), 1, "{bt}");
    }
    // The source's other modules and options stay as they were.
    let t = slackware15_uefi();
    t.file("/boot/initrd-tree/command_line", format!("/sbin/mkinitrd -c -k {k} -f xfs -r /dev/vda3 -m virtio_blk:virtio_pci:xfs -u -w 2 -o /boot/initrd.gz\n"));
    let bt: String = slackware_plan(&t, "vda", &["--reformat", "/=ext4"])
        .1
        .stage(Stage::Boot)
        .iter()
        .map(Cmd::shell)
        .collect();
    assert!(bt.contains(&format!("chroot /mnt/bko-target mkinitrd -c -k {k} -f ext4 -r /dev/vda3 -m virtio_blk:virtio_pci:ext4 -u -w 2 -o /boot/initrd.gz\n")), "{bt}");
    // Refused: mkinitrd -F (its /etc/mkinitrd.conf names the old type), and
    // an elilo.conf append= with rootfstype= (not rewritten).
    let t = slackware15_uefi();
    t.file(
        "/boot/initrd-tree/command_line",
        format!("/sbin/mkinitrd -F -k {k}\n"),
    )
    .file(
        "/etc/mkinitrd.conf",
        "ROOTFS=\"xfs\"\nMODULE_LIST=\"xfs\"\n",
    );
    let b = slackware_plan(&t, "vda", &["--reformat", "/=ext4"]).1;
    assert!(b.problems.iter().any(|p| p.contains("--reformat /=ext4: Slackware's initrd has to be made again for the new type, and its command (mkinitrd -F) reads /etc/mkinitrd.conf")), "{:?}", b.problems);
    let t = slackware15_uefi();
    let conf = "image=vmlinuz\n        label=vmlinuz\n        initrd=initrd.gz\n        read-only\n        append=\"root=/dev/vda3 rootfstype=xfs ro\"\n";
    t.file("/boot/efi/EFI/Slackware/elilo.conf", conf);
    let b = slackware_plan(&t, "vda", &["--reformat", "/=ext4"]).1;
    assert!(
        b.problems.iter().any(|p| p.contains(
            "--reformat /=ext4: EFI/Slackware/elilo.conf's append= gives the kernel rootfstype=xfs"
        )),
        "{:?}",
        b.problems
    );
    // Without --reformat, as before: the restored initrd stays.
    let bt: String = slackware_plan(&slackware15_uefi(), "vda", &[])
        .1
        .stage(Stage::Boot)
        .iter()
        .map(Cmd::shell)
        .collect();
    assert!(
        !bt.contains("mkinitrd") && !bt.contains(" rewrite "),
        "{bt}"
    );
}

/// --reformat of slackware15 (BIOS, LILO, an ext4 /): with the huge
/// kernel and no initrd nothing is made (the huge kernel has ext4, xfs and
/// btrfs built in); with a mkinitrd initrd, its command as
/// `mkinitrd_command_generator.sh` writes one for ext4 (ext4's dependencies
/// first in -m), made again for xfs and btrfs: -f and ext4's place in -m
/// change, jbd2 and mbcache stay, and lilo maps the new image after it.
#[test]
fn slackware15_reformat() {
    use crate::load::{Stage, commands::Cmd};
    let k = SLACK_KV;
    let t = slackware15();
    let (_, b) = slackware_plan(&t, "vda", &["--reformat", "/=xfs"]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        !bt.contains("mkinitrd")
            && bt.contains(" rewrite l.json /mnt/bko-target --reformat /=xfs\n")
            && bt.contains("lilo -C /etc/lilo.conf.bko-holt -S /dev/null -v\n"),
        "{bt}"
    );
    for to in ["xfs", "btrfs"] {
        let t = slackware15();
        let lilo = std::fs::read_to_string(t.p("/etc/lilo.conf"))
            .unwrap()
            .replace(
                "  label = Linux\n",
                "  label = Linux\n  initrd = /boot/initrd.gz\n",
            );
        t.file("/etc/lilo.conf", lilo)
            .file("/boot/initrd.gz", "mkinitrd's initrd")
            .file("/boot/initrd-tree/command_line", format!("mkinitrd -c -k {k} -f ext4 -r /dev/vda2 -m mbcache:jbd2:ext4 -u -o /boot/initrd.gz\n"))
            .file("/var/lib/pkgtools/packages/btrfs-progs-5.16-x86_64-1", "PACKAGE NAME:     btrfs-progs-5.16-x86_64-1\n");
        let arg = format!("/={to}");
        let (v, b) = slackware_plan(&t, "vda", &["--reformat", &arg]);
        assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "mkinitrd");
        assert!(b.problems.is_empty(), "{to}: {:?}", b.problems);
        let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
        let mk = bt.find(&format!("chroot /mnt/bko-target mkinitrd -c -k {k} -f {to} -r /dev/vda2 -m mbcache:jbd2:{to} -u -o /boot/initrd.gz\n")).expect(&bt);
        let lilo = bt
            .find("lilo -C /etc/lilo.conf.bko-holt -S /dev/null -v\n")
            .expect(&bt);
        assert!(mk < lilo, "{bt}");
    }
}

/// slackware15-uefi read back and planned: ELILO from the ESP's files (the
/// fallback path booted), both elilo.conf copies with their kernel and
/// initrd copies of /boot's, mkinitrd with the source's command line.  load
/// remakes the initrd by that command for the kernel, copies it to
/// EFI/Slackware and EFI/BOOT, installs nothing, makes the firmware's entry
/// again and then eliloconfig's Slackware entry, first in `BootOrder`.
#[test]
fn slackware15_uefi_guest() {
    use crate::load::{Stage, commands::Cmd};
    let (v, b) = slackware_plan(&slackware15_uefi(), "vda", &[]);
    assert_eq!(s(&v, &["firmware", "mode"]), "uefi");
    let l = v.at(&["boot", "loader"]).unwrap();
    assert_eq!(s(l, &["name"]), "elilo");
    assert_eq!(s(l, &["package"]), "elilo");
    assert!(v.at(&["boot", "lilo"]).is_none());
    let ini = v.at(&["boot", "initramfs"]).unwrap();
    assert_eq!(s(ini, &["generator"]), "mkinitrd");
    let ev: Vec<&str> = arr(ini, &["evidence"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        ev.contains(&"EFI/BOOT/elilo.conf has initrd=initrd.gz")
            && ev.contains(&"/boot/initrd.gz exists")
            && ev.contains(&"no /etc/mkinitrd.conf"),
        "{ev:?}"
    );
    assert_eq!(
        s(ini, &["mkinitrd", "command_line"]),
        "/sbin/mkinitrd -c -k 5.15.161 -f xfs -r /dev/vda3 -m xfs -u -o /boot/initrd.gz"
    );
    assert_eq!(arr(ini, &["mkinitrd", "kernels"]).len(), 1);
    assert_eq!(s(ini, &["mkinitrd", "kernels", "0"]), SLACK_KV);
    assert_eq!(s(ini, &["mkinitrd", "output"]), "/boot/initrd.gz");
    assert_eq!(s(ini, &["mkinitrd", "rootdev"]), "/dev/vda3");
    assert!(ini.at(&["mkinitrd", "conf"]).unwrap().is_null());
    let confs = arr(&v, &["boot", "elilo", "configs"]);
    assert_eq!(confs.len(), 2);
    for (c, dir, loader) in [
        (&confs[0], "EFI/BOOT", "EFI/BOOT/BOOTX64.EFI"),
        (&confs[1], "EFI/Slackware", "EFI/Slackware/elilo.efi"),
    ] {
        assert_eq!(s(c, &["dir"]), dir);
        assert_eq!(s(c, &["device"]), "vda1");
        assert_eq!(s(c, &["conf"]), format!("{dir}/elilo.conf"));
        assert_eq!(s(c, &["loader"]), loader);
        assert_eq!(c.get("loader_is_boot_elilo"), Some(&Value::Bool(true)));
        assert_eq!(s(c, &["images", "0", "file"]), format!("{dir}/vmlinuz"));
        assert_eq!(
            s(c, &["images", "0", "same_as"]),
            "/boot/vmlinuz-generic-5.15.161"
        );
        assert_eq!(
            s(c, &["images", "0", "initrd_file"]),
            format!("{dir}/initrd.gz")
        );
        assert_eq!(s(c, &["images", "0", "initrd_same_as"]), "/boot/initrd.gz");
        assert_eq!(
            s(c, &["images", "0", "append"]),
            "root=/dev/vda3 vga=normal ro"
        );
    }
    assert_eq!(s(&v, &["storage", "fstab", "1", "resolves_to"]), "vda3");
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));

    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let m: String = b.stage(Stage::Mount).iter().map(Cmd::shell).collect();
    assert!(
        m.contains("/dev/vda3 /mnt/bko-target\n")
            && m.contains("/dev/vda1 /mnt/bko-target/boot/efi\n"),
        "{m}"
    );
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    // Nothing the initrd was made from changes (the root's name at boot,
    // its type, -k's kernel with its modules): the restored initrd.gz, its
    // tree and the ESP's copies stay as the source had them, and
    // mkinitrd's ldconfig doesn't touch the system's ld.so.cache.
    assert!(
        !bt.contains("mkinitrd")
            && !bt.contains("cp /mnt/bko-target/boot/initrd.gz")
            && !bt.contains("ld.so.cache"),
        "{bt}"
    );
    assert!(
        b.notes.iter().any(|n| n.starts_with("Slackware: mkinitrd's /boot/initrd.gz came back as the source made it (/sbin/mkinitrd -c -k 5.15.161 -f xfs -r /dev/vda3 -m xfs -u -o /boot/initrd.gz), and nothing it was made from changes")),
        "{:?}",
        b.notes
    );
    let fw = bt.find("efibootmgr --quiet --create --disk /dev/vda --part 1 --label 'UEFI Misc Device' --loader '\\EFI\\BOOT\\BOOTX64.EFI'\n").expect(&bt);
    let sl = bt.find("efibootmgr --quiet --create --disk /dev/vda --part 1 --label Slackware --loader '\\EFI\\Slackware\\elilo.efi'\n").expect(&bt);
    assert!(fw < sl, "{bt}");

    // Its command's -k names a kernel whose modules are gone too: made again,
    // in the source's words and order (-k where it was), the system's
    // ld.so.cache and the tree's /dev kept around it, the image packed
    // again from the source's /dev, then copied to the ESP.
    let r = RUN_DIR;
    let t = slackware15_uefi();
    t.file(
        "/boot/initrd-tree/command_line",
        "/sbin/mkinitrd -c -k 5.15.161:5.15.19 -f xfs -r /dev/vda3 -m xfs -u -o /boot/initrd.gz\n",
    );
    let (_, b) = slackware_plan(&t, "vda", &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    let keep = bt.find(&format!("# the restored /etc/ld.so.cache and /var/cache/ldconfig/aux-cache, and their directories' times, kept: mkinitrd's ldconfig rewrites them, and its tree's /dev (/boot/initrd-tree/dev), which mkinitrd fills from the rescue's disks (unless a boot stage that didn't end kept them)\nsh -c '[ ! -d {r}/slackware-initrd ] || exit 0; rm -rf {r}/slackware-initrd.new && ")).expect(&bt);
    assert!(bt.contains(&format!(" && touch -r /mnt/bko-target/etc {r}/slackware-initrd.new/etc.time && ")) && bt.contains(&format!("{{ [ ! -d /mnt/bko-target/boot/initrd-tree/dev ] || cp -a /mnt/bko-target/boot/initrd-tree/dev {r}/slackware-initrd.new/dev; }} && mv {r}/slackware-initrd.new {r}/slackware-initrd'\n")), "{bt}");
    let mk = bt.find("chroot /mnt/bko-target mkinitrd -c -k 5.15.161 -f xfs -r /dev/vda3 -m xfs -u -o /boot/initrd.gz\n").expect(&bt);
    assert!(bt.contains("for kernel 5.15.161; made again because its command's -k (5.15.161:5.15.19) isn't the kernels the dump found with modules (5.15.161)\n"), "{bt}");
    let dev = bt.find(&format!("rm -rf /mnt/bko-target/boot/initrd-tree/dev && cp -a {r}/slackware-initrd/dev /mnt/bko-target/boot/initrd-tree/dev && chroot /mnt/bko-target /bin/sh -c ")).expect(&bt);
    assert!(bt.contains("cd /boot/initrd-tree && rm -f /boot/initrd.gz && find . | cpio -o -H newc | gzip -9c > /boot/initrd.gz"), "{bt}");
    let back = bt.find(&format!("{{ if [ -e {r}/slackware-initrd/ld.so.cache ]; then cp -a {r}/slackware-initrd/ld.so.cache /mnt/bko-target/etc/ld.so.cache; else rm -f /mnt/bko-target/etc/ld.so.cache; fi; }}")).expect(&bt);
    let c1 = bt.find("cp /mnt/bko-target/boot/initrd.gz /mnt/bko-target/boot/efi/EFI/BOOT/initrd.gz\ntouch -r /mnt/bko-target/boot/initrd.gz /mnt/bko-target/boot/efi/EFI/BOOT/initrd.gz\n").expect(&bt);
    let c2 = bt
        .find(
            "cp /mnt/bko-target/boot/initrd.gz /mnt/bko-target/boot/efi/EFI/Slackware/initrd.gz\n",
        )
        .expect(&bt);
    let fw = bt
        .find("efibootmgr --quiet --create --disk /dev/vda --part 1 --label 'UEFI Misc Device'")
        .expect(&bt);
    assert!(
        keep < mk && mk < dev && dev < back && back < c1 && c1 < c2 && c2 < fw,
        "{bt}"
    );
    assert_eq!(
        bt.matches("chroot /mnt/bko-target mkinitrd").count(),
        1,
        "{bt}"
    );
    // With -P (a microcode image in front), the tree isn't packed again by
    // load; the ld.so.cache still kept.
    t.file("/boot/initrd-tree/command_line", "/sbin/mkinitrd -c -k 5.15.161:5.15.19 -f xfs -r /dev/vda3 -m xfs -u -P /boot/intel-ucode.cpio -o /boot/initrd.gz\n");
    let bt: String = slackware_plan(&t, "vda", &[])
        .1
        .stage(Stage::Boot)
        .iter()
        .map(Cmd::shell)
        .collect();
    assert!(
        bt.contains("mkinitrd -c -k 5.15.161 ")
            && !bt.contains("cpio -o -H")
            && !bt.contains("initrd-tree/dev")
            && bt.contains(&format!("cp -a {r}/slackware-initrd/ld.so.cache ")),
        "{bt}"
    );
    // The restored initrd isn't on record, or --reformat: made again too.
    let t = slackware15_uefi();
    std::fs::remove_file(t.p("/boot/initrd.gz")).unwrap();
    let bt: String = slackware_plan(&t, "vda", &[])
        .1
        .stage(Stage::Boot)
        .iter()
        .map(Cmd::shell)
        .collect();
    assert!(
        bt.contains(
            "made again because the dump doesn't say /boot/initrd.gz was there on the source\n"
        ),
        "{bt}"
    );
    assert!(
        !bt.contains("grub-")
            && !bt.contains(" lilo")
            && !bt.contains("update-initramfs")
            && !bt.contains("dracut")
            && !bt.contains("BOOTX64.EFI; }"),
        "{bt}"
    );
    assert!(
        b.notes.iter().any(|n| n.starts_with(
            "ELILO: elilo.efi, elilo.conf, the kernel and the initrd came back with the ESP"
        )),
        "{:?}",
        b.notes
    );
    assert!(
        b.notes
            .iter()
            .any(|n| n.contains("kernel names (/dev/vda3, /dev/vda2, /dev/vda1)")),
        "{:?}",
        b.notes
    );

    // --removable: EFI/BOOT is there already, so the copy keeps it; NVRAM
    // with eliloconfig's own entry: made again, and not a second time.
    let t = slackware15_uefi();
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{}", crate::efi::GLOBAL);
    t.file(
        &var("Boot0001"),
        efi_load_option(
            "Slackware",
            1,
            2048,
            32768,
            SLACK_ESP,
            "\\EFI\\Slackware\\elilo.efi",
        ),
    )
    .file(&var("BootOrder"), [7u8, 0, 0, 0, 1, 0, 2, 0])
    .file(&var("BootCurrent"), [6u8, 0, 0, 0, 1, 0]);
    let (v, b) = slackware_plan(&t, "vda", &["--removable"]);
    assert_eq!(s(&v, &["boot", "loader", "name"]), "elilo");
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert_eq!(bt.matches("--label Slackware").count(), 1, "{bt}");
    assert!(bt.contains("[ -e /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI ] || { mkdir -p /mnt/bko-target/boot/efi/EFI/BOOT && cp -r /mnt/bko-target/boot/efi/EFI/Slackware/. /mnt/bko-target/boot/efi/EFI/BOOT/ && mv /mnt/bko-target/boot/efi/EFI/BOOT/elilo.efi /mnt/bko-target/boot/efi/EFI/BOOT/BOOTX64.EFI; }"), "{bt}");

    // The source upgraded its kernel without eliloconfig: EFI/Slackware's
    // kernel is no /boot kernel's copy, so its initrd isn't replaced when
    // the initrd is made again (its -k also names a kernel now gone).
    let t = slackware15_uefi();
    t.file("/boot/efi/EFI/Slackware/vmlinuz", "the old kernel");
    t.file(
        "/boot/initrd-tree/command_line",
        "/sbin/mkinitrd -c -k 5.15.161:5.15.19 -f xfs -r /dev/vda3 -m xfs -u -o /boot/initrd.gz\n",
    );
    let (v, b) = slackware_plan(&t, "vda", &[]);
    assert!(
        v.at(&["boot", "elilo", "configs", "1", "images", "0", "same_as"])
            .unwrap()
            .is_null()
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        !bt.contains("EFI/Slackware/initrd.gz") && bt.contains("EFI/BOOT/initrd.gz"),
        "{bt}"
    );
    assert!(b.notes.iter().any(|n| n.starts_with("ELILO: EFI/Slackware/elilo.conf's image EFI/Slackware/vmlinuz is a copy of no /boot kernel")), "{:?}", b.notes);

    // Without the command line, /etc/mkinitrd.conf's (mkinitrd -F); with
    // neither, the restored initrd stays.
    let t = slackware15_uefi();
    std::fs::remove_file(t.p("/boot/initrd-tree/command_line")).unwrap();
    t.file("/etc/mkinitrd.conf", "SOURCE_TREE=\"/boot/initrd-tree\"\nKERNEL_VERSION=\"5.15.161\"\nROOTDEV=\"/dev/vda3\"\nROOTFS=\"xfs\"\n");
    let (v, b) = slackware_plan(&t, "vda", &[]);
    assert_eq!(
        s(&v, &["boot", "initramfs", "mkinitrd", "conf"]),
        "/etc/mkinitrd.conf"
    );
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        bt.contains("chroot /mnt/bko-target mkinitrd -F -k 5.15.161\n")
            && bt.contains("EFI/Slackware/initrd.gz"),
        "{bt}"
    );
    std::fs::remove_file(t.p("/etc/mkinitrd.conf")).unwrap();
    let (_, b) = slackware_plan(&t, "vda", &[]);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        !bt.contains("mkinitrd") && !bt.contains("cp /mnt/bko-target/boot/initrd.gz"),
        "{bt}"
    );
    assert!(
        b.notes
            .iter()
            .any(|n| n.starts_with("Slackware: mkinitrd's command can't be found")),
        "{:?}",
        b.notes
    );

    // Onto an NVMe disk: elilo.conf's root=, mkinitrd's -r and fstab's
    // names are problems.
    let (_, b) = slackware_plan(&slackware15_uefi(), "nvme0n1", &[]);
    for want in [
        "EFI/Slackware/elilo.conf's root= in append= names /dev/vda3, which is /dev/nvme0n1p3 here",
        "EFI/BOOT/elilo.conf's root= in append= names /dev/vda3",
        "mkinitrd's -r (the initrd's root) names /dev/vda3",
        "fstab's /boot/efi names /dev/vda1, which is /dev/nvme0n1p1 here",
    ] {
        assert!(
            b.problems.iter().any(|p| p.contains(want)),
            "{want}: {:?}",
            b.problems
        );
    }
}

// ---- Slackware -current ---------------------------------------------------

const SLACK_CUR_KV: &str = "7.3.5";

/// Slackware64-current's /etc/os-release since `aaa_base` 16.0 (the
/// Thinkpad's pinned current-20261121).
const SLACK_CURRENT_OS_RELEASE: &str = "NAME=Slackware\nVERSION=\"16.0\"\nID=slackware\nVERSION_ID=16.0\nPRETTY_NAME=\"Slackware 15.0 x86_64 (post 15.0 -current)\"\nANSI_COLOR=\"0;34\"\nCPE_NAME=\"cpe:/o:slackware:slackware_linux:15.0\"\nHOME_URL=\"http://slackware.com/\"\nVERSION_CODENAME=current\n";

const SLACK_CUR_ESP: &str = "51ac0000-0000-4000-8000-0000000c0001";

/// /etc/default/geninitrd as mkinitrd 1.4.11-81 installs it (comments
/// left out), with the Thinkpad installer's `AUTO_UPDATE_GRUB=false`.
const GENINITRD_DEFAULT: &str = "# Default options for /usr/sbin/geninitrd:\n#GENINITRD_OVERRIDE_SCRIPT=/usr/local/sbin/geninitrd-custom\nKERNEL=/boot/vmlinuz-generic\nGENINITRD_NAMED_SYMLINK=true\nGENINITRD_INITRD_GZ_SYMLINK=true\nGENERATOR=mkinitrd\nDRACUT_OPTS=\"--force --hostonly --verbose\"\nAUTOGENERATE_INITRD=true\nAUTO_REMOVE_ORPHANED_INITRDS=true\nAUTO_REMOVE_INITRD_TREE=true\nAUTO_UPDATE_GRUB=false\nGENINITRD_DIALOG=false\nGENINITRD_COMMAND_OUTPUT=true\n#POST_INSTALL_SCRIPT=/usr/local/sbin/geninitrd-post-install\n";

/// The Thinkpad on Slackware64-current (docs/design/slackware.md,
/// "Slackware -current"), in small: GPT on nvme0n1 with p1 the ESP at
/// /boot/efi and p2 ext4 /; kernel-generic 7.3.5 as /boot/vmlinuz-7.3.5
/// (vmlinuz and vmlinuz-generic links to it, no huge kernel), geninitrd's
/// /boot/initrd-7.3.5.img (initrd-generic.img and initrd.gz links to it; no
/// initrd-tree, which geninitrd removes, and no mkinitrd.conf);
/// eliloconfig's EFI/Slackware and its copy in EFI/BOOT, the kernel and the
/// initrd copies of /boot's, booted by the Slackware NVRAM entry; dracut
/// installed but unused.
pub(super) fn slackware_current() -> Tree {
    use crate::efi::GLOBAL;
    let t = Tree::new("scn-slackware-current");
    let k = SLACK_CUR_KV;
    let mut img = vec![0u8; 48 * MIB];
    write_gpt(
        &mut img,
        512,
        &GptSpec {
            disk_guid: "51ac0000-0000-4000-8000-0000000cd15c",
            parts: vec![
                (ESP, SLACK_CUR_ESP, 2048, 34815, 0, ""),
                (
                    LINUX,
                    "51ac0000-0000-4000-8000-0000000c0002",
                    34816,
                    98270,
                    0,
                    "",
                ),
            ],
        },
    );
    put(&mut img, 2048, &fat::sample::fat32(32768, 0x51ac_00c1, ""));
    put(
        &mut img,
        34816,
        &ext::sample::image(
            0x4 | 0x8 | 0x10 | 0x20,
            0x2 | 0x40 | 0x80 | 0x200,
            0x1 | 0x2 | 0x400,
            "",
        ),
    );
    let var = |n: &str| format!("/sys/firmware/efi/efivars/{n}-{GLOBAL}");
    let (elilo, kernel, initrd) = (
        vec![5u8; 300],
        b"generic 7.3.5 kernel".to_vec(),
        b"geninitrd's initrd".to_vec(),
    );
    let conf = "chooser=simple\ndelay=1\ntimeout=1\n#\nimage=vmlinuz\n        label=vmlinuz\n        initrd=initrd.gz\n        read-only\n        append=\"root=/dev/nvme0n1p2 vga=normal ro\"\n";
    t.disk("nvme0n1", "259:0", &img, 512)
        .partition("nvme0n1", "nvme0n1p1", "259:1", 1, 2048, 32768, &img)
        .partition("nvme0n1", "nvme0n1p2", "259:2", 2, 34816, 63455, &img)
        .file("/sys/block/nvme0n1/device/model", "SAMPLE NVME\n")
        .symlink(&format!("/dev/disk/by-partuuid/{SLACK_CUR_ESP}"), "../../nvme0n1p1")
        .file("/sys/firmware/efi/fw_platform_size", "64\n")
        .file(&var("Boot0019"), efi_load_option("Slackware", 1, 2048, 32768, SLACK_CUR_ESP, "\\EFI\\Slackware\\elilo.efi"))
        .file(&var("Boot001E"), efi_load_option("UEFI OS", 1, 2048, 32768, SLACK_CUR_ESP, "\\EFI\\BOOT\\BOOTX64.EFI"))
        .file(&var("BootOrder"), [7u8, 0, 0, 0, 0x19, 0, 0x1e, 0])
        .file(&var("BootCurrent"), [6u8, 0, 0, 0, 0x19, 0])
        .file(&var("SecureBoot"), [6u8, 0, 0, 0, 0])
        .file("/proc/self/mountinfo", "26 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw\n27 26 259:1 / /boot/efi rw,relatime shared:2 - vfat /dev/nvme0n1p1 rw,fmask=0022,dmask=0022\n")
        .file("/proc/swaps", "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n")
        .file("/proc/cmdline", "BOOT_IMAGE=dev002:\\EFI\\Slackware\\vmlinuz  root=/dev/nvme0n1p2 vga=normal ro ro\n")
        .file("/etc/os-release", SLACK_CURRENT_OS_RELEASE)
        .file("/etc/slackware-version", "Slackware 15.0+\n")
        .file(
            "/etc/fstab",
            "/dev/nvme0n1p2   /                ext4        defaults         1   1\n/dev/nvme0n1p1   /boot/efi        vfat        defaults         1   0\n#/dev/cdrom      /mnt/cdrom       auto        noauto,owner,ro,comment=x-gvfs-show 0   0\n/dev/fd0         /mnt/floppy      auto        noauto,owner     0   0\ndevpts           /dev/pts         devpts      gid=5,mode=620   0   0\nproc             /proc            proc        defaults         0   0\ntmpfs            /dev/shm         tmpfs       nosuid,nodev,noexec 0   0\n",
        )
        .file("/etc/inittab", "id:3:initdefault:\nsi:S:sysinit:/etc/rc.d/rc.S\nrc:2345:wait:/etc/rc.d/rc.M\n")
        .file("/sbin/init", "sysvinit")
        .file(crate::boot::ELILO_EFI, &elilo)
        .file(&format!("/boot/vmlinuz-{k}"), &kernel)
        .file(&format!("/boot/System.map-{k}"), "")
        .file(&format!("/boot/config-{k}.x64"), "")
        .file(&format!("/boot/initrd-{k}.img"), &initrd)
        .symlink("/boot/vmlinuz", &format!("vmlinuz-{k}"))
        .symlink("/boot/vmlinuz-generic", &format!("vmlinuz-{k}"))
        .symlink("/boot/System.map", &format!("System.map-{k}"))
        .symlink("/boot/config", &format!("config-{k}.x64"))
        .symlink("/boot/initrd-generic.img", &format!("initrd-{k}.img"))
        .symlink("/boot/initrd.gz", &format!("initrd-{k}.img"))
        .symlink("/boot/README.initrd", "/usr/doc/mkinitrd-1.4.11/README.initrd")
        .file(crate::boot::GENINITRD, "#!/bin/bash\n")
        .file(crate::boot::GENINITRD_SETUP, "#!/bin/bash\n")
        .file(crate::boot::MKINITRD_GENERATOR, "#!/bin/bash\n")
        .file("/etc/default/geninitrd", GENINITRD_DEFAULT)
        .file("/etc/mkinitrd.conf.sample", "#MODULE_LIST=\"ext4\"\n")
        .dir(&format!("/lib/modules/{k}/kernel"))
        .file("/proc/sys/kernel/osrelease", format!("{k}\n"))
        .file("/proc/sys/kernel/hostname", "thinkpad\n");
    for d in ["Slackware", "BOOT"] {
        let efi = if d == "BOOT" {
            "BOOTX64.EFI"
        } else {
            "elilo.efi"
        };
        t.file(&format!("/boot/efi/EFI/{d}/{efi}"), &elilo)
            .file(&format!("/boot/efi/EFI/{d}/elilo.conf"), conf)
            .file(&format!("/boot/efi/EFI/{d}/vmlinuz"), &kernel)
            .file(&format!("/boot/efi/EFI/{d}/initrd.gz"), &initrd);
    }
    for f in ["rc.S", "rc.M", "rc.inet1", "rc.sshd", "rc.bind"] {
        t.file(&format!("/etc/rc.d/{f}"), "#!/bin/sh\n");
        let mode = if f == "rc.bind" { 0o644 } else { 0o755 };
        std::fs::set_permissions(
            t.p(&format!("/etc/rc.d/{f}")),
            <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(mode),
        )
        .unwrap();
    }
    for p in [
        "aaa_base-16.0-x86_64-3",
        "lilo-24.2-x86_64-17",
        "elilo-3.16-x86_64-19",
        "mkinitrd-1.4.11-x86_64-81",
        "dracut-112-x86_64-2",
        "kernel-generic-7.3.5-x86_64-2",
        "kernel-firmware-20261117_6e26a24-noarch-1",
        "sysvinit-3.18-x86_64-3",
        "efibootmgr-18-x86_64-2",
        "grub-2.16-x86_64-5",
        "slackpkg-16.0.1-noarch-3",
        "e2fsprogs-1.47.4-x86_64-1",
        "dosfstools-4.2-x86_64-3",
    ] {
        t.file(
            &format!("/var/lib/pkgtools/packages/{p}"),
            format!("PACKAGE NAME:     {p}\n"),
        );
    }
    t.symlink("/var/log/packages", "../lib/pkgtools/packages");
    t
}

/// A Slackware plan of `t`, its disk `from` going to `to`, with load's `args`.
fn slackware_plan_from(
    t: &Tree,
    from: &str,
    to: &str,
    args: &[&str],
) -> (Value, crate::load::commands::Built) {
    let v = run(t, true, FakeRunner::default());
    (v.clone(), slackware_plan_of(v, from, to, args))
}

/// A Slackware plan of the dump `v`, as `slackware_plan_from`'s.
fn slackware_plan_of(
    v: Value,
    from: &str,
    to: &str,
    args: &[&str],
) -> crate::load::commands::Built {
    use crate::load::{Parsed, commands, layout::Layout, target::Mapping};
    let l = Layout::from_json(v).unwrap();
    let mut a = vec!["l.json".to_string()];
    a.extend(args.iter().map(ToString::to_string));
    let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
        unreachable!()
    };
    commands::build(
        &l,
        &o,
        &Mapping {
            pairs: vec![(from.into(), to.into())],
            ..Mapping::default()
        },
    )
}

/// `v`'s storage.KEY array with FROM replaced by TO in its JSON (once).
fn storage_edit(v: &mut Value, key: &str, from: &str, to: &str) {
    let text = v.at(&["storage", key]).unwrap().compact();
    assert_eq!(text.matches(from).count(), 1, "{from} in {text}");
    set_at(
        v,
        &["storage", key],
        crate::json::parse(&text.replace(from, to)).unwrap(),
    );
}

/// The -current Thinkpad read back: os-release's codename, the kernel by
/// its version with its flavor from vmlinuz-generic, geninitrd's image and
/// links, ELILO's copies of /boot's kernel and image.  load remakes the
/// image as geninitrd's setup.01.mkinitrd would (no mkinitrd.conf: the
/// command generator's command, run), copies it over both ESP copies,
/// installs nothing, and makes the NVRAM entries again (the source's
/// Slackware entry among them, so not a second one).
#[test]
fn slackware_current_thinkpad() {
    use crate::load::{Stage, commands::Cmd};
    let (v, b) = slackware_plan_from(&slackware_current(), "nvme0n1", "nvme0n1", &[]);
    assert_eq!(s(&v, &["os", "id"]), "slackware");
    assert_eq!(s(&v, &["os", "version_id"]), "16.0");
    assert_eq!(s(&v, &["os", "version_codename"]), "current");
    assert_eq!(s(&v, &["boot", "loader", "name"]), "elilo");
    let sl = v.at(&["boot", "slackware"]).unwrap();
    assert_eq!(s(sl, &["version"]), "Slackware 15.0+");
    assert_eq!(s(sl, &["init"]), "slackware-rc");
    assert_eq!(arr(sl, &["kernels"]).len(), 1, "{sl:?}");
    assert_eq!(
        (
            s(sl, &["kernels", "0", "file"]),
            s(sl, &["kernels", "0", "flavor"]),
            s(sl, &["kernels", "0", "version"])
        ),
        ("vmlinuz-7.3.5", "generic", "7.3.5")
    );
    assert_eq!(
        sl.at(&["kernels", "0", "modules_installed"]),
        Some(&Value::Bool(true))
    );
    let ini = v.at(&["boot", "initramfs"]).unwrap();
    assert_eq!(s(ini, &["generator"]), "geninitrd");
    assert!(ini.at(&["mkinitrd"]).is_none());
    let ev: Vec<&str> = arr(ini, &["evidence"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    for want in [
        "EFI/Slackware/elilo.conf has initrd=initrd.gz",
        "/usr/sbin/geninitrd exists",
        "/etc/default/geninitrd says GENERATOR=mkinitrd",
        "no /etc/mkinitrd.conf, so /var/lib/pkgtools/setup/setup.01.mkinitrd runs /usr/share/mkinitrd/mkinitrd_command_generator.sh's command",
        "/boot/initrd-7.3.5.img is geninitrd's image for kernel 7.3.5",
        "/boot/initrd.gz -> initrd-7.3.5.img",
    ] {
        assert!(ev.contains(&want), "{want}: {ev:?}");
    }
    let g = ini.at(&["geninitrd"]).unwrap();
    assert_eq!(s(g, &["default"]), "/etc/default/geninitrd");
    assert_eq!(s(g, &["kernel"]), "/boot/vmlinuz-generic");
    assert_eq!(s(g, &["generator"]), "mkinitrd");
    assert_eq!(s(g, &["runs"]), "mkinitrd_command_generator.sh");
    assert_eq!(s(g, &["dracut_opts"]), "--force --hostonly --verbose");
    assert!(
        g.at(&["conf"]).unwrap().is_null()
            && g.at(&["override_script"]).unwrap().is_null()
            && g.at(&["post_install_script"]).unwrap().is_null()
    );
    assert_eq!(
        (g.get("named_symlink"), g.get("initrd_gz_symlink")),
        (Some(&Value::Bool(true)), Some(&Value::Bool(true)))
    );
    assert_eq!(arr(g, &["images"]).len(), 1);
    assert_eq!(s(g, &["images", "0", "file"]), "/boot/initrd-7.3.5.img");
    assert_eq!(s(g, &["images", "0", "version"]), "7.3.5");
    assert_eq!(s(g, &["images", "0", "kernel"]), "/boot/vmlinuz-7.3.5");
    assert_eq!(s(g, &["links", "/boot/initrd.gz"]), "initrd-7.3.5.img");
    assert_eq!(
        s(g, &["links", "/boot/initrd-generic.img"]),
        "initrd-7.3.5.img"
    );
    let confs = arr(&v, &["boot", "elilo", "configs"]);
    assert_eq!(confs.len(), 2);
    for c in confs {
        assert_eq!(s(c, &["images", "0", "same_as"]), "/boot/vmlinuz-7.3.5");
        assert_eq!(
            s(c, &["images", "0", "initrd_same_as"]),
            "/boot/initrd-7.3.5.img"
        );
    }
    assert!(arr(&v, &["warnings"]).is_empty(), "{:?}", v.get("warnings"));

    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    let mk = bt
        .find("chroot /mnt/bko-target /bin/bash -c 'set -o pipefail; /usr/share/mkinitrd/mkinitrd_command_generator.sh -k 7.3.5 -a \"-L -R -o /boot/initrd-7.3.5.img\" | bash'\n")
        .expect(&bt);
    // setup.01.mkinitrd's AUTO_REMOVE_INITRD_TREE=true: the tree mkinitrd
    // built goes, as on the source (whose /boot has none).
    let rm = bt
        .find("rm -rf /mnt/bko-target/boot/initrd-tree\n")
        .expect(&bt);
    let c1 = bt.find("cp /mnt/bko-target/boot/initrd-7.3.5.img /mnt/bko-target/boot/efi/EFI/BOOT/initrd.gz\ntouch -r /mnt/bko-target/boot/initrd-7.3.5.img /mnt/bko-target/boot/efi/EFI/BOOT/initrd.gz\n").expect(&bt);
    let c2 = bt.find("cp /mnt/bko-target/boot/initrd-7.3.5.img /mnt/bko-target/boot/efi/EFI/Slackware/initrd.gz\n").expect(&bt);
    let sl = bt.find("efibootmgr --quiet --create --disk /dev/nvme0n1 --part 1 --label Slackware --loader '\\EFI\\Slackware\\elilo.efi'\n").expect(&bt);
    assert!(mk < rm && rm < c1 && c1 < c2 && c2 < sl, "{bt}");
    assert_eq!(
        bt.matches("rm -rf /mnt/bko-target/boot/initrd-tree")
            .count(),
        1,
        "{bt}"
    );
    assert_eq!(
        (g.get("auto_remove_initrd_tree"), g.get("initrd_tree")),
        (Some(&Value::Bool(true)), Some(&Value::Bool(false)))
    );
    assert_eq!(bt.matches("--label Slackware").count(), 1, "{bt}");
    assert_eq!(
        bt.matches("chroot /mnt/bko-target /bin/bash -c").count(),
        1,
        "{bt}"
    );
    // geninitrd itself (its DKMS and lilo scripts, orphan removal,
    // update-grub) isn't run: only the command it would make the image with.
    let run_lines: String = bt
        .lines()
        .filter(|l| !l.starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !run_lines.contains("geninitrd")
            && !run_lines.contains("setup.01")
            && !run_lines.contains("grub-")
            && !run_lines.contains(" lilo")
            && !run_lines.contains("dracut")
            && !run_lines.contains("update-grub")
            && !run_lines.contains("remove-orphaned"),
        "{bt}"
    );
    assert!(
        b.notes.iter().any(|n| n.starts_with(
            "ELILO: elilo.efi, elilo.conf, the kernel and the initrd came back with the ESP"
        )),
        "{:?}",
        b.notes
    );
    assert!(
        b.notes
            .iter()
            .any(|n| n.contains("kernel names (/dev/nvme0n1p2, /dev/nvme0n1p1)")),
        "{:?}",
        b.notes
    );

    // Onto another NVMe controller's disk, the target's only one (it boots
    // as nvme0n1): no problem.  The command generator, run here, probes
    // fstab's / by its name here, so it is given the target's root as the
    // rescue names it (--rootdev), and its mkinitrd's -r is given back as
    // fstab's; a command with no such -r fails the step.
    let (_, b) = slackware_plan_from(&slackware_current(), "nvme0n1", "nvme1n1", &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let gc = b
        .stage(Stage::Boot)
        .iter()
        .find(|c| c.argv.get(2).map(String::as_str) == Some("/bin/bash"))
        .expect("the generator's step")
        .clone();
    let line = gc.argv[4].clone();
    assert_eq!(
        line,
        "set -o pipefail; c=$(/usr/share/mkinitrd/mkinitrd_command_generator.sh -k 7.3.5 --rootdev /dev/nvme1n1p2 -a \"-L -R -o /boot/initrd-7.3.5.img\") || exit; grep -Eq -- ' -r /dev/nvme1n1p2( |$)' <<<\"$c\" || { echo '/usr/share/mkinitrd/mkinitrd_command_generator.sh printed no mkinitrd -r /dev/nvme1n1p2' >&2; exit 1; }; sed -E 's# -r /dev/nvme1n1p2( |$)# -r /dev/nvme0n1p2\\1#' <<<\"$c\" | bash"
    );
    let why = gc.shell();
    assert!(
        why.contains("given --rootdev /dev/nvme1n1p2, the target's / as the rescue names it"),
        "{why}"
    );
    // The line with a stand-in generator, and cat for bash.
    let dir = std::env::temp_dir().join(format!("bko-gen-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let fake = dir.join("gen");
    let try_with = |printed: &str| {
        std::fs::write(&fake, format!("#!/bin/sh\ncat <<'X'\n{printed}X\n")).unwrap();
        std::fs::set_permissions(&fake, std::os::unix::fs::PermissionsExt::from_mode(0o755))
            .unwrap();
        let l = line
            .replace(
                "/usr/share/mkinitrd/mkinitrd_command_generator.sh",
                &fake.to_string_lossy(),
            )
            .replace("| bash", "| cat");
        std::process::Command::new("bash")
            .args(["-c", &l])
            .output()
            .unwrap()
    };
    let o = try_with(
        "#\n# A suitable 'mkinitrd' command will be:\n\nmkinitrd -c -k 7.3.5 -f ext4 -r /dev/nvme1n1p2 -m nvme:ext4 -L -R -o /boot/initrd-7.3.5.img\n",
    );
    assert!(o.status.success(), "{o:?}");
    assert!(String::from_utf8_lossy(&o.stdout).contains("\nmkinitrd -c -k 7.3.5 -f ext4 -r /dev/nvme0n1p2 -m nvme:ext4 -L -R -o /boot/initrd-7.3.5.img\n"), "{o:?}");
    let o = try_with("mkinitrd -c -k 7.3.5 -f ext4 -r /dev/nvme1n1p22 -o /boot/initrd-7.3.5.img\n");
    assert!(!o.status.success() && o.stdout.is_empty(), "{o:?}");
    std::fs::remove_dir_all(&dir).unwrap();

    // With an /etc/mkinitrd.conf, setup.01.mkinitrd runs mkinitrd -F.
    let t = slackware_current();
    t.file(
        "/etc/mkinitrd.conf",
        "MODULE_LIST=\"ext4:nvme\"\nROOTDEV=\"/dev/nvme0n1p2\"\n",
    );
    let (v, b) = slackware_plan_from(&t, "nvme0n1", "nvme0n1", &[]);
    assert_eq!(
        s(&v, &["boot", "initramfs", "geninitrd", "runs"]),
        "mkinitrd"
    );
    assert_eq!(
        s(&v, &["boot", "initramfs", "geninitrd", "rootdev"]),
        "/dev/nvme0n1p2"
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(bt.contains("chroot /mnt/bko-target /sbin/mkinitrd -F /etc/mkinitrd.conf -k 7.3.5 -o /boot/initrd-7.3.5.img\n") && bt.contains("EFI/Slackware/initrd.gz"), "{bt}");
    assert!(!bt.contains("mkinitrd_command_generator"), "{bt}");
    assert!(
        bt.find("/sbin/mkinitrd -F").unwrap()
            < bt.find("rm -rf /mnt/bko-target/boot/initrd-tree\n")
                .expect(&bt),
        "{bt}"
    );
    // ... onto a disk named otherwise, mkinitrd.conf's ROOTDEV and
    // RESUMEDEV are problems too (the remade initrd would have them).
    t.file(
        "/etc/mkinitrd.conf",
        "MODULE_LIST=\"ext4:nvme\"\nROOTDEV=\"/dev/nvme0n1p2\"\nRESUMEDEV=\"/dev/nvme0n1p1\"\n",
    );
    let (v, b) = slackware_plan_from(&t, "nvme0n1", "sda", &[]);
    assert_eq!(
        s(&v, &["boot", "initramfs", "geninitrd", "resumedev"]),
        "/dev/nvme0n1p1"
    );
    for want in [
        "Slackware: /etc/mkinitrd.conf's ROOTDEV (the initrd's root) names /dev/nvme0n1p2, which is /dev/sda2 here, on a disk of the sd class, where the source's was of the nvme class, so the restored kernel will call it /dev/sda2, not /dev/nvme0n1p2; the restored initrd mounts / by the name it was made with (mkinitrd's -r, or the kernel's root=)",
        "Slackware: /etc/mkinitrd.conf's RESUMEDEV (the initrd's resume device) names /dev/nvme0n1p1, which is /dev/sda1 here",
    ] {
        assert!(
            b.problems.iter().any(|p| p.starts_with(want)),
            "{want}: {:?}",
            b.problems
        );
    }
    // ... and with LUKSDEV in it, the restore is refused (out of scope).
    t.file(
        "/etc/mkinitrd.conf",
        "LUKSDEV=\"/dev/nvme0n1p2\"\nROOTDEV=\"/dev/mapper/cryptroot\"\n",
    );
    let (_, b) = slackware_plan_from(&t, "nvme0n1", "nvme0n1", &[]);
    assert!(b.problems.iter().any(|p| p.starts_with("Slackware: geninitrd's initrd unlocks LUKS (/etc/mkinitrd.conf has LUKSDEV=/dev/nvme0n1p2)")), "{:?}", b.problems);

    // README_CRYPT's LVM on LUKS with no mkinitrd.conf: fstab's
    // /dev/cryptvg/root is an LV on a dm-crypt PV, which the command
    // generator would find and give -C for: refused by the stack under /.
    let mut v = run(&slackware_current(), true, FakeRunner::default());
    storage_edit(
        &mut v,
        "fstab",
        r#""spec":"/dev/nvme0n1p2","file":"/""#,
        r#""spec":"/dev/cryptvg/root","file":"/""#,
    );
    storage_edit(
        &mut v,
        "fstab",
        r#""resolves_to":"nvme0n1p2""#,
        r#""resolves_to":"dm-1""#,
    );
    storage_edit(
        &mut v,
        "dm_devices",
        "[]",
        r#"[{"name":"dm-0","kind":"dm","slaves":["nvme0n1p2"],"dm":{"dm_name":"luksnvme0n1p2","target":"crypt"}},{"name":"dm-1","kind":"dm","slaves":["dm-0"],"dm":{"dm_name":"cryptvg-root","target":"linear"}}]"#,
    );
    let b = slackware_plan_of(v.clone(), "nvme0n1", "nvme0n1", &[]);
    assert!(b.problems.iter().any(|p| p.starts_with("Slackware: geninitrd's initrd unlocks LUKS (fstab's / (/dev/cryptvg/root) is on dm-crypt luksnvme0n1p2)")), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(!bt.contains("mkinitrd_command_generator"), "{bt}");
    // ... the same stack on 15.0's mkinitrd arm (no -C recorded) too.
    let mut w = v.clone();
    set_at(
        &mut w,
        &["boot", "initramfs", "generator"],
        Value::from("mkinitrd"),
    );
    let b = slackware_plan_of(w, "nvme0n1", "nvme0n1", &[]);
    assert!(b.problems.iter().any(|p| p.starts_with("Slackware: mkinitrd's initrd unlocks LUKS (fstab's / (/dev/cryptvg/root) is on dm-crypt luksnvme0n1p2)")), "{:?}", b.problems);
    // An LV with no dm-crypt under it isn't LUKS.
    storage_edit(
        &mut v,
        "dm_devices",
        r#""target":"crypt""#,
        r#""target":"linear""#,
    );
    let b = slackware_plan_of(v, "nvme0n1", "nvme0n1", &[]);
    assert!(
        !b.problems.iter().any(|p| p.contains("LUKS")),
        "{:?}",
        b.problems
    );
    // fstab's / on /dev/mapper with nothing resolving it (no device in
    // fstab's line or the mounts): refused by the name.
    let mut v = run(&slackware_current(), true, FakeRunner::default());
    storage_edit(
        &mut v,
        "fstab",
        r#""spec":"/dev/nvme0n1p2","file":"/""#,
        r#""spec":"/dev/mapper/cryptroot","file":"/""#,
    );
    storage_edit(
        &mut v,
        "fstab",
        r#""resolves_to":"nvme0n1p2""#,
        r#""resolves_to":null"#,
    );
    set_at(&mut v, &["storage", "mounts"], Value::Arr(Vec::new()));
    let b = slackware_plan_of(v, "nvme0n1", "nvme0n1", &[]);
    assert!(b.problems.iter().any(|p| p.starts_with("Slackware: geninitrd's initrd unlocks LUKS (fstab's / is /dev/mapper/cryptroot, on /dev/mapper)")), "{:?}", b.problems);

    // AUTO_REMOVE_INITRD_TREE=false, or a source that kept a tree: not
    // removed.
    let t = slackware_current();
    t.file(
        "/etc/default/geninitrd",
        GENINITRD_DEFAULT.replace(
            "AUTO_REMOVE_INITRD_TREE=true",
            "AUTO_REMOVE_INITRD_TREE=false",
        ),
    );
    let (_, b) = slackware_plan_from(&t, "nvme0n1", "nvme0n1", &[]);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        bt.contains("mkinitrd_command_generator.sh -k 7.3.5")
            && !bt.contains("rm -rf /mnt/bko-target/boot/initrd-tree"),
        "{bt}"
    );
    let t = slackware_current();
    t.file(
        "/boot/initrd-tree/command_line",
        "mkinitrd -c -k 7.3.5 -o /boot/initrd-7.3.5.img\n",
    );
    let (v, b) = slackware_plan_from(&t, "nvme0n1", "nvme0n1", &[]);
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "geninitrd");
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        bt.contains("mkinitrd_command_generator.sh -k 7.3.5")
            && !bt.contains("rm -rf /mnt/bko-target/boot/initrd-tree"),
        "{bt}"
    );

    // GENERATOR=dracut: not run; the restored images stay, and so do the
    // ESP's copies.
    let t = slackware_current();
    t.file(
        "/etc/default/geninitrd",
        GENINITRD_DEFAULT.replace("GENERATOR=mkinitrd", "GENERATOR=dracut"),
    );
    let (v, b) = slackware_plan_from(&t, "nvme0n1", "nvme0n1", &[]);
    assert_eq!(s(&v, &["boot", "initramfs", "geninitrd", "runs"]), "dracut");
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        !bt.contains("dracut")
            && !bt.contains("mkinitrd")
            && !bt.contains("EFI/Slackware/initrd.gz"),
        "{bt}"
    );
    assert!(b.notes.iter().any(|n| n.starts_with("Slackware: geninitrd's GENERATOR=dracut (/var/lib/pkgtools/setup/setup.01.mkinitrd runs dracut) isn't one bko-holt load runs")), "{:?}", b.notes);

    // An executable override script runs in setup.01.mkinitrd's place: not
    // run here either.
    let t = slackware_current();
    t.file(
        "/etc/default/geninitrd",
        format!("{GENINITRD_DEFAULT}GENINITRD_OVERRIDE_SCRIPT=/usr/local/sbin/geninitrd-custom\n"),
    )
    .file("/usr/local/sbin/geninitrd-custom", "#!/bin/sh\n");
    std::fs::set_permissions(
        t.p("/usr/local/sbin/geninitrd-custom"),
        <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o755),
    )
    .unwrap();
    let (v, b) = slackware_plan_from(&t, "nvme0n1", "nvme0n1", &[]);
    assert_eq!(
        s(&v, &["boot", "initramfs", "geninitrd", "runs"]),
        "override"
    );
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        !bt.contains("mkinitrd") && !bt.contains("EFI/BOOT/initrd.gz"),
        "{bt}"
    );
    assert!(
        b.notes.iter().any(|n| n.starts_with(
            "Slackware: geninitrd runs GENINITRD_OVERRIDE_SCRIPT=/usr/local/sbin/geninitrd-custom"
        )),
        "{:?}",
        b.notes
    );

    // A kernel whose modules are gone: its image stays.
    let t = slackware_current();
    std::fs::remove_dir_all(t.p("/lib/modules/7.3.5")).unwrap();
    let (_, b) = slackware_plan_from(&t, "nvme0n1", "nvme0n1", &[]);
    let bt: String = b.stage(Stage::Boot).iter().map(Cmd::shell).collect();
    assert!(
        !bt.contains("mkinitrd") && !bt.contains("EFI/BOOT/initrd.gz"),
        "{bt}"
    );
    assert!(b.notes.iter().any(|n| n == "Slackware: /boot/initrd-7.3.5.img is for kernel 7.3.5, which has no /lib/modules/7.3.5, so it stays as restored"), "{:?}", b.notes);

    // Without geninitrd's image (a 15.0-style /boot/initrd.gz only), the
    // mkinitrd arm reads it, as on 15.0.
    let t = slackware_current();
    std::fs::remove_file(t.p("/boot/initrd.gz")).unwrap();
    std::fs::rename(t.p("/boot/initrd-7.3.5.img"), t.p("/boot/initrd.gz")).unwrap();
    std::fs::remove_file(t.p("/boot/initrd-generic.img")).unwrap();
    let (v, _) = slackware_plan_from(&t, "nvme0n1", "nvme0n1", &[]);
    assert_eq!(s(&v, &["boot", "initramfs", "generator"]), "mkinitrd");
    let ev: Vec<&str> = arr(&v, &["boot", "initramfs", "evidence"])
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        ev.contains(&"/usr/sbin/geninitrd exists, but /boot has no initrd-VERSION.img it made"),
        "{ev:?}"
    );

    // Onto a disk named otherwise: elilo.conf's root= and fstab's names
    // are problems, as on 15.0 (Decision 5).
    let (_, b) = slackware_plan_from(&slackware_current(), "nvme0n1", "sda", &[]);
    for want in [
        "EFI/Slackware/elilo.conf's root= in append= names /dev/nvme0n1p2, which is /dev/sda2 here",
        "fstab's /boot/efi names /dev/nvme0n1p1, which is /dev/sda1 here",
    ] {
        assert!(
            b.problems.iter().any(|p| p.contains(want)),
            "{want}: {:?}",
            b.problems
        );
    }
    // -current boots with geninitrd's initrd, which mounts / by the name
    // it was made with: the problem says so, not "no initrd".
    assert!(
        b.problems.iter().all(|p| !p.contains("it has no initrd"))
            && b.problems
                .iter()
                .any(|p| p.contains("the restored initrd mounts / by the name it was made with")),
        "{:?}",
        b.problems
    );
}
