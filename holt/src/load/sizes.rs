//! A dump whose filesystem is bigger than the device it's on: its
//! superblock says more blocks than the partition, LV, md array or LUKS
//! mapping under it has.  No source system made that; the dump is
//! inconsistent (a device truncated since, a superblock misread, or a
//! filesystem grown past its partition), and load would run a mkfs that
//! can't fit (mke2fs ... 65536k on 28 MiB) or make something else than the
//! source had.  The kernel refuses such a filesystem too: ext4's "block
//! count exceeds size of device", XFS's "filesystem size mismatch", btrfs's
//! device `total_bytes` check, swapon's "swap area shorter than signature
//! indicates", md's "device too small".
//!
//! Each device's size is its own entry's (bytes; a partition's sectors are
//! the disk's logical sectors), and a filesystem is held to the device whose
//! entry holds it: inside LUKS, LVM or md that's the mapping's dm or md
//! device, smaller than the partition under it, and a zvol's its volsize.
//! Smaller than its device is normal and never said.  What the dump gives
//! no size for (UFS, ZFS, bcachefs, an LVM PV) isn't checked.

use super::codes::{Problem, ProblemCode};
use crate::json::Value;
use crate::report::human;

/// A dump's number in any spelling dump writes (a number, decimal text,
/// 0x-hex text): `Value::get_u64_lenient`, load's one rule.
fn u(v: &Value, k: &str) -> Option<u64> {
    v.get_u64_lenient(k)
}

/// What CONTENT needs of the device it's on, in bytes (None: more than 2^64,
/// which no device has), and what that is: None where the dump doesn't say.
fn needs(c: &Value) -> Option<(Option<u64>, String)> {
    let kind = c.get("type").and_then(Value::as_str).unwrap_or("");
    match kind {
        // A btrfs's own total_bytes is every device's: the device's
        // (dev_item's) is this one's.
        "btrfs" => {
            let one = u(c, "num_devices").is_none_or(|n| n <= 1);
            let b = c
                .at(&["device"])
                .and_then(|d| u(d, "total_bytes"))
                .or_else(|| u(c, "total_bytes").filter(|_| one))?;
            Some((Some(b), "btrfs (its device item's total_bytes)".into()))
        }
        // The payload's offset, and its end where its size is fixed; a
        // dynamic one needs at least a sector past the offset.
        "crypto_LUKS" => {
            let seg = c.at(&["segments", "0"]);
            let off = seg
                .and_then(|s| u(s, "offset"))
                .or_else(|| u(c, "data_offset_bytes"))?;
            match seg.and_then(|s| u(s, "size")) {
                Some(n) => Some((
                    off.checked_add(n),
                    format!("LUKS container (payload {} at {})", human(n), human(off)),
                )),
                None => Some((
                    off.checked_add(512),
                    format!("LUKS container (payload at {})", human(off)),
                )),
            }
        }
        // md's v1 superblock: the data area (kernel super_1_load refuses a
        // device smaller); 0.90's: the size each member gives the array.
        "linux_raid_member" => match (u(c, "data_offset_bytes"), u(c, "data_size_bytes")) {
            (Some(off), Some(n)) if n > 0 => Some((
                off.checked_add(n),
                format!("md member (data {} at {})", human(n), human(off)),
            )),
            _ => u(c, "component_size_bytes")
                .filter(|&n| n > 0)
                .map(|n| (Some(n), "md member (component size)".into())),
        },
        // v0 swap has no last_page: its header is a bitmap.
        "swap" if c.get("version").and_then(Value::as_str) == Some("0") => None,
        // An ISO 9660 volume (a hybrid image) may start in one partition
        // and run past it; load doesn't make one.
        "iso9660" => None,
        "" => None,
        // Its blocks too, whatever its size: mkfs is given them.
        k => {
            let by_blocks = u(c, "blocks").zip(u(c, "block_size"));
            let need = match by_blocks.map(|(b, bs)| b.checked_mul(bs)) {
                Some(None) => None,
                b => Some(u(c, "size_bytes").or(b.flatten())?),
            };
            Some((need, k.to_string()))
        }
    }
}

/// The device's name as the plan gives it: a dm device with its mapping's.
fn named(d: &Value) -> String {
    let name = d.get("name").and_then(Value::as_str).unwrap_or("?");
    match d.at(&["dm", "dm_name"]).and_then(Value::as_str) {
        Some(m) if m != name => format!("{name} ({m})"),
        _ => name.to_string(),
    }
}

/// The other sizes mkfs.xfs is given for the XFS C on DEV, each a count of
/// blocks: one past 2^64 bytes is no XFS's (its size is `needs`'), nor is an
/// allocation group bigger than the filesystem, an internal log bigger than
/// an allocation group, or a stripe width that isn't stripe units (the
/// kernel mounts none of these, and mkfs.xfs makes none).
fn xfs_counts(dev: &str, c: &Value) -> Option<String> {
    if c.get("type").and_then(Value::as_str) != Some("xfs") {
        return None;
    }
    // mkfs_xfs's block size where the dump gives none.
    let bs = u(c, "block_size").unwrap_or(4096);
    let n = |k: &str| u(c, k).filter(|&n| n > 0);
    let log = n("log_blocks").filter(|_| c.get("log_internal").and_then(Value::as_bool) != Some(false));
    let past = ["ag_blocks", "log_blocks", "stripe_unit", "stripe_width"]
        .into_iter()
        .find_map(|k| Some((k, n(k).filter(|n| n.checked_mul(bs).is_none())?)))
        .map(|(k, n)| format!("{k} {n}, past 2^64 bytes in its blocks of {bs} bytes"));
    let more = |k: &str, a: Option<u64>, than: &str, b: Option<u64>| {
        let (a, b) = a.zip(b).filter(|(a, b)| a > b)?;
        Some(format!("{k} {a}, more than its {than} {b}"))
    };
    let stripes = || {
        let (su, sw) = n("stripe_unit").zip(u(c, "stripe_width"))?;
        (sw == 0 || sw % su != 0)
            .then(|| format!("stripe_width {sw}, which isn't a multiple of its stripe_unit {su}"))
    };
    let what = past
        .or_else(|| more("ag_blocks", n("ag_blocks"), "blocks", n("blocks")))
        .or_else(|| more("log_blocks", log, "ag_blocks", n("ag_blocks")))
        .or_else(stripes)?;
    Some(format!(
        "{dev}: the dump's xfs has {what}: the dump is damaged, or the superblock was, and load won't make what can't be; check the source and dump it again"
    ))
}

fn check(out: &mut Vec<Problem>, dev: &str, size: Option<u64>, c: Option<&Value>) {
    let Some(c) = c.filter(|c| !c.is_null()) else {
        return;
    };
    let mut say = |text| out.push(Problem::new(ProblemCode::LayoutInconsistent, text).with("dev", dev));
    if let Some(text) = xfs_counts(dev, c) {
        say(text);
    }
    let Some((need, what)) = needs(c) else { return };
    let Some(need) = need else {
        say(format!(
            "{dev}: the dump's {what} is past 2^64 bytes, which no device holds: the dump is damaged, or the superblock was, and load won't make what can't be; check the source and dump it again"
        ));
        return;
    };
    let Some(size) = size.filter(|&s| s > 0) else {
        return;
    };
    if need > size {
        let text = format!(
            "{dev}: the dump's {what} is {} ({need} bytes), bigger than {dev} itself, {} ({size} bytes): the dump is inconsistent (a device truncated since, a superblock misread, or a filesystem grown past its partition), and load won't make what can't fit; check the source and dump it again",
            human(need),
            human(size)
        );
        say(text);
    }
}

/// Volume group VG's sizes, which are extents or sectors in the dump: why
/// they can't be, where one is past 2^64 bytes, or unknown where load needs
/// it (`dump` leaves out one that doesn't fit: probe/lvm.rs `vg_summary`).
/// `thin_of` asks it before it adds any of them up.
pub(crate) fn vg_impossible(vg: &Value) -> Option<String> {
    let list = |v: &Value, k: &str| -> Vec<Value> {
        v.get(k).and_then(Value::as_array).cloned().unwrap_or_default()
    };
    let named = |v: &Value| {
        let n = v.get("name").and_then(Value::as_str);
        n.unwrap_or("?").to_string()
    };
    let name = named(vg);
    let lvs = list(vg, "logical_volumes");
    let ext = u(vg, "extent_size_bytes");
    let past = |what: String| {
        Some(format!(
            "{what} past 2^64 bytes, which no disk has: the dump is damaged, or the group's metadata was"
        ))
    };
    // The sum of extent counts, in bytes.
    let bytes = |counts: &[u64]| {
        counts
            .iter()
            .try_fold(0u64, |n, &c| n.checked_add(c))
            .and_then(|n| n.checked_mul(ext.unwrap_or(0)))
    };
    let mut linear = Vec::new();
    for lv in &lvs {
        let segs = list(lv, "segments");
        let ln = named(lv);
        let counts: Vec<u64> = segs.iter().filter_map(|g| u(g, "extent_count")).collect();
        if bytes(&counts).is_none() {
            return past(format!("the extent_count of {name}/{ln}'s segments is"));
        }
        for g in &segs {
            let kind = g.get("type").and_then(Value::as_str);
            if ext.is_none() && matches!(kind, Some("thin-pool" | "thin")) {
                return Some(format!(
                    "the dump doesn't give its extent size (extent_size_bytes), so the size of {name}/{ln} isn't known"
                ));
            }
            for k in ["stripe_size", "chunk_size"] {
                if let Some(n) = u(g, k).filter(|n| n.checked_mul(512).is_none()) {
                    return past(format!("the {k} of {name}/{ln}, {n} sectors, is"));
                }
            }
            // Where the segment starts in the LV, and on each PV.
            let n = u(g, "extent_count").unwrap_or(0);
            let on = list(g, "stripes");
            let starts = on.iter().filter_map(Value::as_u64).map(|s| ("stripes", s));
            for (k, s) in starts.chain(u(g, "start_extent").map(|s| ("start_extent", s))) {
                if bytes(&[s, n]).is_none() {
                    return past(format!("the {k} of {name}/{ln}, extent {s}, is"));
                }
            }
            if kind == Some("striped") {
                linear.extend(u(g, "extent_count"));
            }
        }
    }
    if bytes(&linear).is_none() {
        return past("its logical volumes' extent_count together is".into());
    }
    let pvs = list(vg, "physical_volumes");
    let counts: Vec<u64> = pvs.iter().filter_map(|p| u(p, "pe_count")).collect();
    if bytes(&counts).is_none() {
        return past("its physical volumes' pe_count together is".into());
    }
    None
}

/// The partitions of LAYOUT that end past the target disk they're for
/// (PAIRS: source disk and its target's path and bytes): sfdisk refuses such
/// a table, after the disk was wiped.  One the dump has past its own disk's
/// end (a disk image cut short, a disk that shows less than it did) can
/// still be made on a target that holds it.  A target smaller than its
/// source is refused, or fitted, elsewhere; the other systems' tables are
/// written as they were (write-table).
pub(crate) fn past_target(layout: &super::layout::Layout, pairs: &[(String, String, u64)]) -> Vec<Problem> {
    let mut out = Vec::new();
    if crate::other::Family::of_layout(&layout.v).is_some() {
        return out;
    }
    for (src, path, bytes) in pairs {
        let Some(d) = layout.disk(src).filter(|d| d.size_bytes <= *bytes) else {
            continue;
        };
        let here = bytes / d.sector_size;
        // from_json has seen that no end is past a u64.
        for p in d.parts.iter().filter(|p| p.start_lba.saturating_add(p.sectors) > here) {
            let what = if p.name.is_empty() { format!("number {}", p.number) } else { p.name.clone() };
            out.push(
                Problem::new(
                    ProblemCode::LayoutInconsistent,
                    format!(
                        "{src} -> {path}: the dump's partition {what} has {} sectors from sector {}, which end past the end of the disk ({} sectors of {} bytes on the source, {here} here): the dump is damaged, or that disk's table was, and sfdisk makes no such partition; a target that holds it takes it",
                        p.sectors, p.start_lba, d.size_bytes / d.sector_size, d.sector_size
                    ),
                )
                .with("dev", &p.name),
            );
        }
    }
    out
}

/// The highest subvolume ID load works with.  btrfs counts them up from 256,
/// so no filesystem comes near it.
pub(crate) const SUBVOL_ID_MAX: u64 = u64::MAX / 2;

/// Every device of the dump holding a filesystem (or swap, a LUKS container
/// or an md member) bigger than itself, and every btrfs subvolume with an ID
/// none has.
pub fn problems(v: &Value) -> Vec<Problem> {
    let mut out = Vec::new();
    let list = |v: &'_ Value, k: &str| -> Vec<Value> {
        v.get(k).and_then(Value::as_array).cloned().unwrap_or_default()
    };
    for fs in v.get("storage").map(|st| list(st, "btrfs")).unwrap_or_default() {
        let uuid = fs.get("uuid").and_then(Value::as_str).unwrap_or("?");
        for sv in list(&fs, "subvolumes") {
            let Some(id) = u(&sv, "id").filter(|&id| id > SUBVOL_ID_MAX) else {
                continue;
            };
            let path = sv.get("path").and_then(Value::as_str).unwrap_or("?");
            out.push(
                Problem::new(
                    ProblemCode::LayoutInconsistent,
                    format!("btrfs {uuid}: the dump gives its subvolume {path} the id {id}, which no btrfs has: the dump is damaged; check the source and dump it again"),
                )
                .with("dev", uuid),
            );
        }
    }
    for sect in ["disks", "md_arrays", "dm_devices", "softraid_volumes"] {
        for d in v
            .at(&["storage", sect])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if d.get("kind").and_then(Value::as_str) == Some("ram") {
                continue;
            }
            let sector = u(d, "logical_sector_size").unwrap_or(512).max(512);
            let name = named(d);
            check(&mut out, &name, u(d, "size_bytes"), d.get("content"));
            // A GELI provider (FreeBSD's): its content against its provsize.
            let geli = |out: &mut Vec<Problem>, p: &Value| {
                if let Some(g) = p.get("geli").filter(|g| !g.is_null()) {
                    let prov = g.get("provider").and_then(Value::as_str).map_or_else(
                        || {
                            format!(
                                "{}.eli",
                                p.get("name").and_then(Value::as_str).unwrap_or("?")
                            )
                        },
                        str::to_string,
                    );
                    check(out, &prov, u(g, "provsize"), g.get("content"));
                }
            };
            geli(&mut out, d);
            for k in ["partitions", "label_partitions"] {
                for p in d.get(k).and_then(Value::as_array).into_iter().flatten() {
                    let size = u(p, "size_bytes")
                        .or_else(|| u(p, "sectors").map(|n| n.saturating_mul(sector)));
                    check(
                        &mut out,
                        p.get("name").and_then(Value::as_str).unwrap_or("?"),
                        size,
                        p.get("content"),
                    );
                    geli(&mut out, p);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;

    const M: u64 = 1 << 20;

    /// A dump with one 32 MiB disk vda whose partition vda1 is PART bytes
    /// and holds CONTENT, and DM (`dm_devices` entries).
    fn dump(part: u64, content: &str, dm: &str) -> Value {
        parse(&format!(
            r#"{{"storage": {{"disks": [{{"name": "vda", "kind": "disk", "size_bytes": {}, "logical_sector_size": 512, "content": null,
                "partitions": [{{"name": "vda1", "number": 1, "start_lba": 2048, "sectors": {}, "size_bytes": {part}, "content": {content}}}]}}],
              "md_arrays": [], "dm_devices": [{dm}]}}}}"#,
            32 * M,
            part / 512
        ))
        .unwrap()
    }

    fn ext4(blocks: u64) -> String {
        format!(
            r#"{{"type": "ext4", "block_size": 4096, "blocks": {blocks}, "size_bytes": {}}}"#,
            blocks * 4096
        )
    }

    /// The motivating dump: a full 64 MiB ext4 on a 28 MiB vda2.
    #[test]
    fn an_ext4_bigger_than_its_partition() {
        let p = problems(&dump(28 * M, &ext4(16384), ""));
        assert_eq!(p.len(), 1, "{p:?}");
        assert_eq!(
            (p[0].code, p[0].str_field("dev")),
            (ProblemCode::LayoutInconsistent, Some("vda1"))
        );
        assert!(p[0].starts_with("vda1: the dump's ext4 is 64 MiB (67108864 bytes), bigger than vda1 itself, 28 MiB (29360128 bytes): the dump is inconsistent"), "{}", p[0]);
        // Exactly the partition, and a little smaller: nothing to say.
        assert!(problems(&dump(28 * M, &ext4(7168), "")).is_empty());
        assert!(problems(&dump(28 * M, &ext4(7163), "")).is_empty());
        // One block over is over.
        assert_eq!(problems(&dump(28 * M, &ext4(7169), "")).len(), 1);
        // blocks and block_size alone are enough.
        assert_eq!(
            problems(&dump(
                28 * M,
                r#"{"type": "ext2", "block_size": 1024, "blocks": 30000}"#,
                ""
            ))
            .len(),
            1
        );
    }

    /// Bytes, not sectors: a partition with sectors only is the disk's
    /// logical sectors, 4 KiB on a 4Kn disk.
    #[test]
    fn a_partitions_sectors_are_the_disks_logical_sectors() {
        let v = |ss: u64, sectors: u64| {
            parse(&format!(
                r#"{{"storage": {{"disks": [{{"name": "nvme0n1", "size_bytes": {}, "logical_sector_size": {ss}, "content": null,
                    "partitions": [{{"name": "nvme0n1p1", "sectors": {sectors}, "content": {}}}]}}]}}}}"#,
                64 * M,
                ext4(4096)
            ))
            .unwrap()
        };
        // 4096 4 KiB sectors are 16 MiB: the 16 MiB ext4 fits.
        assert!(problems(&v(4096, 4096)).is_empty());
        // 4096 512-byte sectors are 2 MiB: it doesn't.
        assert_eq!(problems(&v(512, 4096)).len(), 1);
    }

    /// Every sized kind, each bigger than its 28 MiB partition.
    #[test]
    fn every_kind_with_a_size() {
        let big = 30 * M;
        for (c, what) in [
            (
                format!(
                    r#"{{"type": "xfs", "block_size": 4096, "blocks": {}, "size_bytes": {big}}}"#,
                    big / 4096
                ),
                "xfs is 30 MiB",
            ),
            (
                format!(
                    r#"{{"type": "f2fs", "block_size": 4096, "blocks": {}, "size_bytes": {big}}}"#,
                    big / 4096
                ),
                "f2fs is 30 MiB",
            ),
            (
                format!(
                    r#"{{"type": "vfat", "total_sectors": {}, "size_bytes": {big}}}"#,
                    big / 512
                ),
                "vfat is 30 MiB",
            ),
            (
                format!(
                    r#"{{"type": "swap", "version": "1", "page_size": 4096, "last_page": {}, "size_bytes": {big}}}"#,
                    big / 4096 - 1
                ),
                "swap is 30 MiB",
            ),
            (
                format!(r#"{{"type": "jfs", "size_bytes": {big}}}"#),
                "jfs is 30 MiB",
            ),
            (
                format!(r#"{{"type": "nilfs2", "size_bytes": {big}}}"#),
                "nilfs2 is 30 MiB",
            ),
            (
                format!(r#"{{"type": "ntfs", "size_bytes": {big}}}"#),
                "ntfs is 30 MiB",
            ),
            (
                format!(r#"{{"type": "exfat", "size_bytes": {big}}}"#),
                "exfat is 30 MiB",
            ),
            (
                format!(
                    r#"{{"type": "btrfs", "total_bytes": {big}, "num_devices": 1, "device": {{"devid": 1, "total_bytes": {big}}}}}"#
                ),
                "btrfs (its device item's total_bytes) is 30 MiB",
            ),
            (
                format!(
                    r#"{{"type": "crypto_LUKS", "segments": [{{"offset": "{big}", "size": "dynamic"}}]}}"#
                ),
                "LUKS container (payload at 30 MiB) is 30 MiB",
            ),
            (
                format!(
                    r#"{{"type": "crypto_LUKS", "segments": [{{"offset": "16777216", "size": "{}"}}]}}"#,
                    14 * M
                ),
                "LUKS container (payload 14 MiB at 16 MiB) is 30 MiB",
            ),
            (
                format!(
                    r#"{{"type": "linux_raid_member", "metadata": "1.2", "data_offset_bytes": {}, "data_size_bytes": {}}}"#,
                    2 * M,
                    28 * M
                ),
                "md member (data 28 MiB at 2 MiB) is 30 MiB",
            ),
            (
                format!(
                    r#"{{"type": "linux_raid_member", "metadata": "0.90", "component_size_bytes": {big}}}"#
                ),
                "md member (component size) is 30 MiB",
            ),
        ] {
            let p = problems(&dump(28 * M, &c, ""));
            assert_eq!(p.len(), 1, "{c}: {p:?}");
            assert!(
                p[0].starts_with(&format!("vda1: the dump's {what} ")),
                "{c}: {}",
                p[0]
            );
            // The same on a partition big enough for it is fine.
            assert!(problems(&dump(31 * M, &c, "")).is_empty(), "{c}");
        }
    }

    /// One device of a two-device btrfs: the filesystem's `total_bytes` is
    /// both, its device item's this one.
    #[test]
    fn a_btrfs_of_two_devices_is_held_to_its_own_device_item() {
        let c = format!(
            r#"{{"type": "btrfs", "total_bytes": {}, "num_devices": 2, "device": {{"devid": 1, "total_bytes": {}}}}}"#,
            56 * M,
            28 * M
        );
        assert!(problems(&dump(28 * M, &c, "")).is_empty());
        // Without a device item, the total says nothing about one device.
        let c = format!(
            r#"{{"type": "btrfs", "total_bytes": {}, "num_devices": 2}}"#,
            56 * M
        );
        assert!(problems(&dump(28 * M, &c, "")).is_empty());
    }

    /// Inside LUKS or LVM the filesystem is held to the mapping, smaller
    /// than the partition: one that fits the partition but not the mapping
    /// is over, and the partition's own content (LUKS) is fine.
    #[test]
    fn a_filesystem_on_a_mapping_is_held_to_the_mapping() {
        let luks =
            r#"{"type": "crypto_LUKS", "segments": [{"offset": "16777216", "size": "dynamic"}]}"#;
        let dm = |fs: &str| {
            format!(
                r#"{{"name": "dm-0", "kind": "dm", "size_bytes": {}, "slaves": ["vda1"], "content": {fs}, "dm": {{"dm_name": "cryptroot", "target": "crypt"}}}}"#,
                12 * M
            )
        };
        assert!(problems(&dump(28 * M, luks, &dm(&ext4(3072)))).is_empty());
        let p = problems(&dump(28 * M, luks, &dm(&ext4(4096))));
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(p[0].starts_with("dm-0 (cryptroot): the dump's ext4 is 16 MiB (16777216 bytes), bigger than dm-0 (cryptroot) itself, 12 MiB"), "{}", p[0]);
        // An LV: the same.
        let lv = format!(
            r#"{{"name": "dm-1", "kind": "dm", "size_bytes": {}, "slaves": ["vda1"], "content": {}, "dm": {{"dm_name": "vg0-root", "target": "linear"}}}}"#,
            8 * M,
            ext4(4096)
        );
        let pv = r#"{"type": "LVM2_member", "device_size": 29360128}"#;
        let p = problems(&dump(28 * M, pv, &lv));
        assert_eq!(p.len(), 1, "{p:?}");
        assert!(
            p[0].starts_with("dm-1 (vg0-root): the dump's ext4 is 16 MiB"),
            "{}",
            p[0]
        );
    }

    /// md arrays and zvols are held to their own size; a GELI provider's
    /// content to its provsize.
    #[test]
    fn md_zvol_and_geli() {
        let v = parse(&format!(
            r#"{{"storage": {{
                "disks": [{{"name": "zd0", "size_bytes": {}, "links": ["/dev/zvol/rpool/swap"], "content": {{"type": "swap", "version": "1", "size_bytes": {}}}, "partitions": []}},
                          {{"name": "vtbd0", "size_bytes": {}, "logical_sector_size": 512, "content": null, "partitions": [
                             {{"name": "vtbd0p2", "size_bytes": {}, "content": null, "geli": {{"provider": "vtbd0p2.eli", "provsize": {}, "content": {}}}}}]}}],
                "md_arrays": [{{"name": "md0", "kind": "md", "size_bytes": {}, "content": {}, "partitions": []}}]}}}}"#,
            8 * M,
            9 * M,
            64 * M,
            16 * M,
            16 * M - 512,
            ext4(4096),
            10 * M,
            ext4(2560)
        ))
        .unwrap();
        let p = problems(&v);
        assert_eq!(p.len(), 2, "{p:?}");
        assert!(
            p[0].starts_with("zd0: the dump's swap is 9 MiB"),
            "{}",
            p[0]
        );
        assert!(p[1].starts_with("vtbd0p2.eli: the dump's ext4 is 16 MiB (16777216 bytes), bigger than vtbd0p2.eli itself, 16 MiB (16776704 bytes)"), "{}", p[1]);
    }

    /// What the dump gives no size for, and what isn't load's, isn't
    /// checked; nor is a device of unknown size.
    #[test]
    fn what_isnt_checked() {
        for c in [
            r#"{"type": "ufs"}"#,
            r#"{"type": "zfs_member"}"#,
            r#"{"type": "bcachefs"}"#,
            r#"{"type": "LVM2_member", "device_size": 999999999999}"#,
            r#"{"type": "swap", "version": "0", "size_bytes": 999999999999}"#,
            r#"{"type": "iso9660", "size_bytes": 999999999999}"#,
            r#"{"type": "linux_raid_member", "metadata": "1.2", "data_offset_bytes": 1048576, "data_size_bytes": 0}"#,
            "null",
        ] {
            assert!(problems(&dump(28 * M, c, "")).is_empty(), "{c}");
        }
        let v = parse(&format!(
            r#"{{"storage": {{"disks": [{{"name": "sr0", "size_bytes": 0, "content": {}}}]}}}}"#,
            ext4(4096)
        ))
        .unwrap();
        assert!(problems(&v).is_empty());
        let v = parse(&format!(r#"{{"storage": {{"disks": [{{"name": "ram0", "kind": "ram", "size_bytes": 4096, "content": {}}}]}}}}"#, ext4(4096))).unwrap();
        assert!(problems(&v).is_empty());
    }

    /// ext-audit 011: a crafted dump whose sizes add or multiply past
    /// 2^64 bytes (a LUKS2 segment's offset and size, an md member's data
    /// offset and size, blocks times block size, a partition's sectors)
    /// is reported as that, not wrapped round to a small one (nor a panic in
    /// a debug build).
    #[test]
    fn sizes_past_u64_are_too_big() {
        let max = u64::MAX;
        for c in [
            format!(
                r#"{{"type": "crypto_LUKS", "segments": [{{"offset": "16777216", "size": "{max}"}}]}}"#
            ),
            format!(r#"{{"type": "crypto_LUKS", "data_offset_bytes": {max}}}"#),
            format!(
                r#"{{"type": "linux_raid_member", "metadata": "1.2", "data_offset_bytes": 1048576, "data_size_bytes": {max}}}"#
            ),
            format!(
                r#"{{"type": "ext4", "block_size": 4096, "blocks": {}}}"#,
                max / 2
            ),
        ] {
            let p = problems(&dump(28 * M, &c, ""));
            assert_eq!(p.len(), 1, "{c}: {p:?}");
            assert_eq!(p[0].code, ProblemCode::LayoutInconsistent, "{c}");
            assert!(
                p[0].contains(" is past 2^64 bytes, which no device holds"),
                "{}",
                p[0]
            );
        }
        // A partition of more sectors than bytes there are: the largest
        // size, so what it holds fits.
        let v = parse(&format!(
            r#"{{"storage": {{"disks": [{{"name": "vda", "size_bytes": {}, "logical_sector_size": 4096, "content": null,
                "partitions": [{{"name": "vda1", "sectors": {}, "content": {}}}]}}]}}}}"#,
            32 * M,
            max / 2,
            ext4(4096)
        ))
        .unwrap();
        assert!(problems(&v).is_empty());
    }

    /// A size past 2^64 bytes, by any of the numbers mkfs is given, is said
    /// so, never as a figure (og2 c24ec14ded045932): whatever `size_bytes`
    /// says beside it, and where the device's own size isn't known.
    #[test]
    fn a_size_past_u64_is_no_figure() {
        let m = u64::MAX;
        let xfs = |k: &str, n: u64| {
            format!(r#"{{"type": "xfs", "block_size": 4096, "blocks": 4096, "ag_blocks": 1024, "log_blocks": 100, "size_bytes": 16777216, "{k}": {n}}}"#)
                .replacen(&format!("\"{k}\": {}, ", if k == "blocks" { 4096 } else if k == "ag_blocks" { 1024 } else { 100 }), "", 1)
        };
        assert!(problems(&dump(28 * M, &xfs("stripe_unit", 16), "")).is_empty());
        for part in [28 * M, 0] {
            for (c, what) in [
                (xfs("blocks", m >> 1), "vda1: the dump's xfs is past 2^64 bytes"),
                (xfs("ag_blocks", m), "vda1: the dump's xfs has ag_blocks 18446744073709551615, past 2^64 bytes"),
                (xfs("log_blocks", 1 << 52), "vda1: the dump's xfs has log_blocks 4503599627370496, past 2^64 bytes"),
                (xfs("stripe_unit", m), "vda1: the dump's xfs has stripe_unit"),
                (xfs("stripe_width", m), "vda1: the dump's xfs has stripe_width"),
                (format!(r#"{{"type": "ext4", "block_size": 4096, "blocks": {m}}}"#), "vda1: the dump's ext4 is past 2^64 bytes"),
                (
                    format!(r#"{{"type": "linux_raid_member", "data_offset_bytes": {m}, "data_size_bytes": 512}}"#),
                    "vda1: the dump's md member",
                ),
            ] {
                let p = problems(&dump(part, &c, ""));
                assert_eq!(p.len(), 1, "{c}: {p:?}");
                assert!(p[0].starts_with(what) && p[0].contains("past 2^64 bytes"), "{}", p[0]);
            }
        }
        // What no XFS is, though every figure fits.
        for (c, what) in [
            (xfs("ag_blocks", 4097), "ag_blocks 4097, more than its blocks 4096"),
            (xfs("log_blocks", 1025), "log_blocks 1025, more than its ag_blocks 1024"),
            (xfs("stripe_unit", 16).replacen("\"stripe_unit\"", "\"stripe_width\": 24, \"stripe_unit\"", 1), "stripe_width 24, which isn't a multiple of its stripe_unit 16"),
        ] {
            let p = problems(&dump(28 * M, &c, ""));
            assert_eq!(p.len(), 1, "{c}: {p:?}");
            assert!(p[0].starts_with(&format!("vda1: the dump's xfs has {what}: ")), "{}", p[0]);
        }
        // An external log's size has nothing to do with the AGs'; one AG, a
        // stripe of units.
        for c in [
            xfs("log_blocks", 1025).replacen("\"log_blocks\"", "\"log_internal\": false, \"log_blocks\"", 1),
            xfs("ag_blocks", 4096),
            xfs("stripe_unit", 16).replacen("\"stripe_unit\"", "\"stripe_width\": 48, \"stripe_unit\"", 1),
        ] {
            assert!(problems(&dump(28 * M, &c, "")).is_empty(), "{c}");
        }
        // A subvolume ID no btrfs has.
        let v = |id: u64| {
            parse(&format!(r#"{{"storage": {{"btrfs": [{{"uuid": "u", "subvolumes": [{{"path": "home", "id": {id}}}]}}]}}}}"#)).unwrap()
        };
        assert!(problems(&v(1 << 48)).is_empty());
        assert!(problems(&v(m))[0].starts_with("btrfs u: the dump gives its subvolume home the id 18446744073709551615"));
    }

    /// A partition that ends past its disk is refused where the target is
    /// no bigger than that, and made where it is; the big disks are as fine.
    #[test]
    fn a_partition_past_the_target() {
        let of = |disk: u64, ss: u64, start: u64, sectors: u64, target: u64| {
            let l = crate::load::layout::Layout::from_json(
                parse(&format!(
                    r#"{{"format": "bko-holt", "schema": 1, "os": {{"id": "debian", "version_id": "13"}},
                        "storage": {{"disks": [{{"name": "sda", "size_bytes": {disk}, "logical_sector_size": {ss}, "partition_table": {{"type": "gpt"}},
                          "partitions": [{{"name": "sda1", "number": 1, "start_lba": {start}, "sectors": {sectors}, "type": "x"}}]}}]}}}}"#
                ))
                .unwrap(),
            )
            .unwrap();
            past_target(&l, &[("sda".into(), "/dev/sdq".into(), target)])
        };
        for (disk, ss) in [(32 * M, 512), (16 << 40, 512), (16 << 40, 4096), (1 << 50, 512), (1 << 50, 4096)] {
            let all = disk / ss - 2048;
            assert!(of(disk, ss, 2048, all, disk).is_empty(), "{disk} {ss}");
            let p = of(disk, ss, 2048, all + 1, disk);
            assert_eq!(p.len(), 1, "{disk} {ss}");
            assert_eq!(p[0].str_field("dev"), Some("sda1"));
            assert!(
                p[0].starts_with(&format!("sda -> /dev/sdq: the dump's partition sda1 has {} sectors from sector 2048, which end past the end of the disk", all + 1)),
                "{}",
                p[0]
            );
            assert!(of(disk, ss, 2048, all + 1, disk + ss).is_empty());
            // A target smaller than the source is refused as that.
            assert!(of(disk, ss, 2048, all, disk - ss).is_empty());
        }
    }
}
