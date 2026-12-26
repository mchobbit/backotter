//! Facts for the tests of the layout's half: the three real machines, put
//! together by hand from their backups, and small changes to them.

use super::conf::{Cmdline, Config, Mke2fs, Shell};
use super::facts::{Esp, EspFile, Facts, LvmDevice};
use super::fdisk::{Disk, Form, Part, PartKind, TableKind};
use super::grubcfg::GrubFacts;
use super::lvm::{LvmCommands, LvmGroup, LvmVolume, VgText};
use super::mountlist::{MountRow, RowSize};
use super::tables::{DfRow, FstabLine, InodeRow, Mbr, Mounted, Swap};
use super::{Answers, Bad, Found, Stop, make, names, volumes};
use crate::json::{self, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const ROOT: &str = "5dac49a0-9320-405a-8aea-f90d880a43b0";
pub(crate) const BOOT: &str = "792b8695-24e4-43bf-8003-0151b424a789";
pub(crate) const SWAP: &str = "652d9ab8-3955-4d1b-9641-56440532510d";

pub(crate) fn bad<T>(why: &str) -> Found<T> {
    Found::Bad(Bad::Unreadable {
        what: "a file".into(),
        why: why.into(),
    })
}

pub(crate) fn shell(all: &[(&str, &str)]) -> Found<Shell> {
    let mut out = Shell::default();
    for (k, v) in all {
        out.set(k, (*v).into());
    }
    Found::Here(out)
}

pub(crate) fn cmdline(text: &str) -> Cmdline {
    let word = |w: &str| match w.split_once('=') {
        Some((k, v)) => (k.to_string(), Some(v.to_string())),
        None => (w.to_string(), None),
    };
    text.split_whitespace().map(word).collect()
}

/// `DEVICE MOUNT FORMAT SIZE [ID]`, added to F's mountlist.
pub(crate) fn row(f: &mut Facts, text: &str) {
    let w: Vec<&str> = text.split_whitespace().collect();
    let size = match w[3] {
        "lvm" => RowSize::Lvm,
        "raid" => RowSize::Raid,
        n => RowSize::Kib(n.parse().unwrap()),
    };
    let rows = here(&mut f.mountlist);
    let line = u32::try_from(rows.len() + 1).unwrap();
    rows.push(MountRow {
        device: w[0].into(),
        mount: w[1].into(),
        listed: None,
        format: w[2].into(),
        size,
        id: w.get(4).map(ToString::to_string),
        line,
        odd: None,
    });
}

/// A line of fstab, the last two fields left out.
pub(crate) fn line(f: &mut Facts, text: &str) {
    let w: Vec<&str> = text.split_whitespace().collect();
    let lines = here(&mut f.fstab);
    let n = u32::try_from(lines.len() + 1).unwrap();
    lines.push(FstabLine {
        spec: w[0].into(),
        file: w[1].into(),
        fstype: w[2].into(),
        options: w[3].into(),
        freq: 0,
        passno: w.get(4).map_or(0, |p| p.parse().unwrap()),
        line: n,
    });
}

/// `SOURCE TARGET TYPE OPTIONS`.
pub(crate) fn mount(f: &mut Facts, text: &str) {
    let w: Vec<&str> = text.split_whitespace().collect();
    here(&mut f.mounts).push(Mounted {
        source: w[0].into(),
        target: w[1].into(),
        fstype: w[2].into(),
        options: w[3].into(),
    });
}

/// What F has, an empty one if it has none.
pub(crate) fn here<T: Default>(f: &mut Found<T>) -> &mut T {
    if !matches!(f, Found::Here(_)) {
        *f = Found::Here(T::default());
    }
    match f {
        Found::Here(v) => v,
        _ => unreachable!(),
    }
}

pub(crate) fn below(f: &mut Facts, dir: &str, files: u64) {
    f.names.below.insert(dir.into(), files);
}

pub(crate) fn keep(f: &mut Facts, names: &str) {
    for n in names.split_whitespace() {
        f.names.kept.insert(n.into(), Some(1));
    }
}

/// A row of `df`.
pub(crate) fn free(
    f: &mut Facts,
    device: &str,
    target: &str,
    total: u64,
    used: u64,
    available: u64,
) {
    here(&mut f.df).push(DfRow {
        device: device.into(),
        kind: String::new(),
        target: target.into(),
        total,
        used,
        available,
    });
}

/// A row of `df -i`.
pub(crate) fn inodes(f: &mut Facts, device: &str, all: u64, used: u64) {
    here(&mut f.df_inodes).push(InodeRow {
        device: device.into(),
        target: String::new(),
        all,
        used: Some(used),
    });
}

/// A block of fdisk's: PARTS as `NUMBER START SECTORS TYPE`, a `*` before
/// the number for the active one.
pub(crate) fn disk(device: &str, bytes: u64, table: TableKind, id: &str, parts: &[&str]) -> Disk {
    let ends_so = device.ends_with(|c: char| c.is_ascii_digit());
    let part = |text: &&str| {
        let active = text.starts_with('*');
        let mut w = text.trim_start_matches('*').splitn(4, ' ');
        let mut number = || w.next().unwrap().parse::<u64>().unwrap();
        let (n, start, sectors) = (number(), number(), number());
        let kind = w.next().unwrap();
        Part {
            device: format!("{device}{}{n}", if ends_so { "p" } else { "" }),
            number: u32::try_from(n).unwrap(),
            start,
            sectors,
            active,
            kind: if table == TableKind::Dos {
                PartKind::Mbr(u8::from_str_radix(kind, 16).unwrap())
            } else {
                PartKind::Gpt(kind.into())
            },
        }
    };
    Disk {
        device: device.into(),
        bytes,
        sector_size: Some(512),
        model: None,
        form: Form::Exact,
        id: Some(id.into()),
        parts: parts.iter().map(part).collect(),
        table: Some(table),
        fault: None,
    }
}

pub(crate) fn no_table(device: &str, bytes: u64) -> Disk {
    Disk {
        form: Form::NoTable,
        table: None,
        id: None,
        parts: Vec::new(),
        ..disk(device, bytes, TableKind::Gpt, "", &[])
    }
}

fn grub(modules: &str, uuids: &str, line: &str, lang: Option<&str>) -> Found<GrubFacts> {
    Found::Here(GrubFacts {
        lang_odd: false,
        modules: modules.split_whitespace().map(Into::into).collect(),
        fs_uuids: uuids.split_whitespace().map(Into::into).collect(),
        cmdline: cmdline(line),
        lang: lang.map(Into::into),
        menu: true,
        bls: false,
        kernels: BTreeSet::new(),
        entries: Vec::new(),
    })
}

fn mke2fs(small_1k: bool) -> Found<Mke2fs> {
    let map = |all: &[(&str, &str)]| -> BTreeMap<String, String> {
        let own = |(k, v): &(&str, &str)| ((*k).to_string(), (*v).to_string());
        all.iter().map(own).collect()
    };
    let base = "sparse_super,large_file,filetype,resize_inode,dir_index,ext_attr";
    let ext4 = "has_journal,extent,huge_file,flex_bg,metadata_csum,64bit,dir_nlink,extra_isize";
    let small: &[(&str, &str)] = if small_1k {
        &[("blocksize", "1024"), ("inode_ratio", "4096")]
    } else {
        &[("inode_ratio", "4096")]
    };
    Found::Here(Mke2fs {
        defaults: map(&[
            ("base_features", base),
            ("default_mntopts", "acl,user_xattr"),
            ("blocksize", "4096"),
            ("inode_size", "256"),
            ("inode_ratio", "16384"),
        ]),
        types: BTreeMap::from([
            ("ext3".into(), map(&[("features", "has_journal")])),
            ("ext4".into(), map(&[("features", ext4)])),
            ("small".into(), map(small)),
            ("floppy".into(), map(&[("blocksize", "1024")])),
        ]),
    })
}

/// What the three have in common.
fn machine(uefi: bool, serial: &str, made: &str) -> Facts {
    let mut f = Facts {
        serial: Some(serial.into()),
        made: Some(made.into()),
        records_sha256: crate::sha256::hex(serial.as_bytes()),
        config: Found::Here(Config {
            boot_type: Some(if uefi { "UEFI" } else { "BIOS" }.into()),
            loader_device: Some("/dev/vda".into()),
            loader_name: Some("GRUB".into()),
            loader_version: None,
            xattrs: true,
            acls: true,
            star: false,
        }),
        mountlist: Found::Here(Vec::new()),
        lvm_commands: Found::Absent,
        mdstat: Found::Here(Vec::new()),
        crypttab: Found::Absent,
        fstab: Found::Here(Vec::new()),
        mounts: Found::Here(Vec::new()),
        include: Some("/".into()),
        ..Facts::default()
    };
    keep(&mut f, "etc/fstab");
    keep(&mut f, &names::TOP.join(" "));
    for (dir, n) in [("", 40), ("usr", 90_000), ("etc", 1500), ("var", 4000)] {
        below(&mut f, dir, n);
    }
    f
}

/// Debian 12: BIOS, MBR, ext4 `/boot` and `/`, swap.
pub(crate) fn deb() -> Facts {
    let mut f = machine(false, "deb-1", "Tue Dec 22 06:19:58 AM UTC 2026");
    row(&mut f, &format!("/dev/vda3 / ext4 13775872 {ROOT}"));
    row(&mut f, &format!("/dev/vda1 /boot ext4 999424 {BOOT}"));
    row(&mut f, &format!("/dev/vda2 swap swap 1999868 {SWAP}"));
    f.mbr = Found::Here(Mbr {
        signature: 0x6fbf_c5db,
        core_sector: 1,
        grub: true,
    });
    f.exclude = Some("|/mnt/work".into());
    f.fdisk = Found::Here(vec![
        disk(
            "/dev/vda",
            17_179_869_184,
            TableKind::Dos,
            "6fbfc5db",
            &[
                "*1 2048 1998848 83",
                "2 2000896 3999744 82",
                "3 6000640 27551744 83",
            ],
        ),
        no_table("/dev/vdb", 12_884_901_888),
        no_table("/dev/ram0", 4_194_304),
    ]);
    let kib = [
        ("vda", 16_777_216),
        ("vda1", 999_424),
        ("vda2", 1_999_872),
        ("vda3", 13_775_872),
        ("vdb", 12_582_912),
        ("sr0", 1_048_575),
    ];
    f.partitions = Found::Here(kib.map(|(n, k)| (n.into(), k)).into());
    free(&mut f, "/dev/vda3", "/", 13_453_016, 1_932_948, 10_814_892);
    free(&mut f, "/dev/vda1", "/boot", 964_900, 93_608, 804_940);
    inodes(&mut f, "/dev/vda3", 861_568, 42053);
    inodes(&mut f, "/dev/vda1", 62464, 356);
    f.swaps = Found::Here(vec![Swap {
        path: "/dev/vda2".into(),
        kind: "partition".into(),
        kib: 1_999_868,
    }]);
    f.cmdline = Found::Here(cmdline(&format!(
        "BOOT_IMAGE=/vmlinuz-6.1.0-58-amd64 root=UUID={ROOT} ro console=tty0 quiet"
    )));
    line(&mut f, &format!("UUID={ROOT} / ext4 errors=remount-ro 1"));
    line(&mut f, &format!("UUID={BOOT} /boot ext4 defaults 2"));
    line(&mut f, &format!("UUID={SWAP} none swap sw"));
    line(&mut f, "/dev/sr0 /media/cdrom0 udf,iso9660 user,noauto");
    line(&mut f, "/dev/sr1 /media/cdrom1 udf,iso9660 user,noauto");
    mount(&mut f, "/dev/vda3 / ext4 rw,relatime,errors=remount-ro");
    mount(&mut f, "/dev/vda1 /boot ext4 rw,relatime");
    mount(&mut f, "/dev/vdb /mnt/work ext4 rw,relatime");
    f.os_release = shell(&[
        ("ID", "debian"),
        ("VERSION_ID", "12"),
        ("VERSION_CODENAME", "bookworm"),
        ("PRETTY_NAME", "Debian GNU/Linux 12 (bookworm)"),
    ]);
    f.hostname = Found::Here("deb12".into());
    let distributor = "`lsb_release -i -s 2> /dev/null || echo Debian`";
    f.default_grub = shell(&[
        ("GRUB_DISTRIBUTOR", distributor),
        ("GRUB_CMDLINE_LINUX_DEFAULT", "quiet"),
    ]);
    f.resume = shell(&[("RESUME", &format!("UUID={SWAP}"))]);
    f.mke2fs = mke2fs(true);
    let line = format!("root=UUID={ROOT} ro console=tty0 quiet");
    f.grub_cfg = BTreeMap::from([(
        "/boot/grub/grub.cfg".into(),
        grub("part_msdos ext2", BOOT, &line, None),
    )]);
    keep(
        &mut f,
        "boot/grub/grub.cfg boot/vmlinuz-6.1.0-57-amd64 boot/vmlinuz-6.1.0-58-amd64 \
         usr/lib/modules/6.1.0-57-amd64 usr/lib/modules/6.1.0-58-amd64 usr/sbin/mkinitramfs \
         usr/share/initramfs-tools/hooks usr/lib/x86_64-linux-gnu/ld-linux-x86-64.so.2 \
         var/lib/dpkg/info/initramfs-tools.md5sums var/lib/dpkg/status",
    );
    below(&mut f, "boot", 320);
    f
}

pub(crate) const UROOT: &str = "29c1c826-d4e3-460d-bc21-c0c1df419ae1";
const SHIM: &str = "6fe6e1bcbe6cf6baec8e056d40361ca1aa715cc04ddcc2855351de060b84350b";
const GRUB: &str = "a831af01e4fb5e3c9457120e1d08ea13d98a0a47b62728c284b7f502d535965c";

pub(crate) fn loader(path: &str, size: u64, sha256: &str) -> EspFile {
    EspFile {
        path: path.into(),
        size: Some(size),
        sha256: Some(sha256.into()),
    }
}

pub(crate) fn plain(path: &str) -> EspFile {
    EspFile {
        path: path.into(),
        size: None,
        sha256: None,
    }
}

/// Ubuntu 24.04: UEFI, GPT, ESP, ext4 `/`, a swap file.
pub(crate) fn ubuefi() -> Facts {
    let mut f = machine(true, "ubuefi-1", "Tue Dec 22 10:45:58 AM UTC 2026");
    row(&mut f, &format!("/dev/vda2 / ext4 15993856 {UROOT}"));
    row(&mut f, "/dev/vda1 /boot/efi vfat 781312 DF75-11F7");
    f.exclude = Some("|/mnt/work".into());
    f.fdisk = Found::Here(vec![
        disk(
            "/dev/vda",
            17_179_869_184,
            TableKind::Gpt,
            "48334649-cf12-462e-ac15-9e95ec9245a6",
            &[
                "1 2048 1562624 EFI System",
                "2 1564672 31987712 Linux filesystem",
            ],
        ),
        no_table("/dev/vdb", 10_737_418_240),
    ]);
    let kib = [
        ("vda", 16_777_216),
        ("vda1", 781_312),
        ("vda2", 15_993_856),
        ("vdb", 10_485_760),
    ];
    f.partitions = Found::Here(kib.map(|(n, k)| (n.into(), k)).into());
    free(&mut f, "/dev/vda2", "/", 15_636_320, 5_814_688, 9_005_556);
    free(&mut f, "/dev/vda1", "/boot/efi", 779_748, 6288, 773_460);
    inodes(&mut f, "/dev/vda2", 999_744, 141_854);
    inodes(&mut f, "/dev/vda1", 0, 0);
    f.swaps = Found::Here(vec![Swap {
        path: "/swap.img".into(),
        kind: "file".into(),
        kib: 2_097_148,
    }]);
    f.cmdline = Found::Here(cmdline(&format!(
        "BOOT_IMAGE=/boot/vmlinuz-6.8.0-149-generic root=UUID={UROOT} ro console=tty0"
    )));
    line(
        &mut f,
        &format!("/dev/disk/by-uuid/{UROOT} / ext4 defaults 1"),
    );
    line(
        &mut f,
        "/dev/disk/by-uuid/DF75-11F7 /boot/efi vfat defaults 1",
    );
    line(&mut f, "/swap.img none swap sw");
    mount(&mut f, "/dev/vda2 / ext4 rw,relatime");
    let options = "rw,relatime,fmask=0022,dmask=0022,codepage=437,shortname=mixed";
    mount(&mut f, &format!("/dev/vda1 /boot/efi vfat {options}"));
    f.os_release = shell(&[
        ("ID", "ubuntu"),
        ("VERSION_ID", "24.04"),
        ("VERSION_CODENAME", "noble"),
        ("PRETTY_NAME", "Ubuntu 24.04.5 LTS"),
    ]);
    f.hostname = Found::Here("ubuntu24-uefi".into());
    let distributor = "`( . /etc/os-release; echo ${NAME:-Ubuntu} ) 2>/dev/null || echo Ubuntu`";
    f.default_grub = shell(&[("GRUB_DISTRIBUTOR", distributor)]);
    f.crypttab = Found::Here(Vec::new());
    f.mke2fs = mke2fs(false);
    let line = format!("root=UUID={UROOT} ro console=tty0");
    f.grub_cfg = BTreeMap::from([(
        "/boot/grub/grub.cfg".into(),
        grub("part_gpt ext2", UROOT, &line, Some("en_US")),
    )]);
    f.esps = vec![Esp {
        mount: "/boot/efi".into(),
        files: vec![
            loader("EFI/BOOT/BOOTX64.EFI", 966_664, SHIM),
            plain("EFI/BOOT/fbx64.efi"),
            plain("EFI/BOOT/mmx64.efi"),
            plain("EFI/ubuntu/BOOTX64.CSV"),
            plain("EFI/ubuntu/grub.cfg"),
            loader("EFI/ubuntu/grubx64.efi", 2_660_232, GRUB),
            plain("EFI/ubuntu/mmx64.efi"),
            loader("EFI/ubuntu/shimx64.efi", 966_664, SHIM),
        ],
        csv: BTreeMap::from([(
            "ubuntu".into(),
            Found::Here(vec![("shimx64.efi".into(), "Ubuntu".into())]),
        )]),
        stubs: BTreeMap::from([("ubuntu".into(), grub("", UROOT, "", None))]),
    }];
    keep(
        &mut f,
        "boot/grub/grub.cfg boot/vmlinuz-6.8.0-139-generic boot/vmlinuz-6.8.0-149-generic \
         usr/lib/modules/6.8.0-139-generic usr/lib/modules/6.8.0-149-generic \
         usr/sbin/mkinitramfs usr/share/initramfs-tools/hooks etc/multipath.conf \
         var/lib/dpkg/info/initramfs-tools.md5sums var/lib/dpkg/status \
         usr/lib/x86_64-linux-gnu/ld-linux-x86-64.so.2",
    );
    below(&mut f, "boot/efi", 8);
    f
}

pub(crate) const PV: &str = "Opv0gf-8lPn-3dRy-HpWI-y9p3-oQj1-dNIkb9";
const GROUP: &str = r#"{"name": "rl_rocky10-lvm", "id": "Wfc2aK-2Gx5-e2kH-igAz-2J0l-wglj-3ALCv0",
 "seqno": 3, "format": "lvm2", "status": ["RESIZEABLE", "READ", "WRITE"], "flags": [],
 "extent_size_bytes": 4194304, "max_lv": 0, "max_pv": 0, "metadata_copies": 0,
 "physical_volumes": [{"name": "pv0", "id": "Opv0gf-8lPn-3dRy-HpWI-y9p3-oQj1-dNIkb9",
  "device_hint": "/dev/vda3", "dev_size_bytes": 16102981632, "pe_start_bytes": 1048576,
  "pe_count": 3839, "status": ["ALLOCATABLE"]}],
 "logical_volumes": [
  {"name": "swap", "id": "Kz85h6-WNR2-UxAH-wJaT-jzpA-43Kh-iCVpV8",
   "status": ["READ", "WRITE", "VISIBLE"], "flags": [], "size_bytes": 1719664640,
   "creation_host": "localhost.localdomain", "creation_time": 1793888212,
   "segments": [{"start_extent": 0, "extent_count": 410, "type": "striped",
                 "stripe_count": 1, "stripes": ["pv0", 0]}]},
  {"name": "root", "id": "c5h20L-RMof-HjoR-2AVL-cOiQ-6du2-fdr27q",
   "status": ["READ", "WRITE", "VISIBLE"], "flags": [], "size_bytes": 14382268416,
   "creation_host": "localhost.localdomain", "creation_time": 1793888212,
   "segments": [{"start_extent": 0, "extent_count": 3429, "type": "striped",
                 "stripe_count": 1, "stripes": ["pv0", 410]}]}],
 "creation_host": "rocky10-lvm", "creation_time": 1793957150}"#;
pub(crate) const LV_ROOT: &str = "/dev/mapper/rl_rocky10--lvm-root";
pub(crate) const LV_SWAP: &str = "/dev/mapper/rl_rocky10--lvm-swap";
pub(crate) const XROOT: &str = "ed2eba30-f65c-4d0c-a038-a32055e08142";
pub(crate) const XBOOT: &str = "b9bbcd69-0048-4f7c-88f7-078ffceaf78e";
const XSWAP: &str = "b045d99f-7cde-44c8-a429-cfdb710efa38";

/// Rocky 10: BIOS, GPT, XFS `/boot`, XFS `/` and swap on LVM, `SELinux`.
#[allow(clippy::too_many_lines)]
pub(crate) fn rlvm() -> Facts {
    let mut f = machine(false, "rlvm-1", "Tue Dec 22 10:47:19 AM UTC 2026");
    row(&mut f, &format!("/dev/vda3 lvm lvm 15725568 {PV}"));
    row(&mut f, &format!("{LV_ROOT} / xfs lvm {XROOT}"));
    row(&mut f, &format!("/dev/vda2 /boot xfs 1048576 {XBOOT}"));
    row(&mut f, &format!("{LV_SWAP} swap swap lvm {XSWAP}"));
    if let Found::Here(c) = &mut f.config {
        c.loader_version = Some("grub2-install (GRUB) 2.12".into());
    }
    f.mbr = Found::Here(Mbr {
        signature: 0,
        core_sector: 2048,
        grub: true,
    });
    f.exclude = Some("|/mnt/work".into());
    f.fdisk = Found::Here(vec![
        disk(
            "/dev/vda",
            17_179_869_184,
            TableKind::Gpt,
            "38593463-1ce1-4f69-b7fd-dc78158014ff",
            &[
                "1 2048 2048 BIOS boot",
                "2 4096 2097152 Linux extended boot",
                "3 2101248 31451136 Linux LVM",
            ],
        ),
        no_table("/dev/vdb", 10_737_418_240),
        no_table(LV_ROOT, 14_382_268_416),
        no_table(LV_SWAP, 1_719_664_640),
    ]);
    let kib = [
        ("vda", 16_777_216),
        ("vda1", 1024),
        ("vda2", 1_048_576),
        ("vda3", 15_725_568),
        ("vdb", 10_485_760),
        ("dm-0", 14_045_184),
        ("dm-1", 1_679_360),
    ];
    f.partitions = Found::Here(kib.map(|(n, k)| (n.into(), k)).into());
    free(&mut f, LV_ROOT, "/", 13_979_648, 2_300_532, 11_679_116);
    free(&mut f, "/dev/vda2", "/boot", 983_040, 442_040, 541_000);
    f.swaps = Found::Here(vec![Swap {
        path: "/dev/dm-1".into(),
        kind: "partition".into(),
        kib: 1_679_356,
    }]);
    let words = format!(
        "root={LV_ROOT} ro resume=UUID={XSWAP} rd.lvm.lv=rl_rocky10-lvm/root \
         rd.lvm.lv=rl_rocky10-lvm/swap console=tty0"
    );
    let image = "BOOT_IMAGE=(hd0,gpt2)/vmlinuz-6.12.0-264.25.1.el10_3.x86_64";
    f.cmdline = Found::Here(cmdline(&format!("{image} {words}")));
    f.kernel_cmdline = Found::Here(cmdline(&words));
    line(&mut f, &format!("UUID={XROOT} / xfs defaults"));
    line(&mut f, &format!("UUID={XBOOT} /boot xfs defaults"));
    line(&mut f, &format!("UUID={XSWAP} none swap defaults"));
    let options = "rw,relatime,seclabel,attr2,inode64,logbufs=8,logbsize=32k,noquota";
    mount(&mut f, &format!("{LV_ROOT} / xfs {options}"));
    mount(&mut f, &format!("/dev/vda2 /boot xfs {options}"));
    f.os_release = shell(&[
        ("ID", "rocky"),
        ("VERSION_ID", "10.3"),
        ("PRETTY_NAME", "Rocky Linux 10.3 (Red Quartz)"),
    ]);
    f.hostname = Found::Here("rocky10-lvm".into());
    let distributor = "$(sed 's, release .*$,,g' /etc/system-release)";
    f.default_grub = shell(&[("GRUB_DISTRIBUTOR", distributor)]);
    f.selinux = shell(&[("SELINUX", "enforcing"), ("SELINUXTYPE", "targeted")]);
    f.mke2fs = mke2fs(false);
    f.grub_cfg = BTreeMap::from([(
        "/boot/grub2/grub.cfg".into(),
        grub("part_gpt xfs", XBOOT, "", None),
    )]);
    if let Some(Found::Here(g)) = f.grub_cfg.get_mut("/boot/grub2/grub.cfg") {
        g.bls = true;
    }
    f.loader_entries = ["211.73.1.el10_2", "264.25.1.el10_3", "55.12.1.el10_0"]
        .map(|v| {
            let name = format!("6.12.0-{v}.x86_64.conf");
            (name, grub("", "", &words, None))
        })
        .into();
    here(&mut f.config).star = true;
    f.names.bigs = [(String::new(), 1), ("usr".into(), 3)].into();
    f.lvm_commands = Found::Here(LvmCommands {
        pvs: vec!["/dev/vda3".into()],
        groups: vec![LvmGroup {
            name: "rl_rocky10-lvm".into(),
            extent_bytes: Some(4 << 20),
            pvs: vec!["/dev/vda3".into()],
        }],
        volumes: ["swap", "root"].map(volume).into(),
    });
    let text = VgText {
        group: json::parse(GROUP).unwrap(),
        odd: Vec::new(),
    };
    f.lvm_backups = BTreeMap::from([("rl_rocky10-lvm".into(), Found::Here(text))]);
    f.lvm_devices = Found::Here(vec![LvmDevice {
        kind: "devname".into(),
        device: "/dev/vda3".into(),
    }]);
    keep(
        &mut f,
        "boot/grub2/grub.cfg boot/vmlinuz-6.12.0-211.73.1.el10_2.x86_64 \
         boot/vmlinuz-6.12.0-264.25.1.el10_3.x86_64 boot/vmlinuz-6.12.0-55.12.1.el10_0.x86_64 \
         boot/vmlinuz-0-rescue-a5d0a11eb68c4e1c8f0a4a1d1ff6ba0c \
         usr/lib/modules/6.12.0-211.73.1.el10_2.x86_64 \
         usr/lib/modules/6.12.0-264.25.1.el10_3.x86_64 \
         usr/lib/modules/6.12.0-55.12.1.el10_0.x86_64 usr/bin/dracut \
         usr/lib/dracut/dracut-init.sh usr/lib64/ld-linux-x86-64.so.2 \
         usr/lib/sysimage/rpm var/lib/rpm",
    );
    below(&mut f, "boot", 330);
    f
}

/// A second disk for F, `vdb`, with the group NAME and its volumes LVS, of
/// 400 MiB each.
pub(crate) fn data_group(f: &mut Facts, name: &str, lvs: &[&str]) {
    let pv = "Data00-8lPn-3dRy-HpWI-y9p3-oQj1-dNIkb9";
    row(f, &format!("/dev/vdb1 lvm lvm 10483712 {pv}"));
    let vdb = disk(
        "/dev/vdb",
        10_737_418_240,
        TableKind::Gpt,
        "aaaaaaaa-1ce1-4f69-b7fd-dc78158014ff",
        &["1 2048 20967424 Linux LVM"],
    );
    here(&mut f.fdisk)[1] = vdb;
    here(&mut f.partitions).push(("vdb1".into(), 10_483_712));
    for lv in lvs {
        let path = format!("/dev/mapper/{}", volumes::dm_name(name, lv));
        here(&mut f.fdisk).push(no_table(&path, 100 << 22));
    }
    let mut g = json::parse(GROUP).unwrap();
    set(&mut g, "/name", name);
    set(&mut g, "/id", "Data01-2Gx5-e2kH-igAz-2J0l-wglj-3ALCv0");
    set(&mut g, "/physical_volumes/0/id", pv);
    set(&mut g, "/physical_volumes/0/device_hint", "/dev/vdb1");
    set(
        &mut g,
        "/physical_volumes/0/dev_size_bytes",
        10_735_321_088u64,
    );
    set(&mut g, "/physical_volumes/0/pe_count", 2559u64);
    let one = at(&g, "/logical_volumes/1").clone();
    let lv = |(i, lv): (usize, &&str)| {
        let mut one = one.clone();
        set(&mut one, "/name", *lv);
        let id = format!("Data1{i}-RMof-HjoR-2AVL-cOiQ-6du2-fdr27q");
        set(&mut one, "/id", id);
        set(&mut one, "/size_bytes", 100u64 << 22);
        set(&mut one, "/segments/0/extent_count", 100u64);
        set(&mut one, "/segments/0/stripes/1", 100 * i as u64);
        one
    };
    let lvs: Vec<Value> = lvs.iter().enumerate().map(lv).collect();
    set(&mut g, "/logical_volumes", Value::Arr(lvs));
    let text = VgText {
        group: g,
        odd: Vec::new(),
    };
    f.lvm_backups.insert(name.into(), Found::Here(text));
}

pub(crate) fn volume(name: &str) -> LvmVolume {
    LvmVolume {
        group: "rl_rocky10-lvm".into(),
        name: name.into(),
        size: None,
    }
}

/// F without its log.
pub(crate) fn no_log(mut f: Facts) -> Facts {
    f.fdisk = Found::Absent;
    f.mounts = Found::Absent;
    f.cmdline = Found::Absent;
    f.swaps = Found::Absent;
    f.mdstat = Found::Absent;
    f.partitions = Found::Absent;
    f.df = Found::Absent;
    f.df_inodes = Found::Absent;
    (f.include, f.own_list) = (None, None);
    (f.exclude, f.left_out) = (None, None);
    f
}

/// F, a `deb`, as a system of Red Hat's family that was never restored with `/` on ext4.
pub(crate) fn red_hat(f: &mut Facts) {
    f.os_release = shell(&[
        ("ID", "fedora"),
        ("VERSION_ID", "44"),
        ("PRETTY_NAME", "Fedora Linux 44 (Server Edition)"),
    ]);
    keep(f, "boot/grub2/grub.cfg usr/bin/dracut");
    let all = std::mem::take(&mut f.grub_cfg).into_values();
    f.grub_cfg = all.map(|g| ("/boot/grub2/grub.cfg".into(), g)).collect();
}

/// F, a `deb`, with KIND instead of the ext4 for `/`, as `mount` and `df` have it.
pub(crate) fn root_is(f: &mut Facts, kind: &str, options: &str) {
    let rows = here(&mut f.mountlist).iter_mut();
    let own = rows.filter(|r| r.mount == "/");
    own.for_each(|r| r.format = kind.into());
    let lines = here(&mut f.fstab).iter_mut().filter(|l| l.file == "/");
    lines.for_each(|l| (l.fstype, l.options) = (kind.into(), "defaults".into()));
    let mounts = here(&mut f.mounts).iter_mut().filter(|m| m.target == "/");
    mounts.for_each(|m| (m.fstype, m.options) = (kind.into(), options.into()));
    here(&mut f.df_inodes).retain(|r| r.target != "/dev/vda3" && r.device != "/dev/vda3");
    let kib = match kind {
        "btrfs" => 13_775_872,
        "f2fs" => 13_773_824,
        _ => 13_770_748,
    };
    let df = here(&mut f.df).iter_mut().filter(|r| r.target == "/");
    df.for_each(|r| (r.kind, r.total) = (kind.into(), kib));
}

/// A `deb` with `/` and more on one btrfs: MOUNT, what fstab has as its options, and
/// what `mount` shows; either may be empty, and then that has no line for it.
pub(crate) fn on_btrfs(all: &[(&str, &str, &str)]) -> Facts {
    let mut f = deb();
    root_is(&mut f, "btrfs", "rw");
    here(&mut f.fstab).retain(|l| l.file != "/");
    here(&mut f.mounts).retain(|m| m.target != "/");
    for (at, listed, shown) in all {
        if !listed.is_empty() {
            line(&mut f, &format!("UUID={ROOT} {at} btrfs {listed}"));
        }
        if !shown.is_empty() {
            let shown = format!("rw,relatime,space_cache=v2,{shown}");
            mount(&mut f, &format!("/dev/vda3 {at} btrfs {shown}"));
        }
        if *at != "/" {
            free(&mut f, "/dev/vda3", at, 13_775_872, 1_932_948, 10_814_892);
            below(&mut f, at.trim_matches('/'), 77);
        }
    }
    f
}

/// The first disk of F's log.
pub(crate) fn vda(f: &mut Facts) -> &mut Disk {
    &mut here(&mut f.fdisk)[0]
}

/// The group of `rlvm` in its file.
pub(crate) fn group(f: &mut Facts) -> &mut Value {
    match f.lvm_backups.values_mut().next() {
        Some(Found::Here(t)) => &mut t.group,
        _ => unreachable!(),
    }
}

pub(crate) fn answers(list: &[&str]) -> Answers {
    Answers::parse(list).unwrap()
}

/// The layout of F, with the answers SET.
pub(crate) fn made(f: &Facts, set: &[&str]) -> Value {
    make::make(f, &answers(set)).unwrap_or_else(|s| panic!("{s:#?}"))
}

pub(crate) fn stopped(f: &Facts, set: &[&str]) -> Stop {
    match make::make(f, &answers(set)) {
        Ok(v) => panic!("it was made: {}", v.pretty()),
        Err(s) => s,
    }
}

/// The code of why there is no layout, and TEXT is in what it says.
pub(crate) fn refused(f: &Facts, set: &[&str], code: &str, text: &str) {
    let s = stopped(f, set);
    assert_eq!(s.why.code, code, "{}", s.why.text);
    assert!(s.why.text.contains(text), "{}", s.why.text);
}

/// The codes of V's open points, sorted.  How well the system is tested is
/// `grade`'s to test: nearly every change to a real machine makes another of it.
pub(crate) fn open(v: &Value) -> Vec<&str> {
    let mut all = all_open(v);
    all.retain(|c| *c != "system_unproven");
    all
}

pub(crate) fn all_open(v: &Value) -> Vec<&str> {
    codes(v, "open")
}

pub(crate) fn notes(v: &Value) -> Vec<&str> {
    codes(v, "notes")
}

fn codes<'a>(v: &'a Value, key: &str) -> Vec<&'a str> {
    let all = v.arr_at(&["mondo", key]).iter();
    let mut all: Vec<&str> = all.filter_map(|o| o.get_str("code")).collect();
    all.sort_unstable();
    all
}

/// The KEY (`what`, `why`, `risk`) of V's open point CODE, which must be there.
pub(crate) fn told<'a>(v: &'a Value, code: &str, key: &str) -> &'a str {
    let mut all = v.arr_at(&["mondo", "open"]).iter();
    let o = all.find(|o| o.get_str("code") == Some(code));
    let o = o.unwrap_or_else(|| panic!("no {code}"));
    o.get_str(key).unwrap()
}

/// V's value at the JSON pointer PATH.
pub(crate) fn at<'a>(v: &'a Value, path: &str) -> &'a Value {
    let steps: Vec<&str> = path.split('/').skip(1).collect();
    v.at(&steps).unwrap_or_else(|| panic!("no {path}"))
}

/// Sets V's value at PATH.
pub(crate) fn set(v: &mut Value, path: &str, to: impl Into<Value>) {
    let steps: Vec<&str> = path.split('/').skip(1).collect();
    *v.at_mut(&steps).unwrap_or_else(|| panic!("no {path}")) = to.into();
}

/// Where V's value at PATH is from.
pub(crate) fn from<'a>(v: &'a Value, path: &str) -> &'a str {
    let mut all = v.arr_at(&["mondo", "values"]).iter().rev();
    let found = all.find(|o| o.get_str("path") == Some(path));
    found.and_then(|o| o.get_str("from")).unwrap_or("nothing")
}
