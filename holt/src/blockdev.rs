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
    pub fn get(&self, k: &str) -> Option<&str> {
        self.props
            .iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.as_str())
    }
}

/// /run/udev/data/bMAJ:MIN: "E:KEY=VALUE" properties and "S:link" symlinks
/// (relative to /dev).
pub(crate) fn parse_udev(text: &str) -> Udev {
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
/// one controller's path to an NVMe namespace (`nvme0c0n1`), whose I/O all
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
    if hidden(&read, kname) {
        return None;
    }
    let id = ["wwid", "device/wwid"]
        .iter()
        .filter_map(|f| read(&format!("/sys/block/{kname}/{f}")))
        .map(|t| t.trim().to_ascii_lowercase())
        .find(|t| !t.is_empty())?;
    let (kind, value) = id.split_once('.')?;
    let value = match kind {
        "naa" if value.starts_with('3') => return None,
        // (Its first digit is the kind of NAA name.)
        "naa" => value.get(1..)?,
        "eui" | "uuid" => value,
        _ => return None,
    };
    let digits: Vec<char> = value.chars().filter(char::is_ascii_alphanumeric).collect();
    let real =
        digits.iter().filter(|c| **c != '0').count() > 1 && digits.iter().any(|c| *c != digits[0]);
    real.then_some(id)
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
            Some(p) => format!("/sys/block/{p}/{}", self.name),
            None => format!("/sys/block/{}", self.name),
        }
    }
    /// The transport the disk hangs off, best guess.
    pub fn transport(&self) -> Option<String> {
        if self.name.starts_with("nvme") {
            return Some("nvme".into());
        }
        if self.name.starts_with("mmcblk") {
            return Some("mmc".into());
        }
        if self.name.starts_with("vd") {
            return Some("virtio".into());
        }
        if self.name.starts_with("xvd") {
            return Some("xen".into());
        }
        match self.udev.get("ID_BUS") {
            Some("usb") => Some("usb".into()),
            Some("ata") => Some("sata".into()),
            Some("scsi") => {
                if self
                    .udev
                    .get("ID_PATH")
                    .is_some_and(|p| p.contains("virtio"))
                {
                    Some("virtio-scsi".into())
                } else {
                    Some("scsi".into())
                }
            }
            Some(other) => Some(other.to_string()),
            None => None,
        }
    }
}

/// Whether NAME is one the kernel gives an md array: `md127`, an old
/// partitionable one's `md_d0`, or a name of mdadm's choice (`CREATE
/// names=yes` in mdadm.conf: `md_home`).
pub(crate) fn is_md(name: &str) -> bool {
    name.strip_prefix("md")
        .is_some_and(|n| n.starts_with(|c: char| c == '_' || c.is_ascii_digit()))
}

fn kind_of(name: &str) -> Kind {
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

fn read_dev(sys: &Sys, sysfs: &str, name: &str, kind: Kind, parent: Option<&str>) -> BlockDev {
    let devno = sys.read_trim(&format!("{sysfs}/dev")).unwrap_or_default();
    let queue = match parent {
        Some(p) => format!("/sys/block/{p}/queue"),
        None => format!("{sysfs}/queue"),
    };
    let flag = |p: &str| sys.read_trim(p).map(|v| v == "1");
    let attr = |p: &str| sys.read_trim(&format!("{sysfs}/device/{p}"));
    let udev = sys
        .read(&format!("/run/udev/data/b{devno}"))
        .map(|t| parse_udev(&t))
        .unwrap_or_default();
    let whole = parent.is_none();
    BlockDev {
        name: name.to_string(),
        kind,
        size_bytes: sys.read_u64(&format!("{sysfs}/size")).unwrap_or(0) * 512,
        parent: parent.map(str::to_string),
        partition_number: sys
            .read_u64(&format!("{sysfs}/partition"))
            .map(|n| n as u32),
        start_sectors: sys.read_u64(&format!("{sysfs}/start")),
        holders: sys.list(&format!("{sysfs}/holders")),
        slaves: sys.list(&format!("{sysfs}/slaves")),
        logical_block_size: sys
            .read_u64(&format!("{queue}/logical_block_size"))
            .unwrap_or(512),
        physical_block_size: sys
            .read_u64(&format!("{queue}/physical_block_size"))
            .unwrap_or(512),
        rotational: flag(&format!("{queue}/rotational")),
        removable: if whole {
            flag(&format!("{sysfs}/removable"))
        } else {
            None
        },
        read_only: flag(&format!("{sysfs}/ro")),
        discard_max_bytes: sys.read_u64(&format!("{queue}/discard_max_bytes")),
        model: if whole { attr("model") } else { None },
        vendor: if whole { attr("vendor") } else { None },
        // A whole disk's serial: its driver's (device/serial: SCSI, SATA,
        // NVMe), else udev's ID_SERIAL_SHORT, else the block device's own
        // (/sys/block/NAME/serial: virtio-blk, which has no device/serial;
        // holt-json.md open question 43).  Trimmed; empty is none.
        serial: if whole {
            attr("serial")
                .or_else(|| {
                    udev.get("ID_SERIAL_SHORT")
                        .map(str::trim)
                        .filter(|v| !v.is_empty())
                        .map(str::to_string)
                })
                .or_else(|| sys.read_trim(&format!("{sysfs}/serial")))
        } else {
            None
        },
        wwid: if whole {
            attr("wwid").or_else(|| udev.get("ID_WWN").map(str::to_string))
        } else {
            None
        },
        firmware: if whole {
            attr("firmware_rev").or_else(|| attr("rev"))
        } else {
            None
        },
        dm_name: sys.read_trim(&format!("{sysfs}/dm/name")),
        dm_uuid: sys.read_trim(&format!("{sysfs}/dm/uuid")),
        loop_backing_file: sys.read_trim(&format!("{sysfs}/loop/backing_file")),
        devno,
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
    let origin = uuid.strip_prefix(MD_SNAPSHOT_UUID)?;
    sys.list(&format!("/sys/block/{kname}/slaves"))
        .iter()
        .any(|s| s == origin)
        .then(|| origin.to_string())
}

/// Source open's snapshots of md members (E1) taken out of OUT, the stack
/// shown as without them: a member holds its array again, the array's
/// slave is the member, and the loop device under each snapshot's
/// copy-on-write space, held by nothing else, goes too.  So do the
/// partitions the kernel shows on a whole disk that is a member, which are
/// the array's (mdadm removes them where it assembles from the disk).  So a
/// dump of the opened source names what the installed system has.
fn splice_md_snapshots(out: &mut Vec<BlockDev>) {
    // (snapshot, member, the snapshot's holders and slaves).
    let snaps: Vec<(String, String, Vec<String>, Vec<String>)> = out
        .iter()
        .filter(|b| b.kind == Kind::Dm)
        .filter_map(|b| {
            let origin = b.dm_uuid.as_deref()?.strip_prefix(MD_SNAPSHOT_UUID)?;
            b.slaves.iter().any(|s| s == origin).then(|| {
                (
                    b.name.clone(),
                    origin.to_string(),
                    b.holders.clone(),
                    b.slaves.clone(),
                )
            })
        })
        .collect();
    if snaps.is_empty() {
        return;
    }
    let is_snap = |n: &str| snaps.iter().any(|s| s.0 == n);
    let cows: Vec<String> = snaps
        .iter()
        .flat_map(|(_, origin, _, slaves)| slaves.iter().filter(move |s| *s != origin).cloned())
        .collect();
    let cow = |b: &BlockDev| {
        cows.contains(&b.name) && b.kind == Kind::Loop && b.holders.iter().all(|h| is_snap(h))
    };
    let member = |n: &String| snaps.iter().any(|s| s.1 == *n);
    out.retain(|b| !is_snap(&b.name) && !cow(b) && !b.parent.as_ref().is_some_and(member));
    for b in out.iter_mut() {
        let mut holders = Vec::new();
        for h in std::mem::take(&mut b.holders) {
            match snaps.iter().find(|s| s.0 == h) {
                Some((_, origin, above, _)) if *origin == b.name => {
                    holders.extend(above.iter().cloned());
                }
                Some(_) => {}
                None => holders.push(h),
            }
        }
        holders.sort_by(|a, b| crate::sys::natural_cmp(a, b));
        holders.dedup();
        b.holders = holders;
        let mut slaves: Vec<String> = b
            .slaves
            .iter()
            .map(|s| {
                snaps
                    .iter()
                    .find(|x| x.0 == *s)
                    .map_or_else(|| s.clone(), |x| x.1.clone())
            })
            .collect();
        slaves.sort_by(|a, b| crate::sys::natural_cmp(a, b));
        slaves.dedup();
        b.slaves = slaves;
    }
}

/// Every block device the kernel has, whole devices then their partitions,
/// in natural name order.  Empty devices (unused loop devices, empty CD
/// drives) are left out, and so are source open's snapshots of md members
/// (`splice_md_snapshots`).
pub(crate) fn scan(sys: &Sys) -> Vec<BlockDev> {
    let mut out = Vec::new();
    for name in sys.list("/sys/block") {
        let sysfs = format!("/sys/block/{name}");
        let dev = read_dev(sys, &sysfs, &name, kind_of(&name), None);
        if dev.size_bytes == 0 {
            continue;
        }
        let parts: Vec<String> = sys
            .list(&sysfs)
            .into_iter()
            .filter(|e| sys.is_file(&format!("{sysfs}/{e}/partition")))
            .collect();
        out.push(dev);
        for p in parts {
            out.push(read_dev(
                sys,
                &format!("{sysfs}/{p}"),
                &p,
                Kind::Partition,
                Some(&name),
            ));
        }
    }
    splice_md_snapshots(&mut out);
    out
}

/// Splits a device-mapper name the way LVM builds it: "vg-lv" with dashes
/// inside each name doubled.
pub(crate) fn split_lvm_dm_name(dm: &str) -> Option<(String, String)> {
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

    /// A whole-disk member under source open's snapshot shows its array's
    /// partitions, as it doesn't on the installed system (QA 25); a stale
    /// one, which has no snapshot, keeps them.
    #[test]
    fn a_member_disks_partitions_are_its_arrays() {
        let t = Tree::new("md-snap-disk");
        let z = [0u8; 8192];
        for (d, no) in [("sda", 0), ("sdb", 16)] {
            t.disk(d, &format!("8:{no}"), &z, 512).partition(
                d,
                &format!("{d}1"),
                &format!("8:{}", no + 1),
                1,
                2,
                8,
                &z,
            );
        }
        t.file("/sys/block/sda/holders/dm-0", "")
            .disk("dm-0", "253:0", &z, 512)
            .file("/sys/block/dm-0/dm/name", "bko-src-md-sda\n")
            .file("/sys/block/dm-0/dm/uuid", "BKO-SRC-MD-sda\n")
            .file("/sys/block/dm-0/slaves/sda", "")
            .file("/sys/block/dm-0/slaves/loop0", "")
            .file("/sys/block/dm-0/holders/md127", "")
            .disk("loop0", "7:0", &z, 512)
            .file("/sys/block/loop0/holders/dm-0", "")
            .disk("md127", "9:127", &z, 512)
            .file("/sys/block/md127/slaves/dm-0", "")
            .partition("md127", "md127p1", "259:0", 1, 2, 8, &z);
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let found = scan(&s);
        let names: Vec<&str> = found.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["md127", "md127p1", "sda", "sdb", "sdb1"]);
        assert_eq!(found[2].holders, ["md127"]);
    }

    #[test]
    fn udev_db_parsing() {
        let u = parse_udev(
            "S:disk/by-id/ata-X\nS:disk/by-path/pci-0000:00:1f.2-ata-1\nW:4\nI:123\nE:ID_FS_TYPE=ext4\nE:ID_FS_UUID=abc\nE:ID_PATH=pci-0000\nE:NOEQUALS\nG:systemd\nQ:systemd\nV:1\n",
        );
        assert_eq!(u.get("ID_FS_TYPE"), Some("ext4"));
        assert_eq!(u.get("NOEQUALS"), None);
        assert_eq!(
            u.links,
            vec![
                "/dev/disk/by-id/ata-X",
                "/dev/disk/by-path/pci-0000:00:1f.2-ata-1"
            ]
        );
        assert!(parse_udev("").props.is_empty());
    }

    #[test]
    fn kinds() {
        assert_eq!(kind_of("sda"), Kind::Disk);
        assert_eq!(kind_of("nvme0n1"), Kind::Disk);
        assert_eq!(kind_of("vda"), Kind::Disk);
        assert_eq!(kind_of("dm-0"), Kind::Dm);
        assert_eq!(kind_of("md127"), Kind::Md);
        assert_eq!(kind_of("md_home"), Kind::Md);
        assert_eq!(kind_of("md_d0"), Kind::Md);
        assert_eq!(kind_of("mdx"), Kind::Disk);
        assert_eq!(kind_of("loop7"), Kind::Loop);
        assert_eq!(kind_of("zram0"), Kind::Zram);
        assert_eq!(kind_of("sr0"), Kind::Rom);
        assert_eq!(kind_of("fd0"), Kind::Floppy);
        assert_eq!(kind_of("nbd3"), Kind::Nbd);
        assert_eq!(kind_of("ram0"), Kind::Ram);
        assert_eq!(kind_of("mmcblk0"), Kind::Disk);
        for k in [
            Kind::Disk,
            Kind::Partition,
            Kind::Dm,
            Kind::Md,
            Kind::Loop,
            Kind::Zram,
            Kind::Rom,
            Kind::Floppy,
            Kind::Nbd,
            Kind::Ram,
        ] {
            assert!(!k.name().is_empty());
        }
    }

    #[test]
    fn lvm_names() {
        assert_eq!(
            split_lvm_dm_name("vg0-root"),
            Some(("vg0".into(), "root".into()))
        );
        assert_eq!(
            split_lvm_dm_name("my--vg-lv--a"),
            Some(("my-vg".into(), "lv-a".into()))
        );
        assert_eq!(
            split_lvm_dm_name("debian--vg-swap_1"),
            Some(("debian-vg".into(), "swap_1".into()))
        );
        assert_eq!(split_lvm_dm_name("nodash"), None);
        assert_eq!(split_lvm_dm_name("-lv"), None);
        assert_eq!(split_lvm_dm_name("vg-"), None);
        assert_eq!(
            split_lvm_dm_name("vg-thin-tpool"),
            Some(("vg".into(), "thin-tpool".into()))
        );
    }

    #[test]
    fn a_hidden_device_has_no_wwn_of_its_own() {
        let of = |hidden: Option<&str>| {
            wwn(
                |p| match p.rsplit('/').next() {
                    Some("wwid") => Some("eui.0025384361a08d76\n".to_string()),
                    Some("hidden") => hidden.map(str::to_string),
                    _ => None,
                },
                "nvme0c0n1",
            )
        };
        assert!(of(None).is_some() && of(Some("0\n")).is_some());
        assert_eq!(of(Some("1\n")), None);
    }

    #[test]
    fn scans_fake_sysfs() {
        let t = Tree::new("blockdev");
        let img = vec![0u8; 1 << 20];
        t.disk("vda", "254:0", &img, 512)
            .partition("vda", "vda1", "254:1", 1, 2048, 1024, &img)
            .partition("vda", "vda2", "254:2", 2, 4096, 2048, &img)
            .partition("vda", "vda10", "254:10", 10, 8192, 100, &img)
            .file("/sys/block/vda/vda2/holders/dm-0", "")
            .disk("dm-0", "253:0", &img[..65536], 512)
            .file("/sys/block/dm-0/dm/name", "vg0-root\n")
            .file("/sys/block/dm-0/dm/uuid", "LVM-abc\n")
            .file("/sys/block/dm-0/slaves/vda2", "")
            .disk("loop0", "7:0", &[], 512)
            .disk("sr0", "11:0", &[], 2048)
            .file("/sys/block/vda/device/model", "QEMU HARDDISK   \n")
            .file("/sys/block/vda/queue/discard_max_bytes", "2147483136\n")
            .file("/run/udev/data/b254:0", "S:disk/by-path/virtio-pci-0000:00:04.0\nE:ID_SERIAL_SHORT=SER123\nE:ID_PATH=pci-0000:00:04.0\n");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let devs = scan(&s);
        let names: Vec<&str> = devs.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, vec!["dm-0", "vda", "vda1", "vda2", "vda10"]);
        let vda = &devs[1];
        assert_eq!(vda.kind, Kind::Disk);
        assert_eq!(vda.size_bytes, 1 << 20);
        assert_eq!(vda.model.as_deref(), Some("QEMU HARDDISK"));
        assert_eq!(vda.serial.as_deref(), Some("SER123"));
        assert_eq!(vda.transport().as_deref(), Some("virtio"));
        assert_eq!(vda.discard_max_bytes, Some(2_147_483_136));
        assert_eq!(vda.removable, Some(false));
        assert_eq!(
            vda.udev.links,
            vec!["/dev/disk/by-path/virtio-pci-0000:00:04.0"]
        );
        let vda2 = &devs[3];
        assert_eq!(vda2.kind, Kind::Partition);
        assert_eq!(vda2.parent.as_deref(), Some("vda"));
        assert_eq!(vda2.partition_number, Some(2));
        assert_eq!(vda2.start_sectors, Some(4096));
        assert_eq!(vda2.size_bytes, 2048 * 512);
        assert_eq!(vda2.holders, vec!["dm-0"]);
        assert_eq!(vda2.logical_block_size, 512);
        assert_eq!(vda2.model, None);
        assert_eq!(vda2.removable, None);
        assert_eq!(vda2.sysfs(), "/sys/block/vda/vda2");
        assert_eq!(vda2.dev_path(), "/dev/vda2");
        let dm = &devs[0];
        assert_eq!(dm.kind, Kind::Dm);
        assert_eq!(dm.dm_name.as_deref(), Some("vg0-root"));
        assert_eq!(dm.dm_uuid.as_deref(), Some("LVM-abc"));
        assert_eq!(dm.slaves, vec!["vda2"]);
        assert_eq!(dm.sysfs(), "/sys/block/dm-0");
    }

    /// Open question 43: a virtio-blk disk's serial is in the block
    /// device's own `serial` (no device/serial, no udev record); a disk
    /// with none, or an empty one, has none; a partition never has one.
    #[test]
    fn a_virtio_disks_own_serial() {
        let t = Tree::new("blockdev-virtio-serial");
        let img = vec![0u8; 1 << 20];
        t.disk("vda", "254:0", &img, 512)
            .partition("vda", "vda1", "254:1", 1, 2048, 1024, &img)
            .file("/sys/block/vda/serial", "  BKO-SRC-1 \n")
            .disk("vdb", "254:16", &img, 512)
            .disk("vdc", "254:32", &img, 512)
            .file("/sys/block/vdc/serial", "\n")
            .disk("sda", "8:0", &img, 512)
            .file("/sys/block/sda/device/serial", "DRIVER-SN\n")
            .file("/sys/block/sda/serial", "OWN-SN\n")
            .file("/run/udev/data/b8:0", "E:ID_SERIAL_SHORT=UDEV-SN\n");
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        let devs = scan(&s);
        let serial = |n: &str| {
            devs.iter()
                .find(|d| d.name == n)
                .and_then(|d| d.serial.clone())
        };
        assert_eq!(serial("vda").as_deref(), Some("BKO-SRC-1"));
        assert_eq!(serial("vda1"), None);
        assert_eq!(serial("vdb"), None);
        assert_eq!(serial("vdc"), None);
        // The driver's comes first.
        assert_eq!(serial("sda").as_deref(), Some("DRIVER-SN"));
    }

    #[test]
    fn transports() {
        let mk = |name: &str, props: &[(&str, &str)]| BlockDev {
            name: name.into(),
            kind: Kind::Disk,
            devno: String::new(),
            size_bytes: 1,
            parent: None,
            partition_number: None,
            start_sectors: None,
            holders: vec![],
            slaves: vec![],
            logical_block_size: 512,
            physical_block_size: 512,
            rotational: None,
            removable: None,
            read_only: None,
            discard_max_bytes: None,
            model: None,
            vendor: None,
            serial: None,
            wwid: None,
            firmware: None,
            dm_name: None,
            dm_uuid: None,
            loop_backing_file: None,
            udev: Udev {
                props: props
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
                links: vec![],
                link_priority: None,
            },
        };
        assert_eq!(mk("nvme0n1", &[]).transport().as_deref(), Some("nvme"));
        assert_eq!(mk("mmcblk0", &[]).transport().as_deref(), Some("mmc"));
        assert_eq!(mk("xvda", &[]).transport().as_deref(), Some("xen"));
        assert_eq!(
            mk("sda", &[("ID_BUS", "ata")]).transport().as_deref(),
            Some("sata")
        );
        assert_eq!(
            mk("sda", &[("ID_BUS", "usb")]).transport().as_deref(),
            Some("usb")
        );
        assert_eq!(
            mk(
                "sda",
                &[
                    ("ID_BUS", "scsi"),
                    ("ID_PATH", "pci-0000:00:05.0-scsi-0:0:0:0")
                ]
            )
            .transport()
            .as_deref(),
            Some("scsi")
        );
        assert_eq!(
            mk(
                "sda",
                &[
                    ("ID_BUS", "scsi"),
                    ("ID_PATH", "virtio-pci-0000:00:05.0-scsi-0:0:0:0")
                ]
            )
            .transport()
            .as_deref(),
            Some("virtio-scsi")
        );
        assert_eq!(
            mk("sda", &[("ID_BUS", "ieee1394")]).transport().as_deref(),
            Some("ieee1394")
        );
        assert_eq!(mk("sda", &[]).transport(), None);
    }
}
