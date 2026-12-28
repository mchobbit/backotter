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
    use super::*;

    #[test]
    fn parsers() {
        assert_eq!(
            parse_diskinfo("-\tc3t0d0\tVirtio\tBlock Device\t17179869184\tno\tno\n"),
            vec![(
                "c3t0d0".into(),
                17_179_869_184,
                "Virtio Block Device".into()
            )]
        );
        let m = parse_mnttab(
            "rpool/ROOT/omnios-r151058y\t/\tzfs\tdev=4310002\t0\n/devices\t/devices\tdevfs\tdev=8980000\t1793913084\n",
        );
        assert_eq!(
            m[0],
            (
                "rpool/ROOT/omnios-r151058y".into(),
                "/".into(),
                "zfs".into(),
                "dev=4310002".into()
            )
        );
        assert_eq!(slice_name("c3t0d0", 2), "c3t0d0s1");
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

    #[test]
    fn iostat_en_lists_disks_with_media() {
        assert_eq!(
            parse_iostat_en(IOSTAT_EN),
            vec![
                (
                    "c2t0d0".into(),
                    17_179_869_184,
                    "Virtio Block Device".into()
                ),
                (
                    "c3t0d0".into(),
                    1_000_204_886_016,
                    "INTEL SSDPE2KX010T8".into()
                )
            ]
        );
    }

    /// diskinfo failing (or timed out: `RealRunner` says None either way)
    /// twice: the disks are iostat -En's, with a warning; nothing from
    /// either: a warning that says so.  A diskinfo that answers: its disks,
    /// and no iostat.
    #[test]
    fn disks_without_diskinfo() {
        use crate::sys::FakeRunner;
        let names = |s: &Sys| {
            disks(s)
                .into_iter()
                .map(|d| (d.name, d.path, d.size))
                .collect::<Vec<_>>()
        };
        let s = Sys::new(
            "/",
            Box::new(FakeRunner::default().with("iostat -En", IOSTAT_EN)),
            true,
        );
        assert_eq!(
            names(&s),
            vec![
                ("c2t0d0".into(), "/dev/rdsk/c2t0d0p0".into(), 17_179_869_184),
                (
                    "c3t0d0".into(),
                    "/dev/rdsk/c3t0d0p0".into(),
                    1_000_204_886_016
                )
            ]
        );
        assert_eq!(
            s.warnings(),
            vec![
                "`diskinfo -Hp` failed or ran out of time twice: the disks are `iostat -En`'s"
                    .to_string()
            ]
        );
        let s = Sys::new("/", Box::new(FakeRunner::default()), true);
        assert!(names(&s).is_empty());
        assert!(
            s.warnings()[0].starts_with("no disk listing: "),
            "{:?}",
            s.warnings()
        );
        let s = Sys::new(
            "/",
            Box::new(
                FakeRunner::default()
                    .with(
                        "diskinfo -Hp",
                        "-\tc5t0d0\tVirtio\tBlock Device\t1048576\tno\tno\n",
                    )
                    .with("iostat -En", IOSTAT_EN),
            ),
            true,
        );
        assert_eq!(
            names(&s),
            vec![("c5t0d0".into(), "/dev/rdsk/c5t0d0p0".into(), 1_048_576)]
        );
        assert!(s.warnings().is_empty(), "{:?}", s.warnings());
    }

    /// `diskinfo -Hp`'s listings in turn (the last one over and over), and
    /// iostat's; devfsadm says nothing.  `asked` counts diskinfo's runs.
    struct Listings {
        diskinfo: Vec<String>,
        iostat: Option<String>,
        asked: std::rc::Rc<std::cell::Cell<usize>>,
    }

    impl crate::sys::Runner for Listings {
        fn run(&self, prog: &str, _: &[&str]) -> Option<String> {
            match prog {
                "diskinfo" => {
                    let n = self.asked.replace(self.asked.get() + 1);
                    self.diskinfo
                        .get(n)
                        .or_else(|| self.diskinfo.last())
                        .cloned()
                }
                "iostat" => self.iostat.clone(),
                _ => None,
            }
        }
    }

    /// The disks' names and sizes, the warnings, and diskinfo's runs, when
    /// diskinfo lists LISTS in turn (names and sizes), and iostat IOSTAT.
    fn listed(
        lists: &[&[(&str, u64)]],
        iostat: Option<String>,
    ) -> (Vec<(String, u64)>, Vec<String>, usize) {
        let asked = std::rc::Rc::default();
        let r = Listings {
            diskinfo: lists
                .iter()
                .map(|l| {
                    l.iter()
                        .map(|(n, s)| format!("-\t{n}\tVirtio\tBlock Device\t{s}\tno\tno\n"))
                        .collect()
                })
                .collect(),
            iostat,
            asked: std::rc::Rc::clone(&asked),
        };
        let s = Sys::new("/", Box::new(r), true);
        let d = disks(&s).into_iter().map(|d| (d.name, d.size)).collect();
        (d, s.warnings(), asked.get())
    }

    const GIB16: u64 = 17_179_869_184;

    /// A disk listed twice (oi2610, 2026-12-02) is one, its first line's
    /// place and size kept: diskinfo's lines and iostat's.
    #[test]
    fn a_disk_listed_twice_is_one() {
        let (b, a): ((&str, u64), (&str, u64)) = (("c2t0d0", GIB16), ("c1t0d0", 1_048_576));
        assert_eq!(
            listed(&[&[b, a, b]], None),
            (vec![(b.0.into(), b.1), (a.0.into(), a.1)], vec![], 2)
        );
        let (d, w, _) = listed(&[], Some(format!("{IOSTAT_EN}{IOSTAT_EN}")));
        assert_eq!(
            d,
            vec![
                ("c2t0d0".into(), GIB16),
                ("c3t0d0".into(), 1_000_204_886_016)
            ]
        );
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(w[0].ends_with("the disks are `iostat -En`'s"), "{w:?}");
    }

    /// Two sizes for one name: the first, with a warning.
    #[test]
    fn a_disk_listed_with_two_sizes_is_said() {
        assert_eq!(
            listed(&[&[("c2t0d0", GIB16), ("c2t0d0", 1_048_576)]], None),
            (
                vec![("c2t0d0".into(), GIB16)],
                vec![
                    "c2t0d0: listed twice, with 17179869184 and 1048576 bytes: taken to have 17179869184"
                        .into()
                ],
                2
            )
        );
    }

    /// diskinfo asked again: a listing that only repeats a disk is no
    /// longer one, and one that has a disk more is, though the one before
    /// had as many lines.
    #[test]
    fn a_repeat_is_no_disk_found() {
        let (a, b) = (("c2t0d0", GIB16), ("c3t0d0", GIB16));
        assert_eq!(
            listed(&[&[a], &[a, a], &[a, b]], None),
            (vec![(a.0.into(), a.1)], vec![], 2)
        );
        assert_eq!(
            listed(&[&[a, a], &[a, b]], None),
            (vec![(a.0.into(), a.1), (b.0.into(), b.1)], vec![], 3)
        );
    }

    /// No prtconf: the firmware is unknown, not bios, with a warning (load
    /// refuses it); the root pool mounted (mnttab) and no zpool: the zfs
    /// section says so.  A prtconf without efi-systab: bios, nothing said.
    #[test]
    fn missing_tools_are_said() {
        use crate::sys::FakeRunner;
        let t = crate::testutil::Tree::new("illumos-notools");
        t.file("/etc/mnttab", "rpool/ROOT/omnios\t/\tzfs\tdev=4310002\t0\n");
        let v = report(
            &Sys::new(
                t.root(),
                Box::new(FakeRunner::default().without("prtconf").without("zpool")),
                true,
            ),
            Family::Illumos,
            None,
            "x",
        );
        assert_eq!(
            (
                v.at(&["firmware", "mode"]).and_then(Value::as_str),
                v.at(&["boot", "loader", "firmware"])
                    .and_then(Value::as_str)
            ),
            (Some("unknown"), Some("unknown"))
        );
        let e = v
            .at(&["storage", "zfs", "tools", "error"])
            .and_then(Value::as_str)
            .unwrap();
        assert!(
            e.starts_with("ZFS file systems are mounted, but zpool isn't installed, "),
            "{e}"
        );
        let w = v.get("warnings").and_then(Value::as_array).unwrap();
        assert!(w.contains(&Value::from("the firmware mode (UEFI or BIOS) can't be told: prtconf isn't installed; the dump says unknown, and bko-holt load refuses it")), "{w:?}");
        let r = FakeRunner::default()
            .with("prtconf -v", "System Configuration:  illumos  i86pc\n")
            .with("zpool list -H -o name", "");
        let v = report(
            &Sys::new(t.root(), Box::new(r), true),
            Family::Illumos,
            None,
            "x",
        );
        assert_eq!(
            v.at(&["firmware", "mode"]).and_then(Value::as_str),
            Some("bios")
        );
        assert_eq!(v.at(&["storage", "zfs", "tools", "error"]), None);
        assert!(
            v.get("warnings")
                .and_then(Value::as_array)
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .all(|w| !w.contains("firmware") && !w.contains("zpool"))
        );
    }
}
