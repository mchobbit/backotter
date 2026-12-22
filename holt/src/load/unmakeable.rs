//! A disk whose partition table load can't make: the partition stage would
//! wipe every target, then stop at it.  The plan refuses the layout instead,
//! `dump` warns, and `--leave-out-disk` leaves the disk out
//! (`Layout::leave_out_disks`) where the system doesn't need it.
//!
//! On Linux an MBR with no partition: sfdisk writes the table but no boot
//! code, and without either there is no table to read back
//! (`parttable::read_table`).  The other systems' `write-table` writes the
//! boot code with it, and such a dump always has some.
//!
//! Everywhere a partition from sector 0, as the kernel shows for the MBR
//! `mkfs.vfat -I` puts in a FAT on the whole disk, and for an ISO image
//! written to a disk: sfdisk and `write-table` refuse it.

use super::codes::{Problem, ProblemCode};
use super::commands::Builder;
use super::layout::Layout;
use crate::json::Value;

fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str)
}

fn arr<'a>(v: &'a Value, path: &[&str]) -> &'a [Value] {
    v.at(path).and_then(Value::as_array).map_or(&[], |a| a)
}

/// Why load can't make the table of the disk D of V, if it can't.
pub(crate) fn why(v: &Value, d: &Value) -> Option<String> {
    let kind = d.at(&["partition_table", "type"]).and_then(Value::as_str)?;
    if crate::rawpart::unmapped_kind(d) {
        return None;
    }
    let parts = arr(d, &["partitions"]);
    let at_0 = |p: &&Value| {
        let n = |k: &str| p.get_u64_lenient(k);
        n("start_lba").or_else(|| n("start_bytes")) == Some(0)
    };
    if let Some(p) = parts.iter().find(at_0) {
        return Some(format!(
            "its partition {} starts at sector 0, over the table itself (a filesystem or an ISO image on the whole disk)",
            s(p, "name").unwrap_or_default()
        ));
    }
    (matches!(kind, "dos" | "mbr")
        && parts.is_empty()
        && crate::other::Family::of_layout(v).is_none())
    .then(|| {
        "its table in the dump is an MBR with no partition (a filesystem or RAID member on the whole disk, or a table that is damaged or wiped)".to_string()
    })
}

/// Where V's disk N, or a partition of it, was mounted or is by fstab.
fn mounted(l: &Layout, n: &str) -> Vec<String> {
    let one = [n.to_string()];
    let mut out: Vec<String> = Vec::new();
    for (list, dev, at) in [
        ("mounts", "device", "target"),
        ("backup_sources", "device", "path"),
        ("fstab", "resolves_to", "file"),
    ] {
        for e in l.arr(&["storage", list]) {
            let on = s(e, dev).is_some_and(|d| l.on_disks(d, &one, 0));
            if let Some(p) = s(e, at).filter(|p| on && p.starts_with('/')) {
                if !out.iter().any(|x| x == p) {
                    out.push(p.to_string());
                }
            }
        }
    }
    out
}

/// Why the system L was dumped from needs its disk N, if it does: it can't
/// be left out then.
fn needed(l: &Layout, n: &str) -> Option<String> {
    let one = [n.to_string()];
    let on = |d: &str| d != n && l.on_disks(d, &one, 0);
    for (list, what) in [("md_arrays", "the md array"), ("dm_devices", "the volume")] {
        let mut over = l.arr(&["storage", list]).iter();
        if let Some(x) = over.find_map(|x| s(x, "name").filter(|x| on(x))) {
            return Some(format!("{what} {x} is on it"));
        }
    }
    if let Some(vg) = l
        .arr(&["storage", "lvm", "volume_groups"])
        .iter()
        .find(|g| {
            let mut pvs = arr(g, &["physical_volumes"]).iter();
            pvs.any(|p| s(p, "device").is_some_and(|d| l.on_disks(d, &one, 0)))
        })
    {
        return Some(format!(
            "the volume group {} is on it",
            s(vg, "name").unwrap_or_default()
        ));
    }
    let disk = l.disk(n)?;
    let mut contents = std::iter::once(&disk.content).chain(disk.parts.iter().map(|p| &p.content));
    if contents.any(|c| s(c, "type") == Some("zfs_member")) {
        return Some("a ZFS pool's vdev is on it".to_string());
    }
    let mut logs = l.arr(&["storage", "xfs_external_logs"]).iter();
    if logs.any(|x| s(x, "log_device").is_some_and(|d| l.on_disks(d, &one, 0))) {
        return Some("another filesystem's log is on it".to_string());
    }
    let system = |p: &&String| {
        let top = |x: &str| **p == x || p.starts_with(&format!("{x}/"));
        matches!(p.as_str(), "/" | "/efi" | "/esp" | "/var" | "/nix" | "/gnu")
            || ["/boot", "/usr", "/etc"].into_iter().any(top)
    };
    if let Some(p) = mounted(l, n).iter().find(system) {
        return Some(format!("the system's {p} is on it"));
    }
    let boots = |d: &Value| {
        d.at(&["boot_code", "kind"])
            .and_then(Value::as_str)
            .is_some_and(|k| matches!(k, "grub2" | "grub-legacy" | "syslinux" | "lilo"))
    };
    let disks = l.arr(&["storage", "disks"]);
    let has = |d: &&Value| boots(d);
    let bios = l.v.at(&["firmware", "mode"]).and_then(Value::as_str) != Some("uefi");
    let ours = disks.iter().filter(has).any(|d| s(d, "name") == Some(n));
    (bios && ours && disks.iter().filter(has).count() == 1)
        .then(|| "the boot loader's first sector is on no other disk".to_string())
}

/// Whether --leave-out-disk may leave out the disk N of L, of a system that
/// is no tree of its own: only one load can't make, and the system doesn't
/// need.  The note that says what comes of it, or why not.
pub(crate) fn leave_out(l: &Layout, n: &str) -> Option<Result<String, String>> {
    let d = l.arr(&["storage", "disks"]);
    why(&l.v, d.iter().find(|d| s(d, "name") == Some(n))?)?;
    if let Some(w) = needed(l, n) {
        return Some(Err(w));
    }
    let at = mounted(l, n);
    let mut said = String::new();
    if !at.is_empty() {
        said += &format!(
            "; it was mounted at {0}, or is by fstab: what the backup has under {0} is restored into the filesystem above, which needs the room for it",
            at.join(", ")
        );
    }
    let swap = [("swaps", "device"), ("fstab", "resolves_to")]
        .into_iter()
        .any(|(k, dev)| {
            l.arr(&["storage", k]).iter().any(|e| {
                (k == "swaps" || s(e, "type") == Some("swap"))
                    && s(e, dev).is_some_and(|d| l.on_disks(d, &[n.to_string()], 0))
            })
        });
    if swap {
        said += "; it was swap";
    }
    Some(Ok(format!(
        "{said}; the restored fstab's lines for it stay, if it has any: take them out, or give them nofail, before booting without that disk"
    )))
}

/// `dump`'s warnings for the report V.
pub(crate) fn dump_warnings(v: &Value) -> Vec<String> {
    arr(v, &["storage", "disks"])
        .iter()
        .filter_map(|d| {
            let (n, why) = (s(d, "name")?, why(v, d)?);
            Some(format!(
                "{n}: {why}: bko-holt load can't make such a table again, and refuses this layout unless it is told to leave that disk out (--leave-out-disk {n}); if it holds anything wanted, move that to a filesystem on a partition, or on a disk with no table; then, or if it doesn't, dump again (--exclude-disk {n} leaves it out)"
            ))
        })
        .collect()
}

impl Builder<'_> {
    /// The plan's problem for each disk whose table load can't make.
    pub(crate) fn unmakeable_problems(&mut self) {
        for d in self.layout.arr(&["storage", "disks"]) {
            let (Some(n), Some(why)) = (s(d, "name"), why(&self.layout.v, d)) else {
                continue;
            };
            let own = super::steamos::of(&self.layout.v).is_some()
                || super::unbacked::own_tree(&self.layout.v).is_some();
            let way = match leave_out(self.layout, n) {
                // (`leave_out_disks` has its own rule there.)
                Some(Err(need)) if !own => format!(
                    "{need}, so it can't be left out: make that anew on a partition, or on a disk with no table, then dump and back up again"
                ),
                _ => {
                    let at = mounted(self.layout, n);
                    let but = if at.is_empty() {
                        String::new()
                    } else {
                        format!(
                            " (what the backup has under {} is then restored into the filesystem above)",
                            at.join(", ")
                        )
                    };
                    format!("give load --leave-out-disk {n} to restore without that disk{but}")
                }
            };
            self.coded(
                Problem::new(
                    ProblemCode::Unsupported,
                    format!(
                        "{n}: {why}: load can't make such a table, and the restore would stop there with the disks wiped; {way}"
                    ),
                )
                .with("disk", n),
            );
        }
    }
}
