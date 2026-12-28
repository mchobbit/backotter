//! illumos' report (`OmniOS`, OpenIndiana): disks from diskinfo, the EFI
//! label (GPT) or MBR read off each disk's p0 node, slices named cXtYdZsN,
//! ZFS (the root pool and its boot environments), the mounts from
//! /etc/mnttab and the boot setup.

use super::{Family, Found, RawDisk, found_json, open, read_disk};
use crate::json::{Obj, Value};
use crate::report::{BackupSource, zfs_mounted_twice};
use crate::sys::Sys;
use crate::zfs_be::{self, BootEnv};
use std::collections::{BTreeMap, BTreeSet};

/// A disk as a tool lists it: its name, size in bytes and model.
type Listed = (String, u64, String);

/// A row of mnttab: what is mounted, where, its file system's type, and the
/// mount's options.
type Mount = (String, String, String, String);

/// `diskinfo -Hp`: "TYPE DISK VID PID SIZE RMV SSD", tab-separated.
pub fn parse_diskinfo(text: &str) -> Vec<Listed> {
    // autorewritten
    text.lines()
        .filter_map(|line| {
            let [_, disk, vendor, product, size, ..] = line.split('\t').collect::<Vec<_>>()[..]
            else {
                return None;
            };
            Some((
                disk.to_string(),
                size.trim().parse().ok()?,
                format!("{} {}", vendor.trim(), product.trim()),
            ))
        })
        .collect()
}

/// /etc/mnttab: special, mount point, type, options, time.
pub fn parse_mnttab(text: &str) -> Vec<Mount> {
    // autorewritten
    text.lines()
        .filter_map(|line| {
            let [special, at, fstype, options, ..] = line.split('\t').collect::<Vec<_>>()[..]
            else {
                return None;
            };
            Some((
                special.to_string(),
                at.to_string(),
                fstype.to_string(),
                options.to_string(),
            ))
        })
        .collect()
}

/// `iostat -En`: per device a "cXtYdZ  Soft Errors: ..." line, then its
/// "Vendor: V Product: P Revision: ..." (or "Model: M Revision: ...") and
/// "Size: 17.18GB <17179869184 bytes>".  Devices without media (a CD
/// drive's 0 bytes) are left out.
pub fn parse_iostat_en(text: &str) -> Vec<Listed> {
    // autorewritten
    const AFTER_MODEL: &[&str] = &["Revision:", "Serial No:"];
    let mut found: Vec<Listed> = Vec::new();
    for line in text.lines() {
        if line.contains("Soft Errors:") && !line.starts_with(char::is_whitespace) {
            let name = line.split_whitespace().next().unwrap_or_default();
            found.push((name.to_string(), 0, String::new()));
        } else if let Some((_, size, model)) = found.last_mut() {
            if let Some(vendor) = between(line, "Vendor:", &["Product:"]) {
                let product = between(line, "Product:", AFTER_MODEL).unwrap_or_default();
                *model = format!("{vendor} {product}").trim().to_string();
            } else if let Some(name) = between(line, "Model:", AFTER_MODEL) {
                *model = name.to_string();
            }
            if let Some(bytes) = bytes_of_size(line) {
                *size = bytes;
            }
        }
    }
    found.retain(|(_, size, _)| *size > 0);
    found
}

/// What LINE has after LABEL, up to the first of ENDS or its own end.
fn between<'a>(line: &'a str, label: &str, ends: &[&str]) -> Option<&'a str> {
    let (_, rest) = line.split_once(label)?;
    let end = ends.iter().filter_map(|end| rest.find(end)).min();
    Some(rest[..end.unwrap_or(rest.len())].trim())
}

/// The exact number in "Size: 17.18GB <17179869184 bytes>".
fn bytes_of_size(line: &str) -> Option<u64> {
    let (_, size) = line.split_once("Size:")?;
    let (_, exact) = size.split_once('<')?;
    exact.split_whitespace().next()?.parse().ok()
}

pub fn disks(sys: &Sys) -> Vec<RawDisk> {
    // autoreviewed: original kept
    // diskinfo, killed when it runs out of time (sys.rs), can still hang
    // in the kernel and leave nothing (the rescuer, cinqcent 2026-11-21:
    // `diskinfo -Hp` stuck for two hours just after a restore, while
    // `format` listed every disk): asked once more, then the disks are
    // iostat -En's, from the kernel's statistics without opening any disk.
    let mut text = sys.run("diskinfo", &["-Hp"]);
    if text.is_none() {
        let _ = sys.run("devfsadm", &["-c", "disk"]);
        text = sys.run("diskinfo", &["-Hp"]);
    }
    let Some(text) = text else {
        let found = sys
            .run("iostat", &["-En"])
            .map(|t| parse_iostat_en(&t))
            .unwrap_or_default();
        sys.warn(if found.is_empty() {
            let why =
                "`diskinfo -Hp` failed or ran out of time twice, and `iostat -En` listed no disk";
            sys.no_disks(why);
            format!("no disk listing: {why}")
        } else {
            "`diskinfo -Hp` failed or ran out of time twice: the disks are `iostat -En`'s"
                .to_string()
        });
        return raw_disks(sys, found);
    };
    // Just after a disk's label changed, its links are being remade and
    // diskinfo may leave it out for a moment: asked again then.  Counted by
    // name: a disk named twice (raw_disks) is no disk found.
    let distinct = |found: &[(String, u64, String)]| {
        found
            .iter()
            .map(|d| d.0.as_str())
            .collect::<BTreeSet<_>>()
            .len()
    };
    let mut found = parse_diskinfo(&text);
    for _ in 0..5 {
        let _ = sys.run("devfsadm", &["-c", "disk"]);
        let again = parse_diskinfo(&sys.run("diskinfo", &["-Hp"]).unwrap_or_default());
        if distinct(&again) <= distinct(&found) {
            break;
        }
        found = again;
    }
    raw_disks(sys, found)
}

/// FOUND's disks, each once, in its order.  diskinfo can list a disk twice
/// (oi2610, 2026-12-02: c2t0d0, the same in every field, during a dump of a
/// guest whose `diskinfo -Hp` listed it once after boot), and load refuses
/// a target two disks of the layout share: a name is one disk, the first
/// line's, and a second size for it is said.
fn raw_disks(sys: &Sys, found: Vec<(String, u64, String)>) -> Vec<RawDisk> {
    // autoreviewed: original kept
    let mut sizes: BTreeMap<String, u64> = BTreeMap::new();
    found
        .into_iter()
        .filter(|(n, size, _)| {
            let Some(first) = sizes.get(n) else {
                sizes.insert(n.clone(), *size);
                return true;
            };
            if first != size {
                sys.warn(format!(
                    "{n}: listed twice, with {first} and {size} bytes: taken to have {first}"
                ));
            }
            false
        })
        .map(|(n, size, model)| RawDisk {
            path: format!("/dev/rdsk/{n}p0"),
            name: n,
            size,
            sector: 512,
            model: Some(model),
            serial: None,
        })
        .collect()
}

/// A slice's name: an EFI label's entry N is slice N-1.
pub fn slice_name(disk: &str, n: u32) -> String {
    format!("{disk}s{}", n.saturating_sub(1))
}

/// `storage.backup_sources` of a dump whose `storage.mounts` and
/// `storage.zfs` are MOUNTS and ZFS, and what goes with them: the warnings,
/// and ZFS's datasets of the boot environments that aren't booted recorded
/// as not mounted.  None without sources (no ZFS, or zpool and zfs said
/// nothing).
fn backup_sources(
    sys: &Sys,
    mounts: &[Value],
    zfs: &mut Value,
    mnttab: &[(String, String, String, String)],
) -> Option<Vec<Value>> {
    // autorewritten
    // (ZFS as it is, before `other_bes_not_mounted` changes it.)
    let storage = Obj::new()
        .set("mounts", mounts.to_vec())
        .set("zfs", zfs.clone())
        .build();
    let (bes, mut sources, warnings) = zfs_be::dump_sources_illumos(&storage);
    for w in warnings {
        sys.warn(w);
    }
    if let Some(tools) = zfs.at_mut(&["tools"]) {
        sources.extend(live_sources(mnttab, tools, &bes));
        other_bes_not_mounted(tools, &bes);
    }
    sources.sort_by(|a, b| a.path.cmp(&b.path));
    (!sources.is_empty()).then(|| sources.iter().map(BackupSource::to_json).collect())
}

/// The filesystems a whole-system backup reads where the running system has
/// them mounted: each zfs row of MOUNTS (mnttab's rows) that is a dataset
/// of TOOLS, so no snapshot.  A non-booted boot environment's aren't: what
/// a backup reads of them it mounts itself (`zfs_be::dump_sources_illumos`).
fn live_sources(
    mounts: &[(String, String, String, String)],
    tools: &Value,
    bes: &[BootEnv],
) -> Vec<BackupSource> {
    // autorewritten
    let datasets = tools.arr_at(&["datasets"]);
    let is_dataset = |name: &str| datasets.iter().any(|d| d.get_str("name") == Some(name));
    // (One per path: of two mounted at one, the later, on top.)
    let mut by_path: BTreeMap<&str, &str> = BTreeMap::new();
    for (dataset, at, fstype, _) in mounts {
        if fstype == "zfs"
            && is_dataset(dataset)
            && !zfs_be::in_illumos_be_dir(at)
            && !of_other_be(dataset, bes)
        {
            by_path.insert(at, dataset);
        }
    }
    let mut sources: Vec<BackupSource> = by_path
        .into_iter()
        .map(|(at, dataset)| BackupSource {
            path: at.to_string(),
            from: Some(at.to_string()),
            device: None,
            fstype: "zfs".to_string(),
            source: dataset.to_string(),
            subvol: None,
            mount: None,
            note: None,
        })
        .collect();
    zfs_mounted_twice(&mut sources);
    sources
}

/// Records a non-booted boot environment's datasets as not mounted, wherever
/// a backup (or beadm) had them while the dump was made: a load that doesn't
/// know boot environments' sources mounts each dataset that was mounted at
/// its mountpoint, which for these is the booted one's (`/`, `/var`).
/// `storage.mounts` has them as they were.
fn other_bes_not_mounted(tools: &mut Value, bes: &[BootEnv]) {
    let datasets = tools.get_mut("datasets").and_then(Value::as_array_mut);
    for d in datasets.into_iter().flatten() {
        if d.get_str("mounted") == Some("yes")
            && d.get_str("name").is_some_and(|name| of_other_be(name, bes))
        {
            d.put("mounted", "no");
        }
    }
}

/// Whether DATASET belongs to one of BES that isn't booted.
fn of_other_be(dataset: &str, bes: &[BootEnv]) -> bool {
    bes.iter().any(|be| be.inactive() && be.holds(dataset))
}

/// mnttab's rows (`parse_mnttab`): special, mount point, type, options.
type Mnttab = [(String, String, String, String)];

/// The file systems that `storage.mounts` leaves out: the kernel's own, and
/// lofs, a second view of files that are mounted elsewhere.
const NOT_IN_MOUNTS: [&str; 10] = [
    "proc", "mntfs", "devfs", "dev", "ctfs", "objfs", "sharefs", "fd", "bootfs", "lofs",
];

/// This system's dump.  The order in which things are asked here is the
/// order of the dump's warnings.
pub fn report(
    sys: &Sys,
    fam: Family,
    os: Option<&crate::osrel::OsRelease>,
    generated: &str,
) -> Value {
    // autorewritten
    let hostname = sys.run("hostname", &[]).map(|s| s.trim().to_string());
    let firmware = match sys.run("prtconf", &["-v"]) {
        Some(t) if t.contains("efi-systab") => "uefi",
        Some(_) => "bios",
        None => super::firmware_unknown(sys, "prtconf", "`prtconf -v`", None),
    };
    let mnttab = parse_mnttab(&sys.read("/etc/mnttab").unwrap_or_else(|| {
        sys.warn(format!("/etc/mnttab can't be read: {}", super::NO_MOUNTS));
        String::new()
    }));
    let (disks_json, slices): (Vec<Value>, Vec<Vec<Found>>) = disks(sys)
        .iter()
        .filter_map(|d| disk_json(sys, d, &mnttab))
        .unzip();
    let mounts = mounts_json(sys, &mnttab);
    let mut zfs = zfs_json(sys, &slices, &mnttab);
    let sources = backup_sources(sys, &mounts, &mut zfs, &mnttab);
    let storage = Obj::new()
        .set("disks", disks_json)
        .set("mounts", mounts)
        .set("swaps", Vec::<Value>::new())
        // vfstab names no filesystem of these disks (ZFS mounts the root
        // pool's datasets): load mounts the pool's.
        .set("fstab", Vec::<Value>::new())
        .set(
            "vfstab",
            sys.read_or_warn("/etc/vfstab", crate::mounts::FSTAB_SAYS),
        )
        .set("zfs", zfs)
        .set_some("backup_sources", sources);
    let loader = Obj::new()
        .set("name", "illumos")
        .set("firmware", firmware)
        .set("evidence", vec!["illumos' loader (installboot)"]);
    let boot = Obj::new()
        .set("loader", loader)
        .set("boot_environments", sys.run("beadm", &["list", "-H"]))
        .set("menu", sys.run("bootadm", &["list-menu"]));
    super::frame(sys, fam, os, generated, hostname, firmware, storage, boot)
}

/// The disk D's part of the report, and the slices found on it.  None, with
/// a warning, for a disk that can't be opened.
fn disk_json(sys: &Sys, d: &RawDisk, mnttab: &Mnttab) -> Option<(Value, Vec<Found>)> {
    // autorewritten
    let Some(src) = open(sys, d) else {
        sys.warn(format!("{}: can't read the disk", d.path));
        return None;
    };
    let (table, found) = read_disk(&src, d, &|n, _| slice_name(&d.name, n));
    sys.warn_unread(&d.path, &src);
    let partitions: Vec<Value> = found
        .iter()
        .map(|f| {
            let at = mounted_at(mnttab, &f.name);
            let mut extra = Obj::new();
            super::esp_image(&src, f, &at, &mut extra);
            found_json(f, at, extra)
        })
        .collect();
    let json = super::disk_obj(d, "disk", Obj::new())
        .set("model", d.model.clone())
        .set("partition_table", super::table_json(table.as_ref(), d))
        .set("partitions", partitions)
        .set_some("boot_code", table.as_ref().map(super::boot_code_json))
        .set("mounted_at", mounted_at(mnttab, &d.name))
        .build();
    Some((json, found))
}

/// The name of the disk or slice whose block device SPECIAL is; None for a
/// dataset or anything else mnttab has there.
fn device_of(special: &str) -> Option<&str> {
    special.strip_prefix("/dev/dsk/")
}

/// Where the disk or slice NAME is mounted, sorted.
fn mounted_at(mnttab: &Mnttab, name: &str) -> Vec<String> {
    let mut at: Vec<String> = mnttab
        .iter()
        .filter(|(special, ..)| device_of(special) == Some(name))
        .map(|(_, at, ..)| at.clone())
        .collect();
    at.sort();
    at
}

/// `storage.mounts`, each mount with its size and space used (`RT10m`).
fn mounts_json(sys: &Sys, mnttab: &Mnttab) -> Vec<Value> {
    // autorewritten
    let mut mounts: Vec<Value> = mnttab
        .iter()
        .filter(|(_, _, fstype, _)| !NOT_IN_MOUNTS.contains(&fstype.as_str()))
        .map(|(special, at, fstype, options)| {
            Obj::new()
                .set("target", at)
                .set("source", special)
                .set("fstype", fstype)
                .set("options", options)
                .set("device", device_of(special))
                .build()
        })
        .collect();
    super::add_usage(&mut mounts, |target| sys.df_usage(target));
    mounts
}

/// `storage.zfs`: the pools whose labels are on SLICES (each disk's),
/// zpool.cache's, and what zpool and zfs say, with the datasets' sizes.
fn zfs_json(sys: &Sys, slices: &[Vec<Found>], mnttab: &Mnttab) -> Value {
    // autorewritten
    let members: Vec<_> = slices
        .iter()
        .flatten()
        .flat_map(|f| f.contents.iter().map(|c| (f.name.clone(), c)))
        .collect();
    let mut zfs = crate::report::zfs_section(
        sys,
        &members,
        &["/etc/zfs/zpool.cache"],
        mnttab.iter().any(|(_, _, fstype, _)| fstype == "zfs"),
        &[],
    );
    crate::report::add_zfs_sizes(sys, &mut zfs, false);
    zfs
}

#[cfg(test)]
mod tests {
    use super::super::{Family, RawDisk};
    use super::{disks, parse_diskinfo, parse_iostat_en, parse_mnttab, report, slice_name};
    use crate::json::Value;
    use crate::sys::{FakeRunner, Runner, Sys};
    use crate::testutil::Tree;
    use std::cell::RefCell;
    use std::rc::Rc;

    // --- the tools' listings ---

    fn disk(name: &str, size: u64, model: &str) -> (String, u64, String) {
        (name.into(), size, model.into())
    }

    #[test]
    fn diskinfo_lines() {
        // autorewritten
        let one = |line: &str| parse_diskinfo(line).pop();
        assert_eq!(
            one("-\tc3t0d0\tVirtio\tBlock Device\t17179869184\tno\tno\n"),
            Some(disk("c3t0d0", GIB16, "Virtio Block Device"))
        );
        // Five fields will do, with spaces around all but the name.
        assert_eq!(
            one("\tc1t0d0\t V \t P \t 9 "),
            Some(disk("c1t0d0", 9, "V P"))
        );
        // No vendor, no product, no size: a disk all the same.
        assert_eq!(
            one("-\tc1t0d0\t\tP\t9\tno\tno"),
            Some(disk("c1t0d0", 9, " P"))
        );
        assert_eq!(
            one("-\tc1t0d0\t\t\t0\tno\tno"),
            Some(disk("c1t0d0", 0, " "))
        );
        // Too few fields, or a size that is no number.
        assert_eq!(one("-\tc1t0d0\tV\t9"), None);
        assert_eq!(one("-\tc1t0d0\tV\tP\t-\tno\tno"), None);
        assert_eq!(one("-\tc1t0d0\tV\tP\t18446744073709551616\tno\tno"), None);
    }

    #[test]
    fn mnttab_rows() {
        // autorewritten
        let row = |special: &str, at: &str, fstype: &str, options: &str| {
            (special.into(), at.into(), fstype.into(), options.into())
        };
        assert_eq!(
            parse_mnttab(
                "rpool/ROOT/omnios-r151058y\t/\tzfs\tdev=4310002\t0\n\
                 /devices\t/devices\tdevfs\tdev=8980000\t1793913084\n\
                 too\tfew\tfields\n\
                 no time\t/a b \tpcfs\t\n"
            ),
            vec![
                row("rpool/ROOT/omnios-r151058y", "/", "zfs", "dev=4310002"),
                row("/devices", "/devices", "devfs", "dev=8980000"),
                row("no time", "/a b ", "pcfs", ""),
            ]
        );
    }

    const IOSTAT_EN: &str = "c1t0d0           Soft Errors: 0 Hard Errors: 0 Transport Errors: 0 \n\
Vendor: QEMU     Product: QEMU DVD-ROM     Revision: 2.5+ Serial No:  \n\
Size: 0.00GB <0 bytes>\n\
Media Error: 0 Device Not Ready: 0 No Device: 0 Recoverable: 0 \n\
Illegal Request: 0 Predictive Failure Analysis: 0 \n\
c2t0d0           Soft Errors: 0 Hard Errors: 0 Transport Errors: 0 \n\
Vendor: Virtio   Product: Block Device     Revision: 0000 Serial No: bkodisk-0 \n\
Size: 17.18GB <17179869184 bytes>\n\
Media Error: 0 Device Not Ready: 0 No Device: 0 Recoverable: 0 \n\
Illegal Request: 0 Predictive Failure Analysis: 0 \n\
c3t0d0           Soft Errors: 0 Hard Errors: 0 Transport Errors: 0 \n\
Model: INTEL SSDPE2KX010T8 Revision: VDV10131 Serial No: PHLJ0001 \n\
Size: 1000.20GB <1000204886016 bytes>\n";
    const GIB16: u64 = 17_179_869_184;
    const TB1: u64 = 1_000_204_886_016;

    #[test]
    fn iostat_en_lists_disks_with_media() {
        // autorewritten
        assert_eq!(
            parse_iostat_en(IOSTAT_EN),
            vec![
                disk("c2t0d0", GIB16, "Virtio Block Device"),
                disk("c3t0d0", TB1, "INTEL SSDPE2KX010T8"),
            ]
        );
        // The last device can be the empty drive.
        let drive_last = "c1t0d0 Soft Errors: 0\nVendor: V Product: P\nSize: 0.00GB <0 bytes>\n";
        assert_eq!(parse_iostat_en(drive_last), vec![]);
    }

    /// What the lines after a device's first say of it.
    #[test]
    fn iostat_en_details() {
        // autorewritten
        let of = |details: &str| {
            let text =
                format!("Size: 1 <1 bytes>\nc1t0d0 Soft Errors: 0\nSize: 9 <9 bytes>\n{details}");
            let found = parse_iostat_en(&text);
            assert_eq!(found.len(), 1, "{found:?}");
            assert_eq!(found[0].0, "c1t0d0");
            (found[0].1, found[0].2.clone())
        };
        for (details, size, model) in [
            ("", 9, ""),
            // An indented line is no new device.
            ("  c2t0d0 Soft Errors: 0 Model: M", 9, "M"),
            ("Vendor: V Product: P Serial No: 1 Revision: 2", 9, "V P"),
            ("Vendor: V Product: P Model: M", 9, "V P Model: M"),
            ("Model: M Vendor: V Product: P Revision: 2", 9, "V P"),
            ("Vendor: Product: P", 9, "P"),
            ("Vendor: V Revision: 2", 9, "V Revision: 2"),
            ("Model: M Serial No: 1 Revision: 2", 9, "M"),
            ("Model: M\nVendor: V Product: P", 9, "V P"),
            ("Vendor: V Product: P\nModel: M", 9, "M"),
            ("Model: M Size: 7 <7 bytes>", 7, "M Size: 7 <7 bytes>"),
            // Not the exact size: the one before stands.
            ("Size: 7\nSize: 7 <7>\nSize: 7 <x bytes>", 9, ""),
        ] {
            assert_eq!(of(details), (size, model.into()), "{details:?}");
        }
    }

    // --- the disks ---

    /// diskinfo's answers in turn (the last one over and over), and
    /// iostat's; devfsadm says nothing.  Every command is noted in `calls`.
    struct Listings {
        diskinfo: Vec<Option<String>>,
        iostat: Option<String>,
        calls: Rc<RefCell<Vec<String>>>,
    }

    impl Runner for Listings {
        fn run(&self, prog: &str, args: &[&str]) -> Option<String> {
            // autorewritten
            let call = format!("{prog} {}", args.join(" "));
            let asked = self.calls.borrow().iter().filter(|c| **c == call).count();
            self.calls.borrow_mut().push(call.clone());
            match call.as_str() {
                "diskinfo -Hp" => {
                    let last = self.diskinfo.len().checked_sub(1)?;
                    self.diskinfo[asked.min(last)].clone()
                }
                "iostat -En" => self.iostat.clone(),
                _ => None,
            }
        }
    }

    /// A disk's name and size.
    type Disk<'a> = (&'a str, u64);

    /// `diskinfo -Hp`'s text for DISKS.
    fn diskinfo(disks: &[Disk<'_>]) -> String {
        let lines = disks
            .iter()
            .map(|(name, size)| format!("-\t{name}\tVirtio\tBlock Device\t{size}\tno\tno"));
        lines.collect::<Vec<_>>().join("\n")
    }

    /// The machine whose diskinfo lists each of LISTS in turn (None: fails)
    /// and whose iostat says IOSTAT, and the commands it was asked.
    fn machine(
        lists: &[Option<&[Disk<'_>]>],
        iostat: Option<&str>,
    ) -> (Sys, Rc<RefCell<Vec<String>>>) {
        // autorewritten
        let calls = Rc::default();
        let runner = Listings {
            diskinfo: lists.iter().map(|l| l.map(diskinfo)).collect(),
            iostat: iostat.map(str::to_string),
            calls: Rc::clone(&calls),
        };
        (Sys::new("/", Box::new(runner), true), calls)
    }

    /// What `disks` makes of a machine's listings.
    #[derive(Debug, PartialEq)]
    struct Listed {
        disks: Vec<(String, u64)>,
        warnings: Vec<String>,
        calls: String,
    }

    fn listed(lists: &[Option<&[Disk<'_>]>], iostat: Option<&str>) -> Listed {
        let (sys, calls) = machine(lists, iostat);
        Listed {
            disks: disks(&sys).into_iter().map(|d| (d.name, d.size)).collect(),
            warnings: sys.warnings(),
            calls: calls.borrow().join(", "),
        }
    }

    /// `Listed` where diskinfo was asked TIMES times, iostat never, and
    /// nothing was warned of.
    fn asked(times: usize, disks: &[Disk<'_>]) -> Listed {
        Listed {
            disks: disks.iter().map(|&(n, s)| (n.into(), s)).collect(),
            warnings: vec![],
            calls: vec!["diskinfo -Hp"; times].join(", devfsadm -c disk, "),
        }
    }

    const A: Disk<'_> = ("c2t0d0", GIB16);
    const B: Disk<'_> = ("c1t0d0", 1_048_576);

    #[test]
    fn a_disk_and_its_slices() {
        // autorewritten
        let (sys, _) = machine(&[Some(&[A])], None);
        assert_eq!(
            disks(&sys),
            vec![RawDisk {
                name: "c2t0d0".into(),
                path: "/dev/rdsk/c2t0d0p0".into(),
                size: GIB16,
                sector: 512,
                model: Some("Virtio Block Device".into()),
                serial: None,
            }]
        );
        assert_eq!(slice_name("c3t0d0", 2), "c3t0d0s1");
        assert_eq!(slice_name("c3t0d0", 1), "c3t0d0s0");
        assert_eq!(slice_name("c3t0d0", 0), "c3t0d0s0");
    }

    /// diskinfo failing (or timed out: `RealRunner` says None either way)
    /// twice: the disks are iostat -En's, with a warning; nothing from
    /// either: a warning that says so, and the dump stops.  A diskinfo that
    /// answers, at once or the second time: its disks, if any, and no iostat.
    #[test]
    fn disks_without_diskinfo() {
        // autorewritten
        let iostat_too = "diskinfo -Hp, devfsadm -c disk, diskinfo -Hp, iostat -En";
        assert_eq!(
            listed(&[], Some(IOSTAT_EN)),
            Listed {
                disks: vec![("c2t0d0".into(), GIB16), ("c3t0d0".into(), TB1)],
                warnings: vec![
                    "`diskinfo -Hp` failed or ran out of time twice: the disks are `iostat -En`'s"
                        .into()
                ],
                calls: iostat_too.into(),
            }
        );

        let why = "`diskinfo -Hp` failed or ran out of time twice, and `iostat -En` listed no disk";
        let empty_drive = "c1t0d0 Soft Errors: 0\nSize: 0.00GB <0 bytes>\n";
        for iostat in [None, Some(empty_drive)] {
            let (sys, calls) = machine(&[], iostat);
            assert_eq!(disks(&sys), vec![]);
            assert_eq!(sys.warnings(), vec![format!("no disk listing: {why}")]);
            assert_eq!(sys.disks_unlisted().as_deref(), Some(why));
            assert_eq!(calls.borrow().join(", "), iostat_too);
        }

        let with_iostat = |lists: &[Option<&[Disk<'_>]>]| listed(lists, Some(IOSTAT_EN));
        assert_eq!(with_iostat(&[Some(&[B])]), asked(2, &[B]));
        assert_eq!(with_iostat(&[None, Some(&[B])]), asked(3, &[B]));
        assert_eq!(with_iostat(&[Some(&[])]), asked(2, &[]));
        assert_eq!(with_iostat(&[Some(&[B]), None]), asked(2, &[B]));
    }

    /// A disk listed twice (oi2610, 2026-12-02) is one, its first line's
    /// place and size kept: diskinfo's lines and iostat's.
    #[test]
    fn a_disk_listed_twice_is_one() {
        assert_eq!(listed(&[Some(&[A, B, A])], None), asked(2, &[A, B]));
        let twice = format!("{IOSTAT_EN}{IOSTAT_EN}");
        assert_eq!(listed(&[], Some(&twice)), listed(&[], Some(IOSTAT_EN)));
    }

    /// Two sizes for one name: the first, with a warning for each other one.
    #[test]
    fn a_disk_listed_with_two_sizes_is_said() {
        // autorewritten
        let found = listed(&[Some(&[A, ("c2t0d0", 5), ("c2t0d0", 6), A])], None);
        assert_eq!(found.disks, asked(2, &[A]).disks);
        assert_eq!(
            found.warnings,
            [
                "c2t0d0: listed twice, with 17179869184 and 5 bytes: taken to have 17179869184",
                "c2t0d0: listed twice, with 17179869184 and 6 bytes: taken to have 17179869184",
            ]
        );
    }

    /// diskinfo asked again: a listing that only repeats a disk is no
    /// longer one, and one that has a disk more is, though the one before
    /// had as many lines.
    #[test]
    fn a_repeat_is_no_disk_found() {
        assert_eq!(
            listed(&[Some(&[A]), Some(&[A, A]), Some(&[A, B])], None),
            asked(2, &[A])
        );
        assert_eq!(
            listed(&[Some(&[A, A]), Some(&[A, B])], None),
            asked(3, &[A, B])
        );
    }

    /// While each listing has a disk more, diskinfo is asked up to five
    /// times again; the last such listing stands alone.
    #[test]
    fn diskinfo_is_asked_until_it_finds_no_more() {
        let all = ["c0", "c1", "c2", "c3", "c4", "c5", "c6", "c7"].map(|name| (name, 9));
        let growing: Vec<_> = (1..=8).map(|n| Some(&all[..n])).collect();
        assert_eq!(listed(&growing[..3], None), asked(4, &all[..3]));
        assert_eq!(listed(&growing, None), asked(6, &all[..6]));
        assert_eq!(
            listed(&[Some(&[A]), Some(&all[..2])], None),
            asked(3, &all[..2])
        );
    }

    // --- the report ---

    /// The dump of the machine whose files T has and whose tools RUNNER has.
    fn dump(t: &Tree, runner: FakeRunner) -> Value {
        let sys = Sys::new(t.root(), Box::new(runner), true);
        report(&sys, Family::Illumos, None, "x")
    }

    /// What V has at PATH ("storage disks 0 name"), as text.
    fn text(v: &Value, path: &str) -> String {
        match v.at(&path.split(' ').collect::<Vec<_>>()) {
            Some(Value::Str(s)) => s.clone(),
            Some(other) => other.compact(),
            None => "absent".into(),
        }
    }

    /// For each object of V's list at PATH, the `text` of its KEYS.
    fn rows(v: &Value, path: &str, keys: &str) -> Vec<String> {
        let row = |o: &Value| keys.split(' ').map(|k| text(o, k)).collect::<Vec<_>>();
        v.arr_at(&path.split(' ').collect::<Vec<_>>())
            .iter()
            .map(|o| row(o).join(" "))
            .collect()
    }

    /// The dump's warnings that start with one of ABOUT.
    fn warnings(v: &Value, about: &[&str]) -> Vec<String> {
        v.arr_at(&["warnings"])
            .iter()
            .filter_map(Value::as_str)
            .filter(|w| about.iter().any(|a| w.starts_with(a)))
            .map(str::to_string)
            .collect()
    }

    /// c3t0d0: an MBR disk with an ESP of 4 MiB (entry 1) and an illumos
    /// slice of 1 MiB at `SLICE_1` (entry 2), neither formatted.
    fn mbr_disk() -> Vec<u8> {
        use crate::parttable::build::mbr_entry;
        let mut img = vec![0u8; 6 << 20];
        mbr_entry(&mut img[..512], 0, 0x80, 0xef, 64, 8192);
        mbr_entry(&mut img[..512], 1, 0, 0xbf, 8256, 2048);
        img
    }
    const MBR_DISK: Disk<'_> = ("c3t0d0", 6 << 20);
    const SLICE_1: usize = 8256 * 512;

    #[test]
    fn disks_in_the_dump() {
        // autorewritten
        let t = Tree::new("illumos-disks");
        t.file("/dev/rdsk/c3t0d0p0", mbr_disk())
            .file("/dev/rdsk/c1t0d0p0", vec![0u8; 4096])
            .file(
                "/etc/mnttab",
                "/dev/dsk/c3t0d0s1\t/z\tpcfs\trw\t0\n\
                 /dev/dsk/c3t0d0s1\t/a\tpcfs\trw\t0\n\
                 /dev/dsk/c1t0d0\t/whole\tudfs\trw\t0\n",
            );
        let blank = ("c1t0d0", 4096);
        let v = dump(
            &t,
            FakeRunner::default().with("diskinfo -Hp", &diskinfo(&[MBR_DISK, blank])),
        );
        assert_eq!(
            rows(&v, "storage disks", "path kind model mounted_at"),
            [
                "/dev/rdsk/c3t0d0p0 disk Virtio Block Device []",
                "/dev/rdsk/c1t0d0p0 disk Virtio Block Device [\"/whole\"]",
            ]
        );
        // The ESP isn't mounted: its image is kept (all zeros, no chunk).
        assert_eq!(
            rows(
                &v,
                "storage disks 0 partitions",
                "name esp_image mounted_at"
            ),
            ["c3t0d0s0 [] []", "c3t0d0s1 absent [\"/a\",\"/z\"]"]
        );
        // A disk without a table has no boot code either.
        assert_eq!(text(&v, "storage disks 1 partition_table"), "null");
        let keys_from_model = |disk: &str| -> Vec<String> {
            let disk = v.at(&["storage", "disks", disk]).and_then(Value::as_object);
            let keys = disk.unwrap().iter().map(|(key, _)| key.clone());
            keys.skip_while(|key| key != "model").collect()
        };
        assert_eq!(
            keys_from_model("0").join(" "),
            "model partition_table partitions boot_code mounted_at"
        );
        assert_eq!(
            keys_from_model("1").join(" "),
            "model partition_table partitions mounted_at"
        );
    }

    /// A mounted ESP has no image in the dump: the backup has its files.
    /// (Mounted twice at one place: said twice.)
    #[test]
    fn a_mounted_esp_is_not_imaged() {
        // autorewritten
        let t = Tree::new("illumos-esp");
        let mount = "/dev/dsk/c3t0d0s0\t/esp\tpcfs\trw\t0\n";
        t.file("/dev/rdsk/c3t0d0p0", mbr_disk())
            .file("/etc/mnttab", mount.repeat(2));
        let v = dump(
            &t,
            FakeRunner::default().with("diskinfo -Hp", &diskinfo(&[MBR_DISK])),
        );
        assert_eq!(
            rows(
                &v,
                "storage disks 0 partitions",
                "name esp_image mounted_at"
            )[0],
            "c3t0d0s0 absent [\"/esp\",\"/esp\"]"
        );
    }

    /// A slice with a pool's label is a member of that pool in the dump.
    #[test]
    fn a_pool_label_names_its_slice() {
        // autorewritten
        let t = Tree::new("illumos-label");
        let label = crate::json::parse(
            r#"{"name": "rpool", "pool_guid": 4242, "vdev_tree": {"type": "disk", "id": 0, "guid": 2}}"#,
        );
        let vdev = crate::probe::zfs::pack::vdev(1 << 20, &label.unwrap());
        let mut img = mbr_disk();
        img[SLICE_1..][..vdev.len()].copy_from_slice(&vdev);
        t.file("/dev/rdsk/c3t0d0p0", img).file("/etc/mnttab", "");
        let v = dump(
            &t,
            FakeRunner::default().with("diskinfo -Hp", &diskinfo(&[MBR_DISK])),
        );
        assert_eq!(
            rows(&v, "storage zfs pools_from_labels", "name member_devices"),
            ["rpool [\"c3t0d0s1\"]"]
        );
    }

    /// What can't be read is said, in the order it is asked for, and the
    /// rest is dumped.  For a sector that only the ESP's image has to have,
    /// the disk has no warning of its own: the slice says it
    /// (`esp_image_error`), and the dump's warning of the partition
    /// (`bootarea::warn`) isn't among those looked at here.
    #[test]
    fn unreadable_files_and_disks_are_said() {
        // autorewritten
        let t = Tree::new("illumos-unreadable");
        // (A directory opens, and every read of it fails.)
        t.dir("/dev/rdsk/c2t0d0p0")
            .dir("/etc/vfstab")
            .file("/dev/rdsk/c3t0d0p0", mbr_disk());
        crate::bytes::fail_read(&t.p("/dev/rdsk/c3t0d0p0"), 3_000_000);
        let disks = [("c1t0d0", 4096), ("c2t0d0", 4096), MBR_DISK];
        let v = dump(
            &t,
            FakeRunner::default().with("diskinfo -Hp", &diskinfo(&disks)),
        );
        let said = warnings(&v, &["/etc/", "/dev/"]);
        let starts = [
            "/etc/mnttab can't be read: this dump doesn't say what is mounted, so make a new one",
            "/dev/rdsk/c1t0d0p0: can't read the disk",
            "/dev/rdsk/c2t0d0p0: can't be read at byte 0 (",
            "/etc/vfstab can't be read (",
        ];
        assert_eq!(said.len(), starts.len(), "{said:?}");
        for (w, start) in said.iter().zip(starts) {
            assert!(w.starts_with(start), "{w}");
        }
        assert_eq!(rows(&v, "storage disks", "name"), ["c2t0d0", "c3t0d0"]);
        let esp = text(&v, "storage disks 1 partitions 0 esp_image_error");
        assert!(esp.starts_with("reading stopped at "), "{esp}");
    }

    /// The mounts, but for the kernel's file systems and lofs, each with its
    /// device and, where df answers, its usage.
    #[test]
    fn mounts_in_the_dump() {
        // autorewritten
        let t = Tree::new("illumos-mounts");
        let left_out = [
            "proc", "mntfs", "devfs", "dev", "ctfs", "objfs", "sharefs", "fd", "bootfs", "lofs",
        ];
        let left_out = left_out.map(|fstype| format!("{fstype}\t/{fstype}\t{fstype}\tro\t0\n"));
        let kept = "rpool/home\t/home\tzfs\trw,dev=1\t0\n\
                    swap\t/tmp\ttmpfs\txattr\t0\n\
                    auto\t/net\tautofs\trw\t0\n\
                    nas:/x\t/nas\tnfs\trw\t0\n\
                    /dev/dsk/c3t0d0s1\t/slice\tpcfs\trw\t0\n";
        t.file("/etc/mnttab", left_out.concat() + kept);
        let df = format!("df -Pk {}", t.p("/home").display());
        let v = dump(
            &t,
            FakeRunner::default().with(
                &df,
                "Filesystem 1024-blocks Used Available Capacity Mounted on\n\
                 x 1000 400 500 45% /home\n",
            ),
        );
        assert_eq!(
            rows(
                &v,
                "storage mounts",
                "target source fstype options device used_bytes"
            ),
            [
                "/home rpool/home zfs rw,dev=1 null 409600",
                "/tmp swap tmpfs xattr null absent",
                "/net auto autofs rw null absent",
                "/nas nas:/x nfs rw null absent",
                "/slice /dev/dsk/c3t0d0s1 pcfs rw c3t0d0s1 absent",
            ]
        );
    }

    const ZFS_LIST: &str = "zfs list -H -p -t filesystem,volume -o name,type,used,available,referenced,mountpoint,canmount,mounted,encryption,encryptionroot,keyformat,keylocation,keystatus,origin,compression,recordsize,volsize,volblocksize,acltype,xattr,dnodesize,normalization,utf8only,casesensitivity,atime,relatime,copies";

    /// A dataset's name, mountpoint and `mounted`.
    type Dataset<'a> = (&'a str, &'a str, &'a str);

    /// The tools of a machine with one pool, rpool, of DATASETS: every
    /// rpool/ROOT/NAME is a boot environment, and rpool/ROOT/new the bootfs.
    fn with_rpool(datasets: &[Dataset<'_>]) -> FakeRunner {
        // autorewritten
        let list = datasets.iter().map(|(name, mountpoint, mounted)| {
            format!("{name}\tfilesystem\t1000\t2000\t96\t{mountpoint}\tnoauto\t{mounted}\toff\t-\tnone\tnone\t-\t-\ton\t131072\t-\t-\t-\ton\t-\tnone\toff\tsensitive\ton\t-\t1")
        });
        let bes = datasets.iter().filter(|(name, ..)| {
            name.strip_prefix("rpool/ROOT/")
                .is_some_and(|be| !be.contains('/'))
        });
        let uuids = bes.map(|(name, ..)| format!("{name}\torg.opensolaris.libbe:uuid\tu\tlocal"));
        FakeRunner::default()
            .with("zpool list -H -o name", "rpool\n")
            .with(
                "zpool get -H -p -o property,value,source all rpool",
                "size\t47781511168\t-\nbootfs\trpool/ROOT/new\tlocal\n",
            )
            .with(ZFS_LIST, &list.collect::<Vec<_>>().join("\n"))
            .with_zfs_props(&uuids.collect::<Vec<_>>().join("\n"))
    }

    /// The tools' answers and the files that the dump takes over.
    #[test]
    fn what_the_tools_say() {
        // autorewritten
        let t = Tree::new("illumos-tools");
        t.file("/etc/mnttab", "")
            .file("/etc/vfstab", "#device\n")
            .file("/etc/zfs/zpool.cache", "no cache");
        let runner = with_rpool(&[("rpool/home", "/home", "yes")])
            .with("hostname", " oi2610 \n")
            .with("prtconf -v", "x\n  name='efi-systab' type=int64\n")
            .with("beadm list -H", "new;u;NR;/;1;static;1\n")
            .with("bootadm list-menu", "0 * new\n")
            .with(
                "zfs get -H -p -t filesystem,volume -o name,value logicalreferenced",
                "rpool/home\t96\n",
            );
        let v = dump(&t, runner);
        for (path, value) in [
            ("host hostname", "oi2610"),
            ("firmware mode", "uefi"),
            ("boot loader name", "illumos"),
            ("boot loader firmware", "uefi"),
            ("boot loader evidence 0", "illumos' loader (installboot)"),
            ("boot boot_environments", "new;u;NR;/;1;static;1\n"),
            ("boot menu", "0 * new\n"),
            ("storage vfstab", "#device\n"),
            (
                "storage zfs tools datasets 0 space logical_referenced_bytes",
                "96",
            ),
        ] {
            assert_eq!(text(&v, path), value, "{path}");
        }
        // (It isn't one, and the dump says so.)
        assert_ne!(text(&v, "storage zfs zpool_cache error"), "absent");
    }

    /// The dump of a machine with MNTTAB and rpool's DATASETS.
    fn dump_rpool(mnttab: &str, datasets: &[Dataset<'_>]) -> Value {
        let t = Tree::new("illumos-rpool");
        t.file("/etc/mnttab", mnttab);
        dump(&t, with_rpool(datasets))
    }

    /// The backup's sources, by path: the datasets where they are mounted,
    /// each once, and the boot environment that isn't booted, which was
    /// mounted for a backup and is recorded as not mounted.
    #[test]
    fn backup_sources_by_path() {
        // autorewritten
        let v = dump_rpool(
            "rpool/ROOT/new\t/\tzfs\trw\t0\n\
             swap\t/var/run\ttmpfs\trw\t0\n\
             rpool/z\t/z\tzfs\trw\t0\n\
             rpool/home\t/home2\tzfs\trw\t0\n\
             rpool/under\t/home\tzfs\trw\t0\n\
             rpool/home\t/home\tzfs\trw\t0\n\
             rpool/under\t/home\tlofs\trw\t0\n\
             rpool/home@snap\t/home\tzfs\tro\t0\n\
             rpool/ROOT/old\t/var/run/bko-be/old\tzfs\tro\t0\n\
             rpool/under\t/var/run/bko-be/other\tzfs\tro\t0\n",
            &[
                ("rpool/ROOT/new", "/", "yes"),
                ("rpool/ROOT/old", "/", "yes"),
                ("rpool/ROOT/old/opt", "/opt", "-"),
                ("rpool/home", "/home", "yes"),
                ("rpool/under", "/home", "yes"),
                ("rpool/z", "/z", "yes"),
            ],
        );
        assert_eq!(
            rows(&v, "storage backup_sources", "path source from"),
            [
                "/ rpool/ROOT/new /",
                "/home rpool/home /home",
                "/var/run/bko-be/old rpool/ROOT/old null",
                "/var/run/bko-be/old/opt rpool/ROOT/old/opt null",
                "/z rpool/z /z",
            ]
        );
        assert_eq!(
            text(&v, "storage backup_sources 1 note"),
            "ZFS dataset rpool/home is also mounted at /home2: backed up here only, once"
        );
        assert_eq!(
            rows(&v, "storage zfs tools datasets", "name mounted"),
            [
                "rpool/ROOT/new yes",
                "rpool/ROOT/old no",
                "rpool/ROOT/old/opt null",
                "rpool/home yes",
                "rpool/under yes",
                "rpool/z yes",
            ]
        );
    }

    /// A boot environment that isn't booted and that someone mounted
    /// elsewhere: no source, neither its own nor a live one, and a warning.
    /// With nothing else to back up the dump has no list of sources at all.
    #[test]
    fn a_busy_boot_environment_is_no_source() {
        // autorewritten
        let mnttab = "rpool/ROOT/new\t/\tzfs\trw\t0\nrpool/ROOT/old\t/mnt\tzfs\trw\t0\n";
        let (new, old) = (
            ("rpool/ROOT/new", "/", "yes"),
            ("rpool/ROOT/old", "/", "yes"),
        );
        let v = dump_rpool(mnttab, &[new, old]);
        assert_eq!(
            rows(&v, "storage backup_sources", "path source"),
            ["/ rpool/ROOT/new"]
        );
        let busy = "ZFS boot environment old is mounted (rpool/ROOT/old at /mnt)";
        assert_eq!(warnings(&v, &[busy]).len(), 1);

        // (zfs doesn't list the root's dataset.)
        let v = dump_rpool(mnttab, &[old]);
        assert_eq!(text(&v, "storage backup_sources"), "absent");
        assert_eq!(
            rows(&v, "storage zfs tools datasets", "name mounted"),
            ["rpool/ROOT/old no"]
        );
    }

    /// No prtconf: the firmware is unknown, not bios, with a warning (load
    /// refuses it); the root pool mounted (mnttab) and no zpool: the zfs
    /// section says so.  A prtconf without efi-systab: bios, nothing said.
    #[test]
    fn missing_tools_are_said() {
        // autorewritten
        let t = Tree::new("illumos-notools");
        t.file("/etc/mnttab", "rpool/ROOT/omnios\t/\tzfs\tdev=4310002\t0\n");

        let runner = FakeRunner::default().without("prtconf").without("zpool");
        let v = dump(&t, runner);
        assert_eq!(text(&v, "firmware mode"), "unknown");
        assert_eq!(text(&v, "boot loader firmware"), "unknown");
        assert_eq!(
            warnings(&v, &["the firmware mode"]),
            [
                "the firmware mode (UEFI or BIOS) can't be told: prtconf isn't installed; the dump says unknown, and bko-holt load refuses it"
            ]
        );
        let e = text(&v, "storage zfs tools error");
        assert!(
            e.starts_with("ZFS file systems are mounted, but zpool isn't installed, "),
            "{e}"
        );
        assert_eq!(text(&v, "storage backup_sources"), "absent");
        assert_eq!(text(&v, "host hostname"), "null");

        let runner = FakeRunner::default()
            .with("prtconf -v", "System Configuration:  illumos  i86pc\n")
            .with("zpool list -H -o name", "");
        let v = dump(&t, runner);
        assert_eq!(text(&v, "firmware mode"), "bios");
        assert_eq!(text(&v, "boot loader firmware"), "bios");
        assert_eq!(text(&v, "storage zfs tools error"), "absent");
        for w in warnings(&v, &[""]) {
            assert!(!w.contains("firmware") && !w.contains("zpool"), "{w}");
        }
    }
}
