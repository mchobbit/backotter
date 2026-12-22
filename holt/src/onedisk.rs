//! One disk seen by two paths (a SAS disk with two ports, a LUN by two
//! adapters) and no multipath map over them: two whole disks to the kernel.
//! `source open` uses one of them, and the dump records the disk once.
//!
//! A disk left out of a backup is the worst a dump can do, so when in doubt
//! they are two disks: `same` wants the WWN, a serial number of the disk's
//! own and the bytes on it, and `once` that the system isn't using both.

use crate::blockdev::{BlockDev, Kind};
use crate::bytes::ByteSource;
use crate::mounts::Mount;
use crate::sys::Sys;

/// What a whole disk is told by.
pub struct Seen<'a> {
    /// `wwn`'s.
    pub wwn: Option<String>,
    /// In bytes, both.
    pub size: Option<u64>,
    pub sector: Option<u64>,
    /// Every serial number said of it, whoever says it.
    pub serials: Vec<String>,
    /// `own_serials`'.
    pub own: Vec<(&'static str, String)>,
    /// `usb`'s.
    pub usb: bool,
    /// What it and its partitions hold, in order: their filesystem types,
    /// UUIDs and partition UUIDs.
    pub holds: Vec<Vec<String>>,
    /// The Nth of `holds`' devices, read past the page cache.
    pub open: Box<dyn Fn(usize) -> Option<Box<dyn ByteSource>> + 'a>,
}

/// That A and B are one disk by two paths.  A WWN alone isn't enough (USB
/// bridges, cheap disks and copies of virtual ones share theirs), nor is a
/// serial number (a dock may give each disk in it, a copy too, its own), nor
/// what they hold (a copy holds the same).
///
/// # Errors
///
/// What keeps them two, in a few words ("their sizes differ").
pub fn same(a: &Seen<'_>, b: &Seen<'_>) -> Result<(), String> {
    told_alike(a, b)?;
    bytes_alike(a, b)
}

/// `same`, but for the bytes.
fn told_alike(a: &Seen<'_>, b: &Seen<'_>) -> Result<(), String> {
    let no = |why: &str| Err(why.to_string());
    if a.wwn.is_none() || a.wwn != b.wwn {
        return no("no WWN of theirs is the same");
    }
    if a.usb || b.usb {
        return no("a USB bridge may give each disk behind it one WWN and one serial number");
    }
    if a.size.is_none() || a.size != b.size {
        return no("their sizes differ");
    }
    if a.sector.is_none() || a.sector != b.sector {
        return no("their sector sizes differ");
    }
    let own = |x: &Seen<'_>, k: &str| x.own.iter().find(|o| o.0 == k).map(|o| o.1.clone());
    let both: Vec<bool> = a
        .own
        .iter()
        .filter_map(|(k, v)| Some(own(b, k)? == *v))
        .collect();
    if both.contains(&false) || a.serials != b.serials {
        return no("their serial numbers differ");
    }
    if both.is_empty() {
        return no("they give no serial number of their own, apart from the WWN");
    }
    if a.holds != b.holds {
        return no("they don't hold the same");
    }
    Ok(())
}

const MIB: u64 = 1 << 20;

/// That what tells one disk from another is byte for byte the same on A and
/// B and on their partitions.
fn bytes_alike(a: &Seen<'_>, b: &Seen<'_>) -> Result<(), String> {
    let mut blank = true;
    for i in 0..a.holds.len() {
        let (Some(x), Some(y)) = ((a.open)(i), (b.open)(i)) else {
            return Err("what is on them can't be read, so not compared".into());
        };
        let (x, y) = (&*x, &*y);
        let size = x.size();
        if size == 0 || size != y.size() {
            return Err("their sizes differ".into());
        }
        let head = piece_alike(x, y, 0, MIB.min(size))?;
        blank &= head.iter().all(|c| *c == head[0]);
        for (from, to) in spans(&head, size) {
            let mut at = from;
            while at < to {
                let n = MIB.min(to - at);
                let got = piece_alike(x, y, at, n)?;
                blank &= got.iter().all(|c| *c == head[0]);
                at += n;
            }
        }
    }
    if blank {
        return Err("nothing is on them to compare".into());
    }
    Ok(())
}

/// Where a device of SIZE bytes whose first MiB is HEAD keeps more that
/// tells it: its last MiB (a backup GPT, md 0.90 and 1.0, ZFS's last
/// labels), LUKS2's second header and LVM's metadata, btrfs's other
/// superblocks.
fn spans(head: &[u8], size: u64) -> Vec<(u64, u64)> {
    let has = |at: usize, magic: &[u8]| head.get(at..at + magic.len()) == Some(magic);
    let mut v = vec![(size.saturating_sub(MIB).max(MIB), size)];
    if has(0, b"LUKS\xba\xbe") || (0..4).any(|s| has(512 * s, b"LABELONE")) {
        v.push((MIB, 16 * MIB));
    }
    if has(0x1_0040, b"_BHRfS_M") {
        v.extend([64 * MIB, 256 << 30].map(|at| (at, at + 4096)));
    }
    v.iter()
        .map(|&(from, to)| (from, to.min(size)))
        .filter(|(from, to)| from < to)
        .collect()
}

/// The LEN bytes at AT, when A and B have the same there: read again where
/// they differ, for a system that runs from them writes meanwhile.
fn piece_alike(
    a: &dyn ByteSource,
    b: &dyn ByteSource,
    at: u64,
    len: u64,
) -> Result<Vec<u8>, String> {
    let len = usize::try_from(len).map_err(|e| e.to_string())?;
    for _ in 0..3 {
        let (Some(x), Some(y)) = (a.read_exact_at(at, len), b.read_exact_at(at, len)) else {
            return Err("a read error: they can't be compared".into());
        };
        if x == y {
            return Ok(x);
        }
    }
    Err("the bytes on them differ".into())
}

/// The worldwide name of the whole disk KNAME, as READ finds it in sysfs:
/// only a kind no two disks have.  Not a `t10.` one (made of the maker's
/// name and the serial number), an `naa.3` one (given locally), or a value
/// no maker gave: nothing but zeros or one digit, a lone digit in zeros
/// (`eui.0100000000000000`).
pub fn wwn(read: impl Fn(&str) -> Option<String>, kname: &str) -> Option<String> {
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

/// The serial numbers the whole disk KNAME gives itself, each with where it
/// is from: SCSI's unit serial number, by udev's `ID_SCSI_SERIAL` (UDEV)
/// and by the disk's page 0x80 as the kernel keeps it (BYTES reads a file);
/// an `NVMe` namespace's controller's, with the namespace's number and its
/// own names.  Never one made of the WWN (`scsi_id`'s `ID_SERIAL` is;
/// QEMU's disks and some arrays give it as the unit's too).
pub fn own_serials(
    kname: &str,
    wwn: Option<&str>,
    udev: impl Fn(&str) -> Option<String>,
    bytes: impl Fn(&str) -> Option<Vec<u8>>,
) -> Vec<(&'static str, String)> {
    let plain = |s: &str| -> String {
        s.chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
            .to_ascii_lowercase()
    };
    let name = wwn.map(|w| plain(w.split_once('.').map_or(w, |x| x.1)));
    let good = |s: String| {
        let p = plain(&s);
        let said = p.chars().any(|c| Some(c) != p.chars().next());
        let made = name
            .as_ref()
            .is_some_and(|w| w.contains(&p) || p.contains(w.as_str()));
        (said && !made).then_some(s)
    };
    let text = |f: &str| {
        let b = bytes(&format!("/sys/block/{kname}/{f}"))?;
        let t = String::from_utf8_lossy(&b).trim().to_string();
        (!t.is_empty()).then_some(t)
    };
    if kname.starts_with("nvme") {
        let real = |s: &String| s.chars().any(|c| c.is_ascii_alphanumeric() && c != '0');
        let ids: Vec<String> = ["nguid", "eui"].iter().filter_map(|f| text(f)).collect();
        return match (text("device/serial").and_then(good), text("nsid")) {
            (Some(s), Some(n)) if ids.iter().any(real) => {
                vec![("nvme", format!("{s} {n} {}", ids.join(" ")))]
            }
            _ => Vec::new(),
        };
    }
    // The page: 4 bytes (its number the second, its length in the last
    // two), then the serial number.
    let page = bytes(&format!("/sys/block/{kname}/device/vpd_pg80"))
        .filter(|p| p.get(1) == Some(&0x80))
        .and_then(|p| {
            let n = usize::from(u16::from_be_bytes([*p.get(2)?, *p.get(3)?]));
            Some(String::from_utf8_lossy(p.get(4..4 + n)?).into_owned())
        });
    [
        ("ID_SCSI_SERIAL", udev("ID_SCSI_SERIAL")),
        ("vpd_pg80", page),
    ]
    .into_iter()
    .filter_map(|(k, s)| Some((k, good(s?.trim().to_string())?)))
    .collect()
}

/// Whether a whole disk is behind a USB bridge, by udev's record (a
/// bridge's disk may be `ID_BUS=ata`) and by LINK, what its /sys/block
/// entry points to.
pub fn usb(udev: impl Fn(&str) -> Option<String>, link: Option<String>) -> bool {
    udev("ID_BUS").as_deref() == Some("usb")
        || udev("ID_USB_DRIVER").is_some()
        || link.is_some_and(|l| l.split('/').any(|c| c.starts_with("usb")))
}

/// The disk B, of ALL, as `same` compares it.  None for one that isn't
/// compared: no disk, one with no WWN, or one a multipath map is over or
/// was (the map is the disk).
fn seen<'a>(sys: &'a Sys, all: &[BlockDev], b: &BlockDev) -> Option<Seen<'a>> {
    if b.kind != Kind::Disk || b.parent.is_some() {
        return None;
    }
    let wwn = wwn(|p| sys.read(p), &b.name)?;
    let tree = tree(all, &b.name);
    let mpath = |h: &String| {
        all.iter()
            .any(|d| d.name == *h && d.dm_uuid.as_deref().is_some_and(|u| u.contains("mpath-")))
    };
    if tree
        .iter()
        .any(|d| d.udev.get("ID_FS_TYPE") == Some("mpath_member") || d.holders.iter().any(mpath))
    {
        return None;
    }
    let holds = tree
        .iter()
        .map(|d| {
            let u = |k: &str| d.udev.get(k).unwrap_or_default().to_string();
            vec![
                u("ID_FS_TYPE"),
                u("ID_FS_UUID"),
                u("ID_FS_UUID_SUB"),
                u("ID_PART_ENTRY_UUID"),
                format!(
                    "{:?} {:?} {}",
                    d.partition_number, d.start_sectors, d.size_bytes
                ),
            ]
        })
        .collect();
    let udev = |k: &str| b.udev.get(k).map(str::to_string);
    let mut serials = crate::disksel::linux_serials(sys, b);
    serials.extend(udev("ID_SERIAL_SHORT"));
    let paths: Vec<String> = tree.iter().map(|d| d.dev_path()).collect();
    Some(Seen {
        size: Some(b.size_bytes),
        sector: Some(b.logical_block_size),
        serials,
        own: own_serials(&b.name, Some(&wwn), udev, |p| sys.read_bytes(p)),
        usb: usb(udev, sys.readlink(&format!("/sys/block/{}", b.name))),
        holds,
        open: Box::new(move |i| {
            // (Only root's dump reads a device.)
            let p = paths.get(i).filter(|_| sys.privileged)?;
            let f = crate::bytes::FileSource::open_direct(&sys.p(p)).ok()?;
            Some(Box::new(f) as Box<dyn ByteSource>)
        }),
        wwn: Some(wwn),
    })
}

/// The whole disk NAME of ALL, then its partitions.
fn tree<'a>(all: &'a [BlockDev], name: &str) -> Vec<&'a BlockDev> {
    all.iter()
        .filter(|d| d.parent.is_none() && d.name == name)
        .chain(all.iter().filter(|d| d.parent.as_deref() == Some(name)))
        .collect()
}

/// What uses each device of ALL.
struct Uses {
    mounts: Vec<Mount>,
    /// The devices (kernel names) of the swaps, of btrfs and bcachefs, and
    /// of the imported pools.
    names: Vec<String>,
    /// ZFS is here and doesn't say which devices its pools are on.
    pools: bool,
}

impl Uses {
    fn new(sys: &Sys, all: &[BlockDev]) -> Self {
        let real = |p: &str| crate::load::target::resolve_name(sys, p);
        let mut names: Vec<String> = sys
            .read("/proc/swaps")
            .map(|t| crate::mounts::parse_swaps(&t))
            .unwrap_or_default()
            .iter()
            .map(|s| real(&s.file))
            .collect();
        for fs in ["btrfs", "bcachefs"] {
            names.extend(fs_devices(sys, fs).into_iter().flatten());
        }
        names.extend(
            all.iter()
                .filter_map(|d| d.loop_backing_file.as_deref())
                .filter(|f| f.starts_with("/dev/"))
                .map(real),
        );
        let zfs = |d: &BlockDev| d.udev.get("ID_FS_TYPE") == Some("zfs_member");
        let mut pools = false;
        if all.iter().any(zfs) && sys.is_dir("/proc/spl/kstat/zfs") {
            match sys.run("zpool", &["status", "-P"]) {
                Some(t) => names.extend(
                    t.split_whitespace()
                        .filter(|w| w.starts_with("/dev/"))
                        .map(real),
                ),
                None => pools = true,
            }
        }
        Self {
            mounts: sys
                .read("/proc/self/mountinfo")
                .map(|t| crate::mounts::parse_mountinfo(&t))
                .unwrap_or_default(),
            names,
            pools,
        }
    }

    /// How often the disk NAME and its partitions are mounted, swapped on or
    /// a filesystem's; and what holds them.
    fn of<'a>(&self, all: &'a [BlockDev], name: &str) -> (usize, Vec<&'a String>) {
        let tree = tree(all, name);
        let n = tree
            .iter()
            .map(|d| {
                let path = d.dev_path();
                let at = |m: &&Mount| m.devno == d.devno || m.source.split(':').any(|s| s == path);
                let pool = self.pools && d.udev.get("ID_FS_TYPE") == Some("zfs_member");
                self.mounts.iter().filter(at).count()
                    + usize::from(pool || self.names.contains(&d.name))
            })
            .sum();
        (n, tree.iter().flat_map(|d| &d.holders).collect())
    }

    /// That the system uses no more than one of the disks A and B, or both
    /// for one md array or one volume group.
    fn one(&self, all: &[BlockDev], a: &str, b: &str) -> Result<(), String> {
        // A mirror of two disks made or given alike.
        let mut parts = tree(all, a).into_iter().zip(tree(all, b));
        if parts.any(|(a, b)| a.holders.iter().any(|h| b.holders.contains(h))) {
            return Err("one device is on the same part of both".into());
        }
        let ((na, ha), (nb, hb)) = (self.of(all, a), self.of(all, b));
        if na + ha.len() == 0 || nb + hb.len() == 0 {
            return Ok(());
        }
        let thing = |h: &String| {
            let d = all.iter().find(|d| d.name == *h)?;
            match d.dm_uuid.as_deref().and_then(|u| u.strip_prefix("LVM-")) {
                Some(id) => id.get(..32).map(str::to_string),
                None => (d.kind == Kind::Md).then(|| h.clone()),
            }
        };
        let things: Vec<Option<String>> = ha.into_iter().chain(hb).map(thing).collect();
        if na + nb == 0 && things[0].is_some() && things.iter().all(|t| *t == things[0]) {
            return Ok(());
        }
        Err("both are in use".into())
    }
}

/// The devices (kernel names) of each mounted btrfs or bcachefs (FSTYPE), as
/// sysfs lists them: /sys/fs/btrfs/FSID/devices/NAME,
/// /sys/fs/bcachefs/UUID/dev-N/block (a link to the device).
pub fn fs_devices(sys: &Sys, fstype: &str) -> Vec<Vec<String>> {
    let top = format!("/sys/fs/{fstype}");
    sys.list(&top)
        .iter()
        .map(|fs| {
            if fstype == "btrfs" {
                return sys.list(&format!("{top}/{fs}/devices"));
            }
            sys.list(&format!("{top}/{fs}"))
                .iter()
                .filter(|d| d.starts_with("dev-"))
                .filter_map(|d| sys.readlink(&format!("{top}/{fs}/{d}/block")))
                .filter_map(|l| l.rsplit('/').next().map(str::to_string))
                .collect()
        })
        .collect()
}

/// Two disks of one WWN that aren't shown to be one.
pub struct Unproven {
    pub disks: [String; 2],
    pub wwn: String,
    pub why: String,
}

/// `look`'s devices.
pub fn once(sys: &Sys, all: Vec<BlockDev>) -> Vec<BlockDev> {
    look(sys, all).0
}

/// ALL (`blockdev::scan`'s) with each disk once: of the paths to one disk,
/// the one the system uses most (what is mounted, held or swapped on), else
/// the first.  The others go, with their partitions, into its `others` and
/// its partitions', and what they hold is then held by it.  And the disks
/// that may be one, but stay two.
pub fn look(sys: &Sys, mut all: Vec<BlockDev>) -> (Vec<BlockDev>, Vec<Unproven>) {
    let disks: Vec<(String, Seen<'_>)> = all
        .iter()
        .filter_map(|b| Some((b.name.clone(), seen(sys, &all, b)?)))
        .collect();
    let mut unproven = Vec::new();
    if !disks
        .iter()
        .enumerate()
        .any(|(i, d)| disks[..i].iter().any(|x| x.1.wwn == d.1.wwn))
    {
        return (all, unproven);
    }
    let uses = Uses::new(sys, &all);
    let mut groups: Vec<Vec<&(String, Seen<'_>)>> = Vec::new();
    for d in &disks {
        let mut one = |x: &(String, Seen<'_>)| {
            if x.1.wwn != d.1.wwn {
                return false;
            }
            let r = told_alike(&x.1, &d.1)
                .and_then(|()| uses.one(&all, &x.0, &d.0))
                .and_then(|()| bytes_alike(&x.1, &d.1));
            if let Err(why) = &r {
                unproven.push(Unproven {
                    disks: [x.0.clone(), d.0.clone()],
                    wwn: d.1.wwn.clone().unwrap_or_default(),
                    why: why.clone(),
                });
            }
            r.is_ok()
        };
        match groups.iter_mut().find(|g| g.iter().all(|x| one(x))) {
            Some(g) => g.push(d),
            None => groups.push(vec![d]),
        }
    }
    let groups: Vec<Vec<String>> = groups
        .iter()
        .filter(|g| g.len() > 1)
        .map(|g| g.iter().map(|d| d.0.clone()).collect())
        .collect();
    drop(disks);
    for names in groups {
        let count = |all: &[BlockDev], n: &str| {
            let (n, held) = uses.of(all, n);
            n + held.len()
        };
        let mut used = &names[0];
        for n in &names[1..] {
            if count(&all, n) > count(&all, used) {
                used = n;
            }
        }
        for other in names.iter().filter(|n| *n != used) {
            let pairs: Vec<(BlockDev, String)> = tree(&all, other)
                .into_iter()
                .cloned()
                .zip(tree(&all, used).iter().map(|d| d.name.clone()))
                .collect();
            all.retain(|d| !pairs.iter().any(|(o, _)| o.name == d.name));
            for d in &mut all {
                let mut moved = false;
                for s in &mut d.slaves {
                    if let Some((_, u)) = pairs.iter().find(|(o, _)| o.name == *s) {
                        s.clone_from(u);
                        moved = true;
                    }
                }
                if let Some((o, _)) = pairs.iter().find(|(_, u)| *u == d.name) {
                    d.others.push((o.name.clone(), o.devno.clone()));
                    // Its /dev/disk/by-path names, by which GRUB's install
                    // device or a pool's vdev may be known.
                    d.udev.links.extend(o.udev.links.iter().cloned());
                    d.udev.links.sort();
                    d.udev.links.dedup();
                    moved |= !o.holders.is_empty();
                    d.holders.extend(o.holders.iter().cloned());
                }
                if moved {
                    for v in [&mut d.slaves, &mut d.holders] {
                        v.sort_by(|a, b| crate::sys::natural_cmp(a, b));
                        v.dedup();
                    }
                }
            }
        }
    }
    (all, unproven)
}

/// NAME, or the name in DEVS (`once`'s) of the device that NAME is another
/// path to.
pub fn used<'a>(devs: impl IntoIterator<Item = &'a BlockDev>, name: &str) -> String {
    devs.into_iter()
        .find(|d| d.others.iter().any(|o| o.0 == name))
        .map_or_else(|| name.to_string(), |d| d.name.clone())
}

/// MOUNTS with those of another path to one of DEVS (`once`'s) as mounts of
/// that one: an automount the dump triggers may take either.
pub fn mounts<'a>(
    devs: impl IntoIterator<Item = &'a BlockDev>,
    mut mounts: Vec<Mount>,
) -> Vec<Mount> {
    for d in devs {
        for (name, devno) in &d.others {
            let other = format!("/dev/{name}");
            for m in &mut mounts {
                if m.devno == *devno {
                    m.devno.clone_from(&d.devno);
                }
                if m.source.split(':').any(|s| s == other) {
                    let named = |s: &str| {
                        if s == other {
                            d.dev_path()
                        } else {
                            s.to_string()
                        }
                    };
                    m.source = m.source.split(':').map(named).collect::<Vec<_>>().join(":");
                }
            }
        }
    }
    mounts
}
