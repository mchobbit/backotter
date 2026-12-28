//! The kernel's view of block devices: /sys/block and its partitions, how
//! they stack (holders and slaves), and what udev recorded about each in
//! /run/udev/data (the blkid results and /dev/disk links, readable without
//! root).

use crate::sys::Sys;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Disk,
    Partition,
    Dm,
    Md,
    Loop,
    Zram,
    Rom,
    Floppy,
    Nbd,
    Ram,
}

impl Kind {
    pub fn name(self) -> &'static str {
        // autoreviewed: original kept
        match self {
            Self::Disk => "disk",
            Self::Partition => "partition",
            Self::Dm => "dm",
            Self::Md => "md",
            Self::Loop => "loop",
            Self::Zram => "zram",
            Self::Rom => "rom",
            Self::Floppy => "floppy",
            Self::Nbd => "nbd",
            Self::Ram => "ram",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Udev {
    pub props: Vec<(String, String)>,
    pub links: Vec<String>,
    /// "L:N": the priority udev gave this device's links (lvm2 marks a
    /// snapshot's -100), where the record has it.  Of devices that ask for
    /// one link, the one of the highest gets it.
    pub link_priority: Option<i32>,
}

impl Udev {
    /// The property K; the first, should the record have it twice.
    pub fn get(&self, k: &str) -> Option<&str> {
        self.props
            .iter()
            .find(|(key, _)| key == k)
            .map(|(_, value)| value.as_str())
    }
}

/// /run/udev/data/bMAJ:MIN: "E:KEY=VALUE" properties, "S:link" symlinks
/// (relative to /dev) and the links' priority, "L:N".
pub(crate) fn parse_udev(text: &str) -> Udev {
    // autorewritten
    let mut u = Udev::default();
    for line in text.lines() {
        if let Some(e) = line.strip_prefix("E:") {
            if let Some((k, v)) = e.split_once('=') {
                u.props.push((k.to_string(), v.to_string()));
            }
        } else if let Some(s) = line.strip_prefix("S:") {
            u.links.push(format!("/dev/{s}"));
        } else if let Some(l) = line.strip_prefix("L:") {
            u.link_priority = l.trim().parse().ok();
        }
    }
    u.links.sort();
    u
}

/// Whether the kernel hides the whole disk KNAME, as READ finds it in sysfs:
/// one controller's path to an `NVMe` namespace (`nvme0c0n1`), whose I/O all
/// goes through the disk it does show (`nvme0n1`).  There is no /dev node
/// for it, and no partition.
pub fn hidden(read: impl Fn(&str) -> Option<String>, kname: &str) -> bool {
    read(&format!("/sys/block/{kname}/hidden")).is_some_and(|t| t.trim() == "1")
}

/// The worldwide name of the whole disk KNAME, as READ finds it in sysfs:
/// only a kind no two disks should have, and none of a `hidden` one, which
/// is no other disk than the one shown.  Not a `t10.` one (made of the
/// maker's name and the serial number), an `naa.3` one (given locally), or
/// a value no maker gave: nothing but zeros or one digit, a lone digit in
/// zeros (`eui.0100000000000000`).  A copy, and a disk behind the same USB
/// bridge, may have it all the same.
pub fn wwn(read: impl Fn(&str) -> Option<String>, kname: &str) -> Option<String> {
    // autorewritten
    if hidden(&read, kname) {
        return None;
    }
    let id = ["wwid", "device/wwid"]
        .iter()
        .filter_map(|file| read(&format!("/sys/block/{kname}/{file}")))
        .map(|text| text.trim().to_ascii_lowercase())
        .find(|id| !id.is_empty())?;
    let value = match id.split_once('.')? {
        ("naa", value) if value.starts_with('3') => return None,
        // (Its first digit is the kind of NAA name.)
        ("naa", value) => value.get(1..)?,
        ("eui" | "uuid", value) => value,
        _ => return None,
    };
    let digits: Vec<char> = value.chars().filter(char::is_ascii_alphanumeric).collect();
    let all_the_same = digits.iter().all(|c| *c == digits[0]);
    let lone_in_zeros = digits.iter().filter(|c| **c != '0').count() == 1;
    (!all_the_same && !lone_in_zeros).then_some(id)
}

#[derive(Debug, Clone, Default)]
pub struct BlockDev {
    pub name: String,
    pub kind: Kind,
    /// "MAJ:MIN".
    pub devno: String,
    pub size_bytes: u64,
    /// The whole device a partition belongs to.
    pub parent: Option<String>,
    pub partition_number: Option<u32>,
    /// In 512-byte units, as sysfs reports it.
    pub start_sectors: Option<u64>,
    pub holders: Vec<String>,
    pub slaves: Vec<String>,
    pub logical_block_size: u64,
    pub physical_block_size: u64,
    pub rotational: Option<bool>,
    pub removable: Option<bool>,
    pub read_only: Option<bool>,
    pub discard_max_bytes: Option<u64>,
    pub model: Option<String>,
    pub vendor: Option<String>,
    pub serial: Option<String>,
    pub wwid: Option<String>,
    pub firmware: Option<String>,
    pub dm_name: Option<String>,
    pub dm_uuid: Option<String>,
    pub loop_backing_file: Option<String>,
    pub udev: Udev,
}

impl BlockDev {
    pub fn dev_path(&self) -> String {
        format!("/dev/{}", self.name)
    }
    pub fn sysfs(&self) -> String {
        match &self.parent {
            Some(disk) => format!("/sys/block/{disk}/{}", self.name),
            None => format!("/sys/block/{}", self.name),
        }
    }
    /// The transport the disk hangs off, best guess: by its name where the
    /// driver has names of its own, else the bus udev found.
    pub fn transport(&self) -> Option<String> {
        // autorewritten
        const BY_NAME: [(&str, &str); 4] = [
            ("nvme", "nvme"),
            ("mmcblk", "mmc"),
            ("vd", "virtio"),
            ("xvd", "xen"),
        ];
        let by_name = BY_NAME
            .iter()
            .find(|(prefix, _)| self.name.starts_with(prefix));
        if let Some(&(_, transport)) = by_name {
            return Some(transport.to_string());
        }
        let on_virtio = || {
            self.udev
                .get("ID_PATH")
                .is_some_and(|path| path.contains("virtio"))
        };
        let transport = match self.udev.get("ID_BUS")? {
            "ata" => "sata",
            "scsi" if on_virtio() => "virtio-scsi",
            bus => bus,
        };
        Some(transport.to_string())
    }
}

/// Whether NAME is one the kernel gives an md array: `md127`, an old
/// partitionable one's `md_d0`, or a name of mdadm's choice (`CREATE
/// names=yes` in mdadm.conf: `md_home`).
pub(crate) fn is_md(name: &str) -> bool {
    name.strip_prefix("md")
        .is_some_and(|n| n.starts_with(|c: char| c == '_' || c.is_ascii_digit()))
}

pub(crate) fn kind_of(name: &str) -> Kind {
    // autoreviewed: original kept
    let prefix = |p: &str| {
        name.starts_with(p)
            && name[p.len()..]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit())
    };
    if prefix("dm-") {
        Kind::Dm
    } else if is_md(name) {
        Kind::Md
    } else if prefix("loop") {
        Kind::Loop
    } else if prefix("zram") {
        Kind::Zram
    } else if prefix("sr") {
        Kind::Rom
    } else if prefix("fd") {
        Kind::Floppy
    } else if prefix("nbd") {
        Kind::Nbd
    } else if prefix("ram") {
        Kind::Ram
    } else {
        Kind::Disk
    }
}

/// The block device NAME, a partition of PARENT or a whole device.  Reads
/// `dev`, the udev record, then what each field's initialiser needs, in the
/// order written below: keep that order, as `Sys`'s warnings come in it too.
fn read_dev(sys: &Sys, name: &str, parent: Option<&str>) -> BlockDev {
    // autorewritten
    let whole = parent.is_none();
    let disk_dir = format!("/sys/block/{}", parent.unwrap_or(name));
    let dir = if whole {
        disk_dir.clone()
    } else {
        format!("{disk_dir}/{name}")
    };
    let own = |file: &str| format!("{dir}/{file}");
    // A partition has no queue of its own.
    let queue = |file: &str| format!("{disk_dir}/queue/{file}");
    let flag = |path: &str| sys.read_trim(path).map(|v| v == "1");

    let devno = sys.read_trim(&own("dev")).unwrap_or_default();
    let udev = sys
        .read(&format!("/run/udev/data/b{devno}"))
        .map(|text| parse_udev(&text))
        .unwrap_or_default();
    // Only a whole disk gets these, though udev copies some of a disk's
    // properties to its partitions.
    let disk_attr = |file: &str| whole.then(|| sys.read_trim(&own(file))).flatten();
    let disk_prop = |key: &str| whole.then(|| udev.get(key)).flatten();

    BlockDev {
        name: name.to_string(),
        kind: if whole {
            kind_of(name)
        } else {
            Kind::Partition
        },
        devno,
        size_bytes: sys.read_u64(&own("size")).unwrap_or(0) * 512,
        parent: parent.map(str::to_string),
        partition_number: sys.read_u64(&own("partition")).map(|n| n as u32),
        start_sectors: sys.read_u64(&own("start")),
        holders: sys.list(&own("holders")),
        slaves: sys.list(&own("slaves")),
        logical_block_size: sys.read_u64(&queue("logical_block_size")).unwrap_or(512),
        physical_block_size: sys.read_u64(&queue("physical_block_size")).unwrap_or(512),
        rotational: flag(&queue("rotational")),
        removable: whole.then(|| flag(&own("removable"))).flatten(),
        read_only: flag(&own("ro")),
        discard_max_bytes: sys.read_u64(&queue("discard_max_bytes")),
        model: disk_attr("device/model"),
        vendor: disk_attr("device/vendor"),
        // The driver's (device/serial: SCSI, SATA, NVMe), else udev's
        // ID_SERIAL_SHORT, else the block device's own
        // (/sys/block/NAME/serial: virtio-blk, which has no device/serial;
        // holt-json.md open question 43).  Trimmed; empty is none.
        serial: disk_attr("device/serial")
            .or_else(|| {
                disk_prop("ID_SERIAL_SHORT")
                    .map(str::trim)
                    .filter(|serial| !serial.is_empty())
                    .map(str::to_string)
            })
            .or_else(|| disk_attr("serial")),
        wwid: disk_attr("device/wwid").or_else(|| disk_prop("ID_WWN").map(str::to_string)),
        firmware: disk_attr("device/firmware_rev").or_else(|| disk_attr("device/rev")),
        dm_name: sys.read_trim(&own("dm/name")),
        dm_uuid: sys.read_trim(&own("dm/uuid")),
        loop_backing_file: sys.read_trim(&own("loop/backing_file")),
        udev,
    }
}

/// The device-mapper name and uuid prefixes of `bko-holt source open`'s
/// throwaway snapshots of md members (docs/design/stick-stacks.md, E1):
/// each array is assembled from them, so nothing md writes reaches the
/// disks; a snapshot's name and uuid end in its member's kernel name.
pub(crate) const MD_SNAPSHOT_NAME: &str = "bko-src-md-";
pub(crate) const MD_SNAPSHOT_UUID: &str = "BKO-SRC-MD-";

/// The md member under KNAME when KNAME is one of source open's snapshots
/// of one (its uuid names it, and it is one of its slaves; the other holds
/// the copy-on-write space): what the dump names in its place.
pub(crate) fn md_snapshot_origin(sys: &Sys, kname: &str) -> Option<String> {
    let uuid = sys.read_trim(&format!("/sys/block/{kname}/dm/uuid"))?;
    let member = uuid.strip_prefix(MD_SNAPSHOT_UUID)?.to_string();
    let slaves = sys.list(&format!("/sys/block/{kname}/slaves"));
    slaves.contains(&member).then_some(member)
}

/// One of source open's snapshots of md members, as `scan` found it.
struct MdSnapshot {
    name: String,
    member: String,
    /// The array assembled from it.
    holders: Vec<String>,
    /// The member, and the loop device of the copy-on-write space.
    slaves: Vec<String>,
}

impl MdSnapshot {
    /// DEV as such a snapshot, if it is one (as `md_snapshot_origin` tells).
    fn of(dev: &BlockDev) -> Option<Self> {
        // autorewritten
        if dev.kind != Kind::Dm {
            return None;
        }
        let uuid = dev.dm_uuid.as_deref()?;
        let member = uuid.strip_prefix(MD_SNAPSHOT_UUID)?.to_string();
        dev.slaves.contains(&member).then(|| Self {
            name: dev.name.clone(),
            member,
            holders: dev.holders.clone(),
            slaves: dev.slaves.clone(),
        })
    }
}

/// Source open's snapshots of md members (E1) taken out of DEVS, the stack
/// shown as without them: a member holds its array again, the array's
/// slave is the member, and the loop device under each snapshot's
/// copy-on-write space, held by nothing else, goes too.  So a dump of the
/// opened source names what the installed system has.
fn splice_md_snapshots(devs: &mut Vec<BlockDev>) {
    // autorewritten
    let snapshots: Vec<MdSnapshot> = devs.iter().filter_map(MdSnapshot::of).collect();
    if snapshots.is_empty() {
        return;
    }
    let snapshot = |name: &str| snapshots.iter().find(|s| s.name == name);
    let is_cow_space = |dev: &BlockDev| {
        dev.kind == Kind::Loop
            && snapshots
                .iter()
                .any(|s| s.member != dev.name && s.slaves.contains(&dev.name))
            && dev.holders.iter().all(|h| snapshot(h).is_some())
    };
    devs.retain(|dev| snapshot(&dev.name).is_none() && !is_cow_space(dev));

    for dev in devs {
        let mut holders = Vec::new();
        for holder in std::mem::take(&mut dev.holders) {
            match snapshot(&holder) {
                None => holders.push(holder),
                Some(s) if s.member == dev.name => holders.extend_from_slice(&s.holders),
                // DEV is its copy-on-write space, and no part of the array.
                Some(_) => {}
            }
        }
        dev.holders = sorted_once(holders);

        let mut slaves = std::mem::take(&mut dev.slaves);
        for slave in &mut slaves {
            if let Some(s) = snapshot(slave) {
                slave.clone_from(&s.member);
            }
        }
        dev.slaves = sorted_once(slaves);
    }
}

/// NAMES in the order `Sys::list` gives, each once.
fn sorted_once(mut names: Vec<String>) -> Vec<String> {
    names.sort_by(|a, b| crate::sys::natural_cmp(a, b));
    names.dedup();
    names
}

/// Every block device the kernel has, whole devices then their partitions,
/// in natural name order.  Empty devices (unused loop devices, empty CD
/// drives) are left out, and so are source open's snapshots of md members
/// (`splice_md_snapshots`).
pub(crate) fn scan(sys: &Sys) -> Vec<BlockDev> {
    // autorewritten
    let mut out = Vec::new();
    for disk in sys.list("/sys/block") {
        let dev = read_dev(sys, &disk, None);
        if dev.size_bytes == 0 {
            continue;
        }
        let dir = dev.sysfs();
        out.push(dev);
        let mut parts = sys.list(&dir);
        parts.retain(|entry| sys.is_file(&format!("{dir}/{entry}/partition")));
        out.extend(parts.iter().map(|part| read_dev(sys, part, Some(&disk))));
    }
    splice_md_snapshots(&mut out);
    out
}

/// Splits a device-mapper name the way LVM builds it: "vg-lv" with dashes
/// inside each name doubled.
pub(crate) fn split_lvm_dm_name(dm: &str) -> Option<(String, String)> {
    // autoreviewed: original kept
    let mut vg = String::new();
    let b: Vec<char> = dm.chars().collect();
    let mut i = 0;
    while i < b.len() {
        if b[i] == '-' {
            if b.get(i + 1) == Some(&'-') {
                vg.push('-');
                i += 2;
                continue;
            }
            let lv = b[i + 1..].iter().collect::<String>().replace("--", "-");
            if vg.is_empty() || lv.is_empty() {
                return None;
            }
            return Some((vg, lv));
        }
        vg.push(b[i]);
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    /// 1 MiB, the contents of the disks here.
    const IMAGE: &[u8] = &[0; 1 << 20];

    fn sys(t: &Tree) -> Sys {
        Sys::new(t.root(), Box::new(FakeRunner::default()), false)
    }

    fn names(devs: &[BlockDev]) -> Vec<&str> {
        devs.iter().map(|d| d.name.as_str()).collect()
    }

    fn named<'a>(devs: &'a [BlockDev], name: &str) -> &'a BlockDev {
        devs.iter()
            .find(|d| d.name == name)
            .unwrap_or_else(|| panic!("no {name}"))
    }

    #[test]
    fn kinds() {
        // autorewritten
        for (name, kind) in [
            ("sda", Kind::Disk),
            ("vda", Kind::Disk),
            ("nvme0n1", Kind::Disk),
            ("mmcblk0", Kind::Disk),
            ("dm-0", Kind::Dm),
            ("md127", Kind::Md),
            ("md_d0", Kind::Md),
            ("md_home", Kind::Md),
            ("loop7", Kind::Loop),
            ("zram0", Kind::Zram),
            ("sr0", Kind::Rom),
            ("fd0", Kind::Floppy),
            ("nbd3", Kind::Nbd),
            ("nbd0p1", Kind::Nbd),
            ("ram0", Kind::Ram),
            // The prefix alone doesn't make the kind.
            ("mdx", Kind::Disk),
            ("md", Kind::Disk),
            ("dm-", Kind::Disk),
            ("loop-control", Kind::Disk),
            ("ramdisk", Kind::Disk),
            ("xloop0", Kind::Disk),
        ] {
            assert_eq!(kind_of(name), kind, "{name}");
            assert_eq!(is_md(name), kind == Kind::Md, "{name}");
        }
        assert_eq!(Kind::default(), Kind::Disk);
    }

    /// The names go into the dump.
    #[test]
    fn kind_names() {
        // autorewritten
        for (kind, name) in [
            (Kind::Disk, "disk"),
            (Kind::Partition, "partition"),
            (Kind::Dm, "dm"),
            (Kind::Md, "md"),
            (Kind::Loop, "loop"),
            (Kind::Zram, "zram"),
            (Kind::Rom, "rom"),
            (Kind::Floppy, "floppy"),
            (Kind::Nbd, "nbd"),
            (Kind::Ram, "ram"),
        ] {
            assert_eq!(kind.name(), name);
        }
    }

    #[test]
    fn lvm_names() {
        // autorewritten
        for (dm, vg, lv) in [
            ("vg0-root", "vg0", "root"),
            ("my--vg-lv--a", "my-vg", "lv-a"),
            ("debian--vg-swap_1", "debian-vg", "swap_1"),
            ("vg-thin-tpool", "vg", "thin-tpool"),
            // Of an odd run of dashes, the last one parts the names.
            ("a---b", "a-", "b"),
            ("é-ü", "é", "ü"),
        ] {
            let split = split_lvm_dm_name(dm);
            assert_eq!(split, Some((vg.into(), lv.into())), "{dm}");
        }
        for dm in ["nodash", "only--pairs", "-lv", "vg-", "-", ""] {
            assert_eq!(split_lvm_dm_name(dm), None, "{dm}");
        }
    }

    #[test]
    fn udev_records() {
        // autorewritten
        let u = parse_udev(
            "S:disk/by-path/pci-0000:00:1f.2-ata-1\nS:disk/by-id/ata-X\nW:4\nI:123\nL:-100\nE:ID_FS_TYPE=ext4\nE:ID_FS_TYPE=xfs\nE:ID_FS_LABEL= a=b \nE:NOEQUALS\nG:systemd\nQ:systemd\nV:1\n",
        );
        assert_eq!(u.get("ID_FS_TYPE"), Some("ext4"));
        assert_eq!(u.get("ID_FS_LABEL"), Some(" a=b "));
        assert_eq!(u.get("NOEQUALS"), None);
        assert_eq!(u.props.len(), 3);
        assert_eq!(
            u.links,
            [
                "/dev/disk/by-id/ata-X",
                "/dev/disk/by-path/pci-0000:00:1f.2-ata-1"
            ]
        );
        assert_eq!(u.link_priority, Some(-100));

        let nothing = parse_udev("");
        assert!(nothing.props.is_empty() && nothing.links.is_empty());
        assert_eq!(nothing.link_priority, None);
    }

    #[test]
    fn the_last_link_priority_counts() {
        for (record, priority) in [
            ("L: 50 \n", Some(50)),
            ("L:1\nL:2\n", Some(2)),
            ("L:1\nL:x\n", None),
            ("L:4294967296\n", None),
        ] {
            assert_eq!(parse_udev(record).link_priority, priority, "{record}");
        }
    }

    /// `wwn` of the disk `sda`, whose directory in sysfs has FILES.
    fn wwn_with(files: &[(&str, &str)]) -> Option<String> {
        let read = |path: &str| {
            let file = path.strip_prefix("/sys/block/sda/")?;
            let (_, text) = files.iter().find(|(name, _)| *name == file)?;
            Some((*text).to_string())
        };
        wwn(read, "sda")
    }

    #[test]
    fn a_wwn_is_one_no_two_disks_should_have() {
        // autorewritten
        for (wwid, id) in [
            (" NAA.5000C500A1B2C3D4\n", "naa.5000c500a1b2c3d4"),
            ("eui.0025384361a08d76\n", "eui.0025384361a08d76"),
            // Two digits that aren't 0 are enough.
            ("eui.0100000000000200", "eui.0100000000000200"),
            (
                "uuid.6c1f4b7e-0d52-4f0e-9a63-1b7d5e2c8f90",
                "uuid.6c1f4b7e-0d52-4f0e-9a63-1b7d5e2c8f90",
            ),
        ] {
            assert_eq!(wwn_with(&[("wwid", wwid)]).as_deref(), Some(id));
        }
        for wwid in [
            "t10.ATA     QEMU HARDDISK   QM00001",
            "naa.3000c500a1b2c3d4",
            "eui.0000000000000000",
            "eui.0100000000000000",
            "eui.1111111111111111",
            "uuid.-11111111-1111-1111-1111-111111111111",
            // Without its first digit, the kind of NAA name, it is all 6s.
            "naa.5666666666666666",
            "naa.",
            "naa.é00",
            "eui",
        ] {
            assert_eq!(wwn_with(&[("wwid", wwid)]), None, "{wwid}");
        }
    }

    #[test]
    fn the_wwid_is_the_disks_own_else_its_drivers() {
        // autorewritten
        let driver = ("device/wwid", "naa.5000c500a1b2c3d4\n");
        let drivers = Some("naa.5000c500a1b2c3d4".to_string());
        assert_eq!(wwn_with(&[driver]), drivers);
        assert_eq!(wwn_with(&[("wwid", " \n"), driver]), drivers);
        assert_eq!(
            wwn_with(&[("wwid", "eui.0025384361a08d76"), driver]).as_deref(),
            Some("eui.0025384361a08d76")
        );
        // One that is there but of no use is still the disk's.
        assert_eq!(wwn_with(&[("wwid", "t10.X"), driver]), None);
        assert_eq!(wwn_with(&[]), None);
    }

    #[test]
    fn a_hidden_device_has_no_wwn_of_its_own() {
        // autorewritten
        let id = ("wwid", "eui.0025384361a08d76\n");
        assert!(wwn_with(&[id]).is_some());
        assert!(wwn_with(&[id, ("hidden", "0\n")]).is_some());
        assert!(wwn_with(&[id, ("hidden", "\n")]).is_some());
        assert_eq!(wwn_with(&[id, ("hidden", "1\n")]), None);

        let read = |path: &str| (path == "/sys/block/nvme0c0n1/hidden").then(|| "1\n".to_string());
        assert!(hidden(read, "nvme0c0n1"));
        assert!(!hidden(read, "nvme0n1"));
    }

    #[test]
    fn scans_fake_sysfs() {
        // autorewritten
        let t = Tree::new("blockdev");
        t.disk("vda", "254:0", IMAGE, 512)
            .partition("vda", "vda1", "254:1", 1, 2048, 1024, IMAGE)
            .partition("vda", "vda2", "254:2", 2, 4096, 2048, IMAGE)
            .partition("vda", "vda10", "254:10", 10, 8192, 0, IMAGE)
            .file("/sys/block/vda/vda2/holders/dm-0", "")
            .file("/sys/block/vda/no-partition/size", "8\n")
            .disk("dm-0", "253:0", &IMAGE[..65536], 512)
            .file("/sys/block/dm-0/dm/name", "vg0-root\n")
            .file("/sys/block/dm-0/dm/uuid", "LVM-abc\n")
            .file("/sys/block/dm-0/slaves/vda2", "")
            .disk("loop0", "7:0", &[], 512)
            .disk("loop1", "7:1", IMAGE, 512)
            .file("/sys/block/loop1/loop/backing_file", "/srv/a.img\n")
            .disk("sr0", "11:0", &[], 2048);
        let devs = scan(&sys(&t));
        // Not the empty loop0 and sr0; an empty partition is one all the same.
        assert_eq!(
            names(&devs),
            ["dm-0", "loop1", "vda", "vda1", "vda2", "vda10"]
        );

        let vda = named(&devs, "vda");
        assert_eq!((vda.kind, vda.devno.as_str()), (Kind::Disk, "254:0"));
        assert_eq!((vda.parent.as_deref(), vda.partition_number), (None, None));
        assert_eq!(vda.size_bytes, 1 << 20);
        assert_eq!(vda.removable, Some(false));
        assert_eq!(vda.dev_path(), "/dev/vda");

        let vda2 = named(&devs, "vda2");
        assert_eq!((vda2.kind, vda2.devno.as_str()), (Kind::Partition, "254:2"));
        assert_eq!(vda2.parent.as_deref(), Some("vda"));
        assert_eq!(vda2.partition_number, Some(2));
        assert_eq!(vda2.start_sectors, Some(4096));
        assert_eq!(vda2.size_bytes, 2048 * 512);
        assert_eq!(vda2.holders, ["dm-0"]);
        assert_eq!(vda2.sysfs(), "/sys/block/vda/vda2");
        assert_eq!(vda2.dev_path(), "/dev/vda2");

        let dm = named(&devs, "dm-0");
        assert_eq!(dm.kind, Kind::Dm);
        assert_eq!(dm.dm_name.as_deref(), Some("vg0-root"));
        assert_eq!(dm.dm_uuid.as_deref(), Some("LVM-abc"));
        assert_eq!(dm.slaves, ["vda2"]);
        assert_eq!(dm.sysfs(), "/sys/block/dm-0");

        let backing_file = named(&devs, "loop1").loop_backing_file.as_deref();
        assert_eq!(backing_file, Some("/srv/a.img"));
    }

    /// The queue is the disk's, for its partitions too; the driver's
    /// attributes are the disk's alone, even where a partition's directory
    /// or udev record has them.
    #[test]
    fn what_a_partition_has_of_its_disk() {
        // autorewritten
        let t = Tree::new("blockdev-attributes");
        t.disk("sda", "8:0", IMAGE, 512)
            .partition("sda", "sda1", "8:1", 1, 2048, 1024, IMAGE)
            .file("/sys/block/sda/queue/logical_block_size", "4096\n")
            .file("/sys/block/sda/queue/physical_block_size", "8192\n")
            .file("/sys/block/sda/queue/rotational", "1\n")
            .file("/sys/block/sda/queue/discard_max_bytes", "2147483136\n")
            .file("/sys/block/sda/sda1/ro", "1\n");
        for dir in ["/sys/block/sda", "/sys/block/sda/sda1"] {
            t.file(&format!("{dir}/removable"), "1\n")
                .file(&format!("{dir}/device/model"), "QEMU HARDDISK   \n")
                .file(&format!("{dir}/device/vendor"), "ATA     \n")
                .file(&format!("{dir}/device/rev"), "2.5+\n");
        }
        for record in ["/run/udev/data/b8:0", "/run/udev/data/b8:1"] {
            t.file(
                record,
                "S:disk/by-id/ata-X\nE:ID_SERIAL_SHORT=SER123\nE:ID_WWN=0x5000c500\n",
            );
        }
        let devs = scan(&sys(&t));
        let (disk, part) = (named(&devs, "sda"), named(&devs, "sda1"));

        for dev in [disk, part] {
            assert_eq!(dev.logical_block_size, 4096);
            assert_eq!(dev.physical_block_size, 8192);
            assert_eq!(dev.rotational, Some(true));
            assert_eq!(dev.discard_max_bytes, Some(2_147_483_136));
            assert_eq!(dev.udev.get("ID_WWN"), Some("0x5000c500"));
            assert_eq!(dev.udev.links, ["/dev/disk/by-id/ata-X"]);
        }
        // sysfs counts in 512 bytes, whatever the disk's own block size.
        assert_eq!((disk.size_bytes, part.size_bytes), (1 << 20, 1024 * 512));
        assert_eq!((disk.read_only, part.read_only), (Some(false), Some(true)));

        assert_eq!(disk.removable, Some(true));
        assert_eq!(disk.model.as_deref(), Some("QEMU HARDDISK"));
        assert_eq!(disk.vendor.as_deref(), Some("ATA"));
        assert_eq!(disk.firmware.as_deref(), Some("2.5+"));
        assert_eq!(disk.serial.as_deref(), Some("SER123"));
        assert_eq!(disk.wwid.as_deref(), Some("0x5000c500"));

        assert_eq!(part.removable, None);
        for text in [
            &part.model,
            &part.vendor,
            &part.firmware,
            &part.serial,
            &part.wwid,
        ] {
            assert_eq!(*text, None);
        }
    }

    /// A disk with nothing in sysfs but its size, or nothing of use.
    #[test]
    fn missing_and_bad_attributes() {
        // autorewritten
        let t = Tree::new("blockdev-missing");
        t.file("/sys/block/sda/size", "8\n")
            .file("/sys/block/sdb/size", "8\n")
            .file("/sys/block/sdb/ro", "2\n")
            .file("/sys/block/sdb/removable", "\n")
            .file("/sys/block/sdb/queue/logical_block_size", "x\n")
            .file("/sys/block/sdb/queue/physical_block_size", "0\n")
            .file("/sys/block/sdc/size", "x\n");
        let devs = scan(&sys(&t));
        assert_eq!(names(&devs), ["sda", "sdb"]);

        let bare = &devs[0];
        assert_eq!(bare.devno, "");
        assert_eq!(bare.logical_block_size, 512);
        assert_eq!(bare.physical_block_size, 512);
        assert_eq!(bare.start_sectors, None);
        assert_eq!(bare.discard_max_bytes, None);
        assert_eq!(
            [bare.rotational, bare.removable, bare.read_only],
            [None, None, None]
        );

        let bad = &devs[1];
        assert_eq!(bad.logical_block_size, 512);
        assert_eq!(bad.physical_block_size, 0);
        assert_eq!((bad.read_only, bad.removable), (Some(false), None));
    }

    /// Open question 43: a virtio-blk disk's serial is in the block
    /// device's own `serial` (no device/serial, no udev record); a disk
    /// with none, or an empty one, has none; a partition never has one.
    /// The driver's comes first, then udev's.
    #[test]
    fn whose_serial() {
        // autorewritten
        let t = Tree::new("blockdev-serial");
        t.disk("vda", "254:0", IMAGE, 512)
            .partition("vda", "vda1", "254:1", 1, 2048, 1024, IMAGE)
            .file("/sys/block/vda/serial", "  BKO-SRC-1 \n")
            .file("/sys/block/vda/vda1/serial", "BKO-SRC-1\n")
            .disk("vdb", "254:16", IMAGE, 512)
            .disk("vdc", "254:32", IMAGE, 512)
            .file("/sys/block/vdc/serial", "\n")
            .disk("sda", "8:0", IMAGE, 512)
            .file("/sys/block/sda/device/serial", "DRIVER-SN\n")
            .file("/sys/block/sda/serial", "OWN-SN\n")
            .file("/run/udev/data/b8:0", "E:ID_SERIAL_SHORT=UDEV-SN\n")
            .disk("sdb", "8:16", IMAGE, 512)
            .file("/sys/block/sdb/serial", "OWN-SN\n")
            .file("/run/udev/data/b8:16", "E:ID_SERIAL_SHORT= UDEV-SN \n")
            .disk("sdc", "8:32", IMAGE, 512)
            .file("/sys/block/sdc/serial", "OWN-SN\n")
            .file("/run/udev/data/b8:32", "E:ID_SERIAL_SHORT= \n");
        let devs = scan(&sys(&t));
        for (name, serial) in [
            ("vda", Some("BKO-SRC-1")),
            ("vda1", None),
            ("vdb", None),
            ("vdc", None),
            ("sda", Some("DRIVER-SN")),
            ("sdb", Some("UDEV-SN")),
            ("sdc", Some("OWN-SN")),
        ] {
            assert_eq!(named(&devs, name).serial.as_deref(), serial, "{name}");
        }
    }

    #[test]
    fn the_drivers_wwid_and_nvme_firmware_come_first() {
        // autorewritten
        let t = Tree::new("blockdev-wwid");
        t.disk("sda", "8:0", IMAGE, 512)
            .file("/sys/block/sda/device/wwid", "naa.5000c500\n")
            .file("/run/udev/data/b8:0", "E:ID_WWN=0x5000c500\n")
            .file("/sys/block/sda/device/firmware_rev", "4B2QJXD7\n")
            .file("/sys/block/sda/device/rev", "2.5+\n");
        let devs = scan(&sys(&t));
        assert_eq!(devs[0].wwid.as_deref(), Some("naa.5000c500"));
        assert_eq!(devs[0].firmware.as_deref(), Some("4B2QJXD7"));
    }

    #[test]
    fn transports() {
        // autorewritten
        for (name, record, transport) in [
            // The name tells more than udev.
            ("nvme0n1", "E:ID_BUS=scsi", Some("nvme")),
            ("mmcblk0", "", Some("mmc")),
            ("vda", "", Some("virtio")),
            ("xvda", "", Some("xen")),
            ("sda", "E:ID_BUS=ata", Some("sata")),
            ("sda", "E:ID_BUS=usb", Some("usb")),
            ("sda", "E:ID_BUS=ieee1394", Some("ieee1394")),
            ("sda", "E:ID_BUS=scsi", Some("scsi")),
            (
                "sda",
                "E:ID_BUS=scsi\nE:ID_PATH=pci-0000:00:05.0-scsi-0:0:0:0",
                Some("scsi"),
            ),
            (
                "sda",
                "E:ID_BUS=scsi\nE:ID_PATH=virtio-pci-0000:00:05.0-scsi-0:0:0:0",
                Some("virtio-scsi"),
            ),
            (
                "sda",
                "E:ID_BUS=scsi\nE:ID_PATH=pci-0000:00:05.0-virtio-scsi",
                Some("virtio-scsi"),
            ),
            ("sda", "E:ID_PATH=virtio-pci-0000:00:05.0", None),
            ("sda", "", None),
        ] {
            let dev = BlockDev {
                name: name.into(),
                udev: parse_udev(record),
                ..Default::default()
            };
            assert_eq!(dev.transport().as_deref(), transport, "{name} {record}");
        }
    }

    /// The disk NAME stacked on SLAVES, each of which gets it as a holder.
    fn stacked(t: &Tree, name: &str, slaves: &[&str]) {
        t.disk(name, "", IMAGE, 512);
        for slave in slaves {
            t.file(&format!("/sys/block/{name}/slaves/{slave}"), "")
                .file(&format!("/sys/block/{slave}/holders/{name}"), "");
        }
    }

    /// The snapshot NAME of MEMBER as source open makes one, its
    /// copy-on-write space on COW.
    fn md_snapshot(t: &Tree, name: &str, member: &str, cow: &str) {
        stacked(t, name, &[member, cow]);
        let uuid = format!("{MD_SNAPSHOT_UUID}{member}\n");
        t.file(&format!("/sys/block/{name}/dm/uuid"), uuid);
    }

    #[test]
    fn a_md_snapshots_origin() {
        // autorewritten
        // source open makes them by these names.
        assert_eq!(MD_SNAPSHOT_NAME, "bko-src-md-");
        assert_eq!(MD_SNAPSHOT_UUID, "BKO-SRC-MD-");

        let t = Tree::new("blockdev-md-origin");
        md_snapshot(&t, "dm-0", "sda", "loop0");
        stacked(&t, "dm-1", &["sda"]);
        t.file("/sys/block/dm-1/dm/uuid", "LVM-sda\n");
        stacked(&t, "dm-2", &["sda10"]);
        t.file("/sys/block/dm-2/dm/uuid", "BKO-SRC-MD-sda1\n");
        let s = sys(&t);
        assert_eq!(md_snapshot_origin(&s, "dm-0").as_deref(), Some("sda"));
        for other in ["dm-1", "dm-2", "sda"] {
            assert_eq!(md_snapshot_origin(&s, other), None, "{other}");
        }
    }

    /// An array of two disks, assembled from their snapshots, is shown as
    /// assembled from the disks.
    #[test]
    fn md_snapshots_are_left_out() {
        // autorewritten
        let t = Tree::new("blockdev-md-snapshots");
        for disk in ["loop0", "loop1", "sda", "sdb"] {
            stacked(&t, disk, &[]);
        }
        md_snapshot(&t, "dm-0", "sdb", "loop0");
        md_snapshot(&t, "dm-1", "sda", "loop1");
        stacked(&t, "md127", &["dm-0", "dm-1"]);
        let devs = scan(&sys(&t));
        assert_eq!(names(&devs), ["md127", "sda", "sdb"]);
        assert_eq!(named(&devs, "md127").slaves, ["sda", "sdb"]);
        assert_eq!(named(&devs, "sda").holders, ["md127"]);
        assert_eq!(named(&devs, "sdb").holders, ["md127"]);
    }

    /// Beside the snapshots, what else uses the same devices stays: only a
    /// loop device that nothing but snapshots holds goes with them.
    #[test]
    fn what_stays_beside_md_snapshots() {
        // autorewritten
        let t = Tree::new("blockdev-md-beside");
        for disk in ["loop0", "loop2", "loop3", "loop4", "loop10", "sda", "sdb"] {
            stacked(&t, disk, &[]);
        }
        // Two snapshots of one member; an array may be on a loop device.
        md_snapshot(&t, "dm-0", "sda", "loop0");
        md_snapshot(&t, "dm-1", "sda", "sdb");
        md_snapshot(&t, "dm-2", "loop10", "loop2");
        stacked(&t, "md2", &["dm-0", "dm-1", "dm-2", "loop3"]);
        // Others on the member and on a copy-on-write space.
        stacked(&t, "dm-10", &["sda", "loop2"]);
        stacked(&t, "md10", &["sda"]);
        let devs = scan(&sys(&t));
        assert_eq!(
            names(&devs),
            [
                "dm-10", "loop2", "loop3", "loop4", "loop10", "md2", "md10", "sda", "sdb"
            ]
        );
        // In natural order, and md2 once.
        assert_eq!(named(&devs, "sda").holders, ["dm-10", "md2", "md10"]);
        assert_eq!(named(&devs, "md2").slaves, ["loop3", "loop10", "sda"]);
        assert_eq!(named(&devs, "loop10").holders, ["md2"]);
        // Their space isn't under the array.
        assert_eq!(named(&devs, "loop2").holders, ["dm-10"]);
        assert!(named(&devs, "sdb").holders.is_empty());
    }

    /// Neither a uuid that names no slave nor another device's makes one.
    #[test]
    fn what_is_no_md_snapshot() {
        // autorewritten
        let t = Tree::new("blockdev-md-none");
        for disk in ["loop0", "sda", "sdb"] {
            stacked(&t, disk, &[]);
        }
        stacked(&t, "dm-0", &["loop0", "sda"]);
        t.file("/sys/block/dm-0/dm/uuid", "BKO-SRC-MD-sdb\n");
        stacked(&t, "dm-1", &["sdb"]);
        t.file("/sys/block/dm-1/dm/uuid", "LVM-sdb\n");
        let devs = scan(&sys(&t));
        assert_eq!(names(&devs), ["dm-0", "dm-1", "loop0", "sda", "sdb"]);
        assert_eq!(named(&devs, "sda").holders, ["dm-0"]);
        assert_eq!(named(&devs, "dm-0").slaves, ["loop0", "sda"]);
    }
}
