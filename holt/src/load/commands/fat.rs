//! FAT: `mkfs.fat`'s arguments, how it is mounted so that times come back
//! right, and its root directory in the restore.

use super::Builder;
use super::cmd::Cmd;
use super::names::{num, s};
use crate::json::Value;
use crate::load::{RUN_DIR, shell_quote};

/// mkfs.fat with the source's geometry.  It rounds the FAT up to whole
/// clusters and the sectors down to whole tracks by itself, so a FAT the
/// source's mkfs (dosfstools 3.0.28's, `PCLinuxOS`'s) didn't align, its size no
/// multiple of a cluster, takes `-a` (`fat_unaligned`): the same FAT,
/// sectors and clusters, and no rounding to whole tracks.
/// Its `-g` is the source's geometry where the dump has it, on every
/// target (`fat_geometry`): the source's sector count and boot sector.  In
/// an older dump, a FAT whose sector count isn't whole 63-sector tracks
/// takes one, or it comes out short; one that is takes it on an `NVMe`
/// target, or it fills its partition (F5).
/// A FAT on a whole disk is told its size (`fat_disk_kib`), as the source's
/// FAT's own: the disk here is the source's size (`mkfs_fat_on` for another).
pub fn mkfs_fat(dev: &str, c: &Value) -> Vec<String> {
    // With no disk size, the FAT's own: its size is always one it can have.
    mkfs_fat_on(dev, c, None).unwrap_or_default()
}

/// `mkfs_fat` for the FAT C on DEV, which for a FAT on a whole disk is a
/// disk of DISK bytes (None: the FAT's own size); an error where mkfs.fat
/// can't make a FAT of the source's sector count there (`fat_disk_kib`).
pub fn mkfs_fat_on(dev: &str, c: &Value, disk: Option<u64>) -> Result<Vec<String>, String> {
    // autorewritten
    let on_a_disk = c.get("mbr").is_some();
    let unaligned = fat_unaligned(c);
    let geometry = fat_geometry(c, dev, unaligned);
    let number = |k: &str| num(c, k).map(|n| n.to_string());
    let not_zero = |k: &str| num(c, k).filter(|&n| n > 0).map(|n| n.to_string());
    let options = [
        ("-F", number("fat_bits")),
        ("-i", s(c, "uuid").map(|u| u.replace('-', ""))),
        ("-n", s(c, "label")),
        ("-S", not_zero("bytes_per_sector")),
        ("-s", not_zero("sectors_per_cluster")),
        ("-f", not_zero("fats")),
        ("-R", not_zero("reserved_sectors")),
        ("-r", not_zero("root_entries")),
        ("-h", number("hidden_sectors")),
        ("-g", geometry.map(|(heads, spt)| format!("{heads}/{spt}"))),
        ("-M", num(c, "media").map(|m| format!("0x{m:02x}"))),
        ("-b", fat_backup_boot(c).map(|b| b.to_string())),
    ];
    let mut a = vec!["mkfs.fat".to_string()];
    a.extend(on_a_disk.then(|| "-I".into()));
    a.extend(unaligned.then(|| "-a".into()));
    for (flag, value) in options {
        if let Some(value) = value {
            a.extend([flag.to_string(), value]);
        }
    }
    a.push(dev.to_string());
    // A partition has the source's size.  A disk may be bigger: the FAT, of
    // the source's clusters, may not fill it.
    let kib = fat_disk_kib(c, disk, unaligned, geometry.map(|(_, spt)| spt))?;
    a.extend(kib.map(|n| n.to_string()));
    Ok(a)
}

/// The backup boot sector mkfs.fat is told (`-b`) for the FAT C on a whole
/// disk: the source's, where C is a FAT32 and mkfs.fat 4.2 takes it (0:
/// none; else a reserved sector past 1, where it puts the `FSInfo` sector).
/// It is a copy of the first sector, bytes 440 to 509 too, which on a whole
/// disk mkfs.fat fills with its own disk signature and entry, as in the
/// first, and load writes the source's first sector's into both (`format`):
/// the dump doesn't have the copy's.  None for a FAT in a partition, which
/// keeps mkfs.fat's own as before.
pub(super) fn fat_backup_boot(c: &Value) -> Option<u64> {
    c.get("mbr")?;
    let reserved = num(c, "reserved_sectors")?;
    let b = num(c, "backup_boot_sector").filter(|_| num(c, "fat_bits") == Some(32))?;
    (b == 0 || (2..reserved).contains(&b)).then_some(b)
}

/// The size in KiB mkfs.fat is told for the FAT C on a whole disk of DISK
/// bytes (None: the FAT's own size), so that it has the source's
/// `total_sectors`; None for a FAT in a partition, or one the dump has no
/// size for.  UNALIGNED is whether mkfs.fat is told `-a`, SPT the sectors
/// per track it is told (`fat_geometry`).
/// mkfs.fat 4.2 makes it that many KiB and adds by itself the disk's own
/// sectors past its last whole KiB (its `orphaned_sectors`: 1 on a disk of
/// an odd number of 512-byte sectors); unless told `-a`, it then rounds the
/// count down to whole tracks.  Told more than the disk has, it only warns
/// ("block count mismatch") and makes the FAT past the disk's end (seen
/// with dosfstools 4.2 on Bigfoot, 2026-12-23).  So a FAT of 512-byte
/// sectors whose count and the disk's differ in being odd is told one
/// sector more, which whole tracks of more than one sector take off again;
/// with `-a`, or 1 sector to a track, no size gives its count: an error.
fn fat_disk_kib(
    c: &Value,
    disk: Option<u64>,
    unaligned: bool,
    spt: Option<u64>,
) -> Result<Option<u64>, String> {
    // autorewritten
    let sector = num(c, "bytes_per_sector").filter(|&b| b > 0);
    let (Some(_), Some(sectors), Some(sector)) = (c.get("mbr"), num(c, "total_sectors"), sector)
    else {
        return Ok(None);
    };
    let fat = sectors.saturating_mul(sector);
    let disk = disk.unwrap_or(fat);
    if disk < fat {
        return Err(format!(
            "its FAT has {sectors} sectors of {sector} bytes, more than the {disk} bytes of the disk here"
        ));
    }
    // Those past the disk's last whole KiB.
    let orphaned = (disk % 1024) / sector;
    let told = sectors.saturating_sub(orphaned).saturating_mul(sector);
    if sectors >= orphaned && told % 1024 == 0 {
        return Ok(Some(told / 1024));
    }
    if !unaligned && spt.is_some_and(|spt| spt > 1 && sectors % spt == 0) {
        return Ok(Some(told.div_ceil(1024)));
    }
    let parity = |n: u64| if n % 2 == 1 { "an odd" } else { "an even" };
    Err(format!(
        "its FAT has {sectors} sectors, {} number, with no whole tracks to round to, and the disk here has {}, {} number: mkfs.fat 4.2 sizes a FAT in KiB and adds a disk's odd sector itself, so there it makes {} or {} sectors, not {sectors}; restore it to a disk with {} number of sectors",
        parity(sectors),
        disk / sector,
        parity(disk / sector),
        sectors.saturating_sub(1),
        sectors.saturating_add(1),
        parity(sectors)
    ))
}

/// Whether mkfs.fat is given `-a` for the FAT C: the source's FAT (its
/// size in sectors) is no multiple of a cluster, so its mkfs didn't align
/// its structures.  `mkfs_fat` and `fat_geometry` both go by it.
fn fat_unaligned(c: &Value) -> bool {
    let spc = num(c, "sectors_per_cluster").unwrap_or(0);
    spc > 1 && num(c, "fat_sectors").is_some_and(|n| n % spc != 0)
}

/// The `-g HEADS/SECTORS` mkfs.fat is told for the FAT C on DEV, if any;
/// UNALIGNED is whether it is also told `-a` (`fat_unaligned`).
/// mkfs.fat (dosfstools 4.2) writes the geometry into the boot sector, and
/// unless told `-a` rounds the filesystem's sector count down to whole
/// tracks of it (its `setup_tables`, under `align_structures` only), which
/// the target reports where it isn't told one.
///
/// The source's own, from its boot sector (`heads` and `sectors_per_track`,
/// dumps since the review of F5, 2026-12-16), on every target: the FAT
/// then has the source's sector count and the source's BPB, whatever the
/// target reports (an `NVMe` namespace's 64/32, an eMMC's or a virtio disk's
/// own).  With `-a` it always is, as nothing is rounded (`PCLinuxOS`'s ESP,
/// 16/63 and 585728 sectors, no whole tracks: 2026-12-17).  Without, as
/// long as its count is whole tracks of it, as an aligned mkfs.fat makes
/// it; one that isn't (made by another tool) keeps its count: the source's
/// heads, with the sectors per track the rest picks.
///
/// Without them (an older dump), as before: QEMU's disks and the BIOS
/// translation have 63 sectors to a track.  A source FAT of whole 63-sector
/// tracks keeps its size there
/// and is told nothing, as before, its geometry the target's; on an `NVMe`
/// target (`reports_64_32`), which reports 32 sectors to a track, it is
/// told 63 (F5, the user's decision of 2026-12-16): left to the device's
/// 64/32, mkfs.fat made it whole 32-sector tracks, which in a partition of
/// whole MiB is the whole partition, more than the source's.  Its heads are
/// mkfs.fat's own for a FAT of that size where those have 63-sector tracks,
/// else 255 (LBA-Assist's): the dump doesn't hold the source's.  Any other
/// FAT is told a geometry whose sectors per track divide its count, the one
/// its source most likely had: mkfs.fat's own for a disk without one, where
/// that divides it (`mkfs_fat_default_geometry`: an image file's, as Tiny
/// Hat's 16 MiB ESP of 32768 sectors has, 2/32, which a 63-sector disk made
/// 32760); else Linux's 64/32 for a disk that reports none (`NVMe`'s, a
/// virtio disk's without one), where 32 divides it; else the largest
/// sectors per track up to 63 that do.
fn fat_geometry(c: &Value, dev: &str, unaligned: bool) -> Option<(u64, u64)> {
    // autoreviewed: original kept
    let total = num(c, "total_sectors").filter(|&t| t > 0)?;
    // mkfs.fat takes 1 to 65535 of each, as the boot sector holds them.
    let word = |k: &str| num(c, k).filter(|n| (1..=65535).contains(n));
    let source = (word("heads"), word("sectors_per_track"));
    if let (Some(h), Some(spt)) = source {
        if unaligned || total % spt == 0 {
            return Some((h, spt));
        }
    }
    let bps = num(c, "bytes_per_sector").filter(|&b| b > 0).unwrap_or(512);
    let (heads, spt) = mkfs_fat_default_geometry(total.saturating_mul(bps));
    let (heads, spt) = if total % 63 == 0 {
        let heads = if spt == 63 { heads } else { 255 };
        if source.0.is_none() && !reports_64_32(dev) {
            return None;
        }
        (heads, 63)
    } else if total % spt == 0 {
        (heads, spt)
    } else if total % 32 == 0 {
        (64, 32)
    } else {
        (heads, (1..=63).rev().find(|s| total % s == 0).unwrap_or(1))
    };
    Some((source.0.unwrap_or(heads), spt))
}

/// Whether DEV is on a disk Linux gives 64 heads and 32 sectors to a track
/// whatever its size: an `NVMe` namespace (the nvme driver's `getgeo`).
fn reports_64_32(dev: &str) -> bool {
    dev.strip_prefix("/dev/nvme")
        .is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()))
}

/// The heads and sectors per track mkfs.fat 4.2 gives a disk of BYTES that
/// reports no geometry (an image file): the SD Card File System
/// Specification's table up to 256 MiB, then LBA-Assist Translation's, as
/// it writes them (seen on Chopin 2026-12-07).
fn mkfs_fat_default_geometry(bytes: u64) -> (u64, u64) {
    // autoreviewed: original kept
    const MIB: u64 = 1 << 20;
    [
        (2, 2, 16),
        (16, 2, 32),
        (32, 4, 32),
        (128, 8, 32),
        (256, 16, 32),
        (504, 16, 63),
        (1008, 32, 63),
        (2016, 64, 63),
        (4032, 128, 63),
    ]
    .into_iter()
    .find(|&(mib, _, _)| bytes <= mib * MIB)
    .map_or((255, 63), |(_, h, s)| (h, s))
}

/// The option a FAT filesystem's mount for the restore needs so that the
/// files load writes onto it (the restore's, and the boot stage's, which
/// writes through the same mount) get the stamps the source's had on disk.
/// FAT keeps local time, and Linux's vfat converts with the mount's
/// tz=UTC or `time_offset`= (minutes east of UTC), else with the kernel's
/// `sys_tz`: on the source `hwclock --systz` may have set that (Artix's
/// dinit does at every boot: Europe/Paris in winter is `tz_minuteswest`
/// -60, so `time_offset=60`), where the rescue's is 0.  `opts` is the
/// mount's own option list (it already says, if it names either);
/// `source` the source's running mount's options, whose `tz=/time_offset`=
/// is reproduced (fstab may not have had it); else the dump's `sys_tz`
/// (`storage.sys_tz_minuteswest)`: `time_offset`= when it isn't 0, tz=UTC
/// when it is (so a rescue whose own `sys_tz` isn't 0, live media that ran
/// hwclock --systz, doesn't shift the stamps).  None: nothing to add (an
/// older dump without `sys_tz`: the rescue's own, 0 on our images).
pub(crate) fn fat_time_option(
    opts: &str,
    source: Option<&str>,
    sys_tz_minuteswest: Option<i64>,
) -> Option<String> {
    // autorewritten
    const DAY: i64 = 24 * 60;
    let named = |o: &str| {
        o.split(',')
            .find(|x| x.starts_with("tz=") || x.starts_with("time_offset="))
            .map(str::to_string)
    };
    if named(opts).is_some() {
        return None;
    }
    if let Some(o) = source.and_then(named) {
        return Some(o);
    }
    // vfat refuses a time_offset beyond a day.
    match sys_tz_minuteswest? {
        0 => Some("tz=UTC".to_string()),
        west if (-DAY..=DAY).contains(&west) => Some(format!("time_offset={}", -west)),
        _ => None,
    }
}

impl Builder<'_> {
    /// A Linux vfat/msdos mount of the mount stage (`mount -t TYPE -o OPTS
    /// DEV DIR`, at `at` in the restored system; an fstab `auto` one too
    /// when the source had a vfat/msdos filesystem mounted there) with
    /// `fat_time_option`'s option added, and the plan saying why.
    pub(crate) fn fat_time(&self, at: &str, c: &mut Cmd) {
        // autorewritten
        let [mount, t, ty, o, opts, _dev, _dir] = c.argv.as_mut_slice() else {
            return;
        };
        if self.fam.is_some()
            || (mount.as_str(), t.as_str(), o.as_str()) != ("mount", "-t", "-o")
            || !matches!(ty.as_str(), "vfat" | "msdos" | "auto")
        {
            return;
        }
        let source = self.fat_source_options(at);
        if ty == "auto" && source.is_none() {
            return;
        }
        let tz = self.layout.v.at(&["storage", "sys_tz_minuteswest"]);
        let tz = tz.and_then(Value::as_i64);
        let Some(add) = fat_time_option(opts, source.as_deref(), tz) else {
            return;
        };
        let as_source = source.is_some_and(|o| o.split(',').any(|x| x == add));
        let why = if as_source {
            format!(
                "{add}: as the source's {at} was mounted, so FAT's local-time stamps are written as its were"
            )
        } else if add == "tz=UTC" {
            format!(
                "{add}: the source's vfat kept {at}'s FAT local-time stamps as UTC (sys_tz tz_minuteswest 0), whatever the rescue's kernel time zone; the restore and the boot stage write through this mount"
            )
        } else {
            format!(
                "{add}: the source's vfat kept {at}'s FAT local-time stamps by its kernel time zone (sys_tz tz_minuteswest {}), not the rescue's; the restore and the boot stage write through this mount",
                tz.unwrap_or(0)
            )
        };
        if opts == "defaults" {
            *opts = add;
        } else {
            *opts = format!("{opts},{add}");
        }
        c.why = Some(match c.why.take() {
            Some(w) => format!("{w}; {why}"),
            None => why,
        });
    }

    /// The options of the vfat/msdos filesystem that the source had mounted
    /// at AT.
    fn fat_source_options(&self, at: &str) -> Option<String> {
        // autorewritten
        // KDE Linux's ESP is @system/boot in the tree, /boot on the source.
        let elsewhere = self.kdelinux_source_at(at);
        let at = elsewhere.as_deref().unwrap_or(at);
        let m = self.layout.arr(&["storage", "mounts"]).iter().find(|m| {
            m.get_str("target") == Some(at) && matches!(m.get_str("fstype"), Some("vfat" | "msdos"))
        })?;
        Some(format!(
            "{},{}",
            m.get_str("options").unwrap_or_default(),
            m.get_str("super_options").unwrap_or_default()
        ))
    }

    /// The restore on a system whose msdosfs (FreeBSD's FAT, `DragonFly`'s
    /// msdos: the ESP at /boot/efi) is mounted in the tree: msdosfs refuses
    /// every change to its root directory's owner, mode and times (EINVAL,
    /// even to what it has), which has no directory entry to keep them in, so
    /// the archiver's strict exit fails on those three alone.  Such a root
    /// shows what its mount options give it, the source's as well.  The
    /// restore passes when its only errors are those, and fails as before
    /// otherwise.
    pub(super) fn msdosfs_roots_spared(&self, restore: Cmd) -> Vec<Cmd> {
        // autorewritten
        const REFUSED: [&str; 4] = [
            "setting UID/GID failed",
            "setting User/Group failed",
            "chmod failed",
            "setting file times failed",
        ];
        let fat = match self.fam {
            Some(crate::other::Family::DragonFly) => "msdos",
            _ => "msdosfs",
        };
        let fstab = self.layout.arr(&["storage", "fstab"]).iter();
        let roots: Vec<String> = fstab
            .filter(|e| e.get_str("type") == Some(fat) && e.get_str("resolves_to").is_some())
            .filter_map(|e| {
                let f = s(e, "file")?;
                Some(self.fstab_real_mount_point(e, &f).unwrap_or(f))
            })
            .chain(self.by_hand_fats())
            .filter(|f| f.starts_with('/') && f != "/")
            .map(|f| f.trim_matches('/').to_string())
            .collect();
        if roots.is_empty() {
            return vec![restore];
        }
        let allowed = format!("{RUN_DIR}/restore.fatroots");
        let lines: String = roots
            .iter()
            .flat_map(|r| REFUSED.map(|w| format!("[WARN] restore {r}: {w}.\n")))
            .collect();
        let err = format!("{RUN_DIR}/restore.err");
        let shown: Vec<String> = roots.iter().map(|r| format!("/{r}")).collect();
        let msg = shell_quote(&format!(
            "bko-holt: the restore set no owner, mode or times on the root of {}: msdosfs keeps none there",
            shown.join(", ")
        ));
        let script = format!(
            "\"$@\" 2>{err}; s=$?; cat {err} >&2; [ $s -eq 1 ] || exit $s; e=$(printf '\\033'); sed -e \"s/$e\\[[0-9;]*m//g\" -e 's/[[:space:]]*$//' {err} > {err}.plain; \
             n=$(sed -n 's/^error: There were \\([0-9][0-9]*\\) errors.*/\\1/p' {err}.plain); k=$(grep -cxF -f {allowed} {err}.plain); \
             [ -n \"$n\" ] && [ \"$n\" = \"$k\" ] || exit 1; echo {msg} >&2"
        );
        let mut argv = vec!["sh".to_string(), "-c".into(), script, "sh".into()];
        argv.extend(restore.argv);
        vec![
            Cmd::new(&["mkdir", "-p", "-m", "700", RUN_DIR]),
            Cmd::write_file(&allowed, lines)
                .why("the restore errors msdosfs's mount roots give, and only those, let pass"),
            Cmd { argv, ..restore },
        ]
    }
}
