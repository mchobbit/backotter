//! Tests of commands/fat.rs: the mkfs.fat that makes a FAT as the source's,
//! and the time zone that it is mounted with.

use super::{built_from, built_on, corpus_json, json, mount_of, set, text};
use crate::load::Stage;
use crate::load::commands::fat::{fat_time_option, mkfs_fat, mkfs_fat_on};
use crate::load::layout::sample;

/// The mkfs.fat of a FAT32 on DEV, with 8 sectors to a cluster and two FATs of
/// `FAT_SECTORS`, starting at sector HIDDEN, and MORE fields (JSON).
fn fat32(dev: &str, fat_sectors: u64, hidden: u64, more: &str) -> String {
    let c = format!(
        r#"{{"fat_bits": 32, "uuid": "A99C-C32B", "bytes_per_sector": 512, "sectors_per_cluster": 8, "fats": 2, "fat_sectors": {fat_sectors}, "reserved_sectors": 32, "hidden_sectors": {hidden}, "media": "0xf8"{more}}}"#
    );
    mkfs_fat(dev, &json(&c)).join(" ")
}

/// The -g of a mkfs.fat command: heads/sectors to a track.
fn geometry_of(command: &str) -> Option<&str> {
    command.split(" -g ").nth(1)?.split(' ').next()
}

/// The sectors that mkfs.fat makes of a partition of so many, told GEOMETRY:
/// whole tracks.
fn whole_tracks(partition: u64, geometry: &str) -> u64 {
    let per_track: u64 = geometry.split('/').nth(1).unwrap().parse().unwrap();
    partition / per_track * per_track
}

/// `PCLinuxOS`'s ESP (mkfs.vfat of dosfstools 3.0.28) has a FAT of 571
/// sectors, 8 to a cluster, which mkfs.fat 4.2 makes 576 without `-a`;
/// every other ESP's FAT is whole clusters, and gets no `-a`.
#[test]
fn mkfs_fat_keeps_an_unaligned_fat() {
    // autorewritten
    let esp = |fat_sectors: u32, per_cluster: u32| {
        let c = format!(
            r#"{{"fat_bits": 32, "uuid": "A99C-C32B", "bytes_per_sector": 512, "sectors_per_cluster": {per_cluster}, "fats": 2, "fat_sectors": {fat_sectors}, "reserved_sectors": 32, "hidden_sectors": 4096, "media": "0xf8"}}"#
        );
        mkfs_fat("/dev/sdq1", &json(&c)).join(" ")
    };
    for (fat_sectors, per_cluster, aligned) in
        [(571, 8, "-a "), (576, 8, ""), (561, 1, ""), (8066, 1, "")]
    {
        assert_eq!(
            esp(fat_sectors, per_cluster),
            format!(
                "mkfs.fat {aligned}-F 32 -i A99CC32B -S 512 -s {per_cluster} -f 2 -R 32 -h 4096 -M 0xf8 /dev/sdq1"
            )
        );
    }
}

// The geometry (-g): mkfs.fat rounds a FAT down to whole tracks of the disk
// it is on, so a source's count of sectors needs tracks that divide it.

/// The mkfs.fat of a FAT16 of TOTAL sectors, each of BYTES bytes, on a virtio
/// disk.
fn fat16(total: Option<u64>, bytes: u64) -> String {
    let total = total.map_or(String::new(), |n| format!(r#", "total_sectors": {n}"#));
    let c = format!(
        r#"{{"fat_bits": 16, "uuid": "1234-ABCD", "bytes_per_sector": {bytes}, "sectors_per_cluster": 4, "fats": 2, "fat_sectors": 32, "reserved_sectors": 4, "root_entries": 512, "hidden_sectors": 0, "media": "0xf8"{total}}}"#
    );
    mkfs_fat("/dev/vdb1", &json(&c)).join(" ")
}

/// Tiny Hat's ESP (TH6): mkfs.fat in a 16 MiB image file, 32768 sectors,
/// which mkfs.fat 4.2 on a disk of 63-sector tracks (a QEMU disk) made
/// 32760 (520 tracks) without `-g`.  It is told mkfs.fat's own geometry for
/// an image file, where that one divides the count (2/32 here, as the
/// source's boot sector has it).
#[test]
fn mkfs_fat_keeps_a_sector_count_of_part_tracks() {
    // autorewritten
    assert_eq!(
        fat16(Some(32_768), 512),
        "mkfs.fat -F 16 -i 1234ABCD -S 512 -s 4 -f 2 -R 4 -r 512 -h 0 -g 2/32 -M 0xf8 /dev/vdb1"
    );
    for (total, sector, geometry) in [
        // mkfs.fat 4.2's own for an image file of that size.
        (4_096, 512, "2/16"),    // 2 MiB
        (71_680, 512, "8/32"),   // 35 MiB
        (524_288, 512, "16/32"), // 256 MiB
        // Its table counts bytes: 4096-byte sectors make a bigger disk.
        (4_096, 4_096, "2/32"), // 16 MiB
        // Else Linux's 64/32, where 32 divides it (the Thinkpad's NVMe ESPs).
        (1_048_576, 512, "64/32"), // 512 MiB: 32/63 by the table
        (1_228_672, 512, "64/32"),
        (2_201_600, 512, "64/32"),  // bs1-ubuntu2610-zfsenc's
        (16_777_216, 512, "64/32"), // 8 GiB: 255/63 by the table
        // Else the largest sectors per track up to 63 that divide it.
        (1_000_005, 512, "16/15"), // 3 x 5 x 163 x 409
        (32_755, 512, "2/5"),      // 5 x 6551
        (2_053, 512, "2/1"),       // a prime
    ] {
        let command = fat16(Some(total), sector);
        assert_eq!(geometry_of(&command), Some(geometry), "{total} {sector}");
        assert_eq!(whole_tracks(total, geometry), total, "{geometry}");
    }
}

/// Whole 63-sector tracks (QEMU's disks' ESPs), or no count.
#[test]
fn mkfs_fat_is_told_no_geometry_where_none_is_needed() {
    for total in [Some(32_760), Some(1_048_572), None] {
        assert_eq!(geometry_of(&fat16(total, 512)), None, "{total:?}");
    }
}

/// The mkfs.fat of a FAT of TOTAL sectors on DEV, with GEOMETRY in the dump
/// (heads, sectors per track).
fn fat_of(total: u64, geometry: Option<(u64, u64)>, dev: &str) -> String {
    let geometry = geometry.map_or(String::new(), |(heads, sectors)| {
        format!(r#", "heads": {heads}, "sectors_per_track": {sectors}"#)
    });
    let more = format!(r#", "total_sectors": {total}{geometry}"#);
    fat32(dev, 1024, 2048, &more)
}

/// F5 (the user's decision of 2026-12-16): a FAT of whole 63-sector tracks
/// (made on a QEMU disk) restored onto an `NVMe` target, which reports 64/32,
/// is told 63 sectors to a track, so mkfs.fat rounds its partition down to
/// the source's count instead of filling it.  Its heads are mkfs.fat's own
/// for that size where its table has 63-sector tracks (256 MiB to 4032 MiB),
/// else 255.
#[test]
fn mkfs_fat_keeps_whole_63_sector_tracks_on_nvme() {
    // autorewritten
    assert_eq!(
        fat_of(1_048_572, None, "/dev/nvme0n1p1"),
        "mkfs.fat -F 32 -i A99CC32B -S 512 -s 8 -f 2 -R 32 -h 2048 -g 32/63 -M 0xf8 /dev/nvme0n1p1"
    );
    for (total, dev, geometry, partition) in [
        (1_048_572, "/dev/nvme1n1p3", "32/63", Some(1_048_576)), // 512 MiB
        (614_376, "/dev/nvme0n1p1", "16/63", Some(614_400)),     // 300 MiB
        (32_760, "/dev/nvme0n1p1", "255/63", Some(32_768)),      // 16 MiB
        (16_777_152, "/dev/nvme0n1p1", "255/63", None),          // 8 GiB
        // Whole 32- and 63-sector tracks.
        (1_050_624 / 2016 * 2016, "/dev/nvme0n1p1", "32/63", None),
    ] {
        let command = fat_of(total, None, dev);
        assert_eq!(geometry_of(&command), Some(geometry), "{total} {dev}");
        if let Some(partition) = partition {
            assert_eq!(whole_tracks(partition, geometry), total);
            // Without -g it would fill the partition.
            assert_ne!(whole_tracks(partition, "64/32"), total);
        }
    }
    // No count: nothing on any target.
    assert_eq!(geometry_of(&fat32("/dev/nvme0n1p1", 1024, 2048, "")), None);
}

#[test]
fn mkfs_fat_takes_the_targets_63_sector_tracks_elsewhere() {
    // autorewritten
    for dev in [
        "/dev/sdq1",
        "/dev/vdb1",
        "/dev/md127",
        "/dev/mapper/nvme0n1p1",
        "/dev/nvme-fabrics",
    ] {
        assert_eq!(geometry_of(&fat_of(1_048_572, None, dev)), None, "{dev}");
    }
}

#[test]
fn a_count_of_part_tracks_has_the_same_geometry_on_nvme() {
    for (total, geometry) in [(32_768, "2/32"), (1_048_576, "64/32"), (1_000_005, "16/15")] {
        for dev in ["/dev/nvme0n1p1", "/dev/sdq1"] {
            let command = fat_of(total, None, dev);
            assert_eq!(geometry_of(&command), Some(geometry), "{total} {dev}");
        }
    }
}

/// The review of F5 (2026-12-16): a dump that has the source FAT's own
/// geometry (its boot sector's heads and sectors per track) gives mkfs.fat
/// that, on every target alike, so the FAT has the source's sector count and
/// boot sector whatever the target reports.
#[test]
fn mkfs_fat_takes_the_sources_geometry() {
    // autorewritten
    for dev in [
        "/dev/nvme0n1p1",
        "/dev/mmcblk0p1",
        "/dev/vda1",
        "/dev/sdq1",
        "/dev/md127",
    ] {
        for (total, geometry, told) in [
            // ubuntu26-luks's ESP (a QEMU disk's).
            (1_562_589, (255, 63), "255/63"),
            // 63-sector tracks with another tool's heads.
            (614_376, (16, 63), "16/63"),
            // Made on an NVMe disk: whole 32-sector tracks, the partition's
            // whole MiB, and so on another target too.
            (1_562_624, (64, 32), "64/32"),
            // An eMMC's or an SD card's.
            (524_288, (4, 16), "4/16"),
            // Not whole tracks of its own geometry (made by another tool): its
            // count kept, its heads with the sectors per track that a dump
            // without a geometry gets.
            (1_000_005, (255, 63), "255/15"),
            (1_048_572, (128, 32), "128/63"),
        ] {
            assert_eq!(
                fat_of(total, Some(geometry), dev),
                format!(
                    "mkfs.fat -F 32 -i A99CC32B -S 512 -s 8 -f 2 -R 32 -h 2048 -g {told} -M 0xf8 {dev}"
                )
            );
        }
        // A zero geometry is none.
        for (total, zero) in [(1_048_572, (0, 0)), (32_768, (0, 63))] {
            assert_eq!(
                fat_of(total, Some(zero), dev),
                fat_of(total, None, dev),
                "{zero:?}"
            );
        }
    }
    for (total, geometry, partition) in [
        (1_562_589, "255/63", 1_562_624),
        (1_562_624, "64/32", 1_562_624),
        (614_376, "16/63", 614_400),
    ] {
        assert_eq!(whole_tracks(partition, geometry), total);
    }
}

/// No heads, no sectors per track: no -g for whole 63-sector tracks but on
/// `NVMe`.
#[test]
fn an_older_dumps_fat_has_a_geometry_by_its_count() {
    let on_nvme = fat_of(1_562_589, None, "/dev/nvme0n1p1");
    assert_eq!(geometry_of(&on_nvme), Some("32/63"));
    for dev in ["/dev/mmcblk0p1", "/dev/vda1", "/dev/sdq1"] {
        let geometry = |total| geometry_of(&fat_of(total, None, dev)).map(str::to_string);
        assert_eq!(geometry(1_562_589), None, "{dev}");
        assert_eq!(geometry(32_768).as_deref(), Some("2/32"), "{dev}");
    }
}

/// `HoltTest2` holt:pclinuxos (2026-12-17): `PCLinuxOS`'s ESP (dosfstools
/// 3.0.28's, unaligned: 571 FAT sectors, 8 to a cluster) has 16/63 and
/// 585728 sectors, no whole 63-sector tracks.  It takes `-a`, and with it
/// mkfs.fat 4.2 rounds nothing to whole tracks, so it is told the source's
/// 16/63 (not 16/32): the source's count and boot sector alike.
#[test]
fn mkfs_fat_unaligned_takes_the_sources_geometry() {
    // autorewritten
    let esp = |dev: &str, fat_sectors: u64| {
        let more = r#", "total_sectors": 585728, "heads": 16, "sectors_per_track": 63"#;
        fat32(dev, fat_sectors, 4096, more)
    };
    for dev in ["/dev/vdb1", "/dev/nvme0n1p1", "/dev/mmcblk0p1", "/dev/sdq1"] {
        assert_eq!(
            esp(dev, 571),
            format!(
                "mkfs.fat -a -F 32 -i A99CC32B -S 512 -s 8 -f 2 -R 32 -h 4096 -g 16/63 -M 0xf8 {dev}"
            )
        );
    }
    // Aligned (its FAT whole clusters), mkfs.fat would round it down.
    assert_eq!(
        esp("/dev/vdb1", 576),
        "mkfs.fat -F 32 -i A99CC32B -S 512 -s 8 -f 2 -R 32 -h 4096 -g 16/32 -M 0xf8 /dev/vdb1"
    );
}

/// The size in KiB that mkfs.fat is told for a whole-disk FAT of TOTAL
/// sectors, its `FAT_SECTORS` and MORE fields, on a disk of DISK sectors.
fn whole_disk_kib(
    total: u64,
    fat_sectors: u64,
    more: &str,
    disk: Option<u64>,
) -> Result<u64, String> {
    // autorewritten
    let c = json(&format!(
        r#"{{"fat_bits": 32, "bytes_per_sector": 512, "sectors_per_cluster": 8, "fats": 2, "fat_sectors": {fat_sectors}, "reserved_sectors": 32, "hidden_sectors": 0, "total_sectors": {total}{more}, "mbr": {{"disk_signature": "5a3cf017", "entries": []}}}}"#
    ));
    let command = mkfs_fat_on("/dev/sdr", &c, disk.map(|sectors| sectors * 512))?;
    assert_eq!(command[..2], ["mkfs.fat", "-I"], "{command:?}");
    let [.., dev, kib] = &command[..] else {
        unreachable!()
    };
    assert_eq!(dev, "/dev/sdr", "{command:?}");
    Ok(kib.parse().unwrap())
}

/// The review of the whole-disk FAT (V1, 2026-12-23): a FAT on a whole disk is
/// told its size in KiB, and mkfs.fat 4.2 adds the disk's own odd 512-byte
/// sector to it (and, without `-a`, rounds down to whole tracks), so the size
/// it is told comes out as the source's `total_sectors` on that disk, never
/// past it.  Rounded up (as before), a FAT of 1000003 sectors made with `-a`
/// came out 1000005 on a disk of 1000003.  Where no size can give the count,
/// the plan says so.  The sizes and what dosfstools 4.2 makes of them were
/// checked on image files on Bigfoot.
#[test]
fn mkfs_fat_on_a_whole_disk_has_the_sources_count() {
    // autorewritten
    let tracks = r#", "heads": 16, "sectors_per_track": 63"#;
    // A FAT of no whole clusters takes -a: nothing is rounded.
    let (unaligned, aligned) = (1023, 1024);
    for (total, fat_sectors, more, disk, want) in [
        // 500001 KiB and the disk's odd sector, on a disk with one.
        (1_000_003, unaligned, tracks, None, Some(500_001)),
        (1_000_003, unaligned, tracks, Some(1_000_003), Some(500_001)),
        (1_000_003, unaligned, tracks, Some(2_000_001), Some(500_001)),
        (1_000_004, unaligned, tracks, Some(2_000_000), Some(500_002)),
        (1_000_004, unaligned, tracks, Some(2_000_001), None),
        // Whole 63-sector tracks: one sector more where the disk has no odd
        // one, which mkfs.fat rounds off again.
        (999_999, aligned, tracks, Some(999_999), Some(499_999)),
        (999_999, aligned, tracks, Some(2_000_000), Some(500_000)),
        (999_999, aligned, tracks, Some(2_000_001), Some(499_999)),
        // A prime count, no geometry in the dump: 1 sector to a track, which
        // rounds nothing off.
        (1_000_003, aligned, "", Some(1_000_003), Some(500_001)),
        (1_000_003, aligned, "", Some(2_000_000), None),
        // A disk smaller than the FAT.
        (1_000_003, unaligned, tracks, Some(999_999), None),
    ] {
        let kib = whole_disk_kib(total, fat_sectors, more, disk);
        let case = format!("{total} {fat_sectors} on {disk:?}: {kib:?}");
        assert_eq!(kib.ok(), want, "{case}");
    }
    // On a disk with no odd sector it is never 1000003.
    let refusal = whole_disk_kib(1_000_003, unaligned, tracks, Some(2_000_000));
    assert_has!(
        refusal.unwrap_err(),
        "1000002 or 1000004 sectors, not 1000003"
    );
}

/// The whole command of a FAT16 in a partition, and of a FAT32 on a whole
/// disk, each with a label.
#[test]
fn mkfs_fat_is_told_all_that_the_boot_sector_says() {
    // autorewritten
    let in_a_partition = json(
        r#"{"fat_bits": 16, "uuid": "BC00-0001", "label": "ESP", "bytes_per_sector": 512, "sectors_per_cluster": 16, "fats": 2, "fat_sectors": 256,
            "reserved_sectors": 16, "root_entries": 512, "hidden_sectors": 2048, "media": "0xf8"}"#,
    );
    assert_eq!(
        mkfs_fat("/dev/x1", &in_a_partition).join(" "),
        "mkfs.fat -F 16 -i BC000001 -n ESP -S 512 -s 16 -f 2 -R 16 -r 512 -h 2048 -M 0xf8 /dev/x1"
    );
    let on_a_disk = json(
        r#"{"fat_bits": 32, "uuid": "BC00-0002", "label": "STICK", "bytes_per_sector": 512, "sectors_per_cluster": 8, "fats": 2, "fat_sectors": 1023,
            "reserved_sectors": 32, "root_entries": 0, "hidden_sectors": 0, "backup_boot_sector": 6, "media": "0xf8", "total_sectors": 1000004,
            "heads": 16, "sectors_per_track": 63, "mbr": {"disk_signature": "5a3cf017", "entries": []}}"#,
    );
    assert_eq!(
        mkfs_fat("/dev/x", &on_a_disk).join(" "),
        "mkfs.fat -I -a -F 32 -i BC000002 -n STICK -S 512 -s 8 -f 2 -R 32 -h 0 -g 16/63 -M 0xf8 -b 6 /dev/x 500002"
    );
}

#[test]
fn a_fat_in_a_partition_is_told_no_size() {
    let c = json(
        r#"{"fat_bits": 32, "bytes_per_sector": 512, "sectors_per_cluster": 8, "fat_sectors": 1023, "total_sectors": 1000003}"#,
    );
    let command = mkfs_fat_on("/dev/sdr1", &c, Some(1 << 40)).unwrap();
    assert_eq!(command.last().unwrap(), "/dev/sdr1");
}

// The media byte (OG4 C-LOAD; H7-09's -M, Linux).

/// A byte other than 0xf8 goes to mkfs.fat as the source's, in the spellings
/// that dump writes (0x-hex text, as the corpus's three 0xf0 BSD ESPs have it)
/// and as a plain number.
///
/// Malformed values keep today's behaviour (documented, not changed):
/// whatever `get_u64_lenient` reads is passed on as two hex digits or more, a
/// byte that mkfs.fat itself refuses outside 0xf0 and 0xf8..=0xff; what it
/// doesn't read gives no -M, so mkfs.fat's own 0xf8.
#[test]
fn mkfs_fat_keeps_a_non_default_media_byte() {
    // autorewritten
    for (media, option) in [
        (r#", "media": "0xf0""#, " -M 0xf0"),
        (r#", "media": "0xf9""#, " -M 0xf9"),
        (r#", "media": "0xff""#, " -M 0xff"),
        (r#", "media": "0xf8""#, " -M 0xf8"),
        (r#", "media": 240"#, " -M 0xf0"),
        (r#", "media": "240""#, " -M 0xf0"),
        // Malformed.
        (r#", "media": "0x1""#, " -M 0x01"),
        (r#", "media": 1"#, " -M 0x01"),
        (r#", "media": 1000"#, " -M 0x3e8"),
        (r#", "media": "f0""#, ""),
        (r#", "media": "0xzz""#, ""),
        (r#", "media": """#, ""),
        (r#", "media": -16"#, ""),
        (r#", "media": 240.5"#, ""),
        (r#", "media": null"#, ""),
        ("", ""),
    ] {
        let c = json(&format!(
            r#"{{"fat_bits": 32, "uuid": "A99C-C32B", "bytes_per_sector": 512, "sectors_per_cluster": 8, "fats": 2, "reserved_sectors": 32, "hidden_sectors": 2048{media}}}"#
        ));
        assert_eq!(
            mkfs_fat("/dev/sdq1", &c).join(" "),
            format!("mkfs.fat -F 32 -i A99CC32B -S 512 -s 8 -f 2 -R 32 -h 2048{option} /dev/sdq1"),
            "{media}"
        );
    }
}

/// An ESP that the dump keeps as its bytes (`esp_image`: alpinebsd's, media
/// 0xf0) is written whole with the partition table, its boot sector's media
/// byte with it, so no mkfs.fat or `newfs_msdos` runs on it and nothing else
/// in the plan names the byte.
#[test]
fn an_imaged_esp_keeps_its_media_byte_and_is_never_formatted() {
    // autorewritten
    let dump = corpus_json("alpinebsd");
    assert_has!(dump, r#""media": "0xf0""#, "the corpus changed");
    assert_has!(dump, r#""esp_image""#, "the corpus changed");
    let b = built_on(&dump, &[("ld0", "sdq")], &[]);
    assert_empty!(b.problems);
    for stage in [
        Stage::Partition,
        Stage::Assemble,
        Stage::Format,
        Stage::Mount,
        Stage::Boot,
    ] {
        let commands = text(b.stage(stage));
        for mkfs in [
            "mkfs.fat",
            "mkfs.vfat",
            "newfs_msdos",
            "mkdosfs",
            " -M 0x",
            " -m 0x",
        ] {
            assert_lacks!(commands, mkfs, "{stage:?}");
        }
    }
    assert_has!(text(b.stage(Stage::Partition)), " write-table ");
    assert_one_is!(
        b.notes,
        "dk0: the ESP, written as the source's with the partition table"
    );
}

// FAT's local-time stamps (`BackShot1` artix-20261123-102328: Artix's hwclock
// --systz left `sys_tz` at -60, and boot/intel-ucode.img came back an hour
// early).

/// The dump's `sys_tz` as `time_offset`=, or the source mount's own tz= or
/// `time_offset`=, never over fstab's own.
#[test]
fn fat_time_options() {
    // autorewritten
    let live = |options: &str| format!("rw,relatime,rw,{options}");
    let no_zone = live("fmask=0022,dmask=0022,codepage=437");
    let utc = live("fmask=0022,tz=UTC,errors=remount-ro");
    let offset = live("time_offset=-120,errors=remount-ro");
    for (fstab, mounted, sys_tz, want) in [
        ("defaults", None, None, None),
        ("defaults", None, Some(0), Some("tz=UTC")),
        ("umask=0077", None, Some(-60), Some("time_offset=60")),
        (
            "defaults",
            Some(&no_zone),
            Some(300),
            Some("time_offset=-300"),
        ),
        ("defaults", Some(&utc), Some(-60), Some("tz=UTC")),
        ("defaults", Some(&offset), None, Some("time_offset=-120")),
        ("umask=0077,tz=UTC", Some(&utc), Some(-60), None),
        ("time_offset=30", None, Some(-60), None),
        // More than a day: vfat would refuse the mount.
        ("defaults", None, Some(-1500), None),
    ] {
        let mounted = mounted.map(String::as_str);
        assert_eq!(
            fat_time_option(fstab, mounted, sys_tz).as_deref(),
            want,
            "{fstab} {mounted:?} {sys_tz:?}"
        );
    }
}

/// Also for fstab's type auto, by what the source had mounted there.
#[test]
fn a_fat_is_mounted_with_the_sources_time_zone() {
    // autorewritten
    let plain = "rw,fmask=0022,dmask=0022,codepage=437,iocharset=ascii,shortname=mixed,utf8,errors=remount-ro";
    let utc = "rw,fmask=0022,tz=UTC";
    let offset = "rw,time_offset=120";
    // fstab's type; the source's mount, its type and options; the dump's
    // sys_tz; the options added; and what the plan says of them.
    for (ty, live_ty, live, sys_tz, added, why) in [
        ("vfat", "vfat", plain, None, "", ""),
        (
            "vfat",
            "vfat",
            plain,
            Some(0),
            ",tz=UTC",
            "whatever the rescue's kernel time zone",
        ),
        (
            "vfat",
            "vfat",
            plain,
            Some(-60),
            ",time_offset=60",
            "sys_tz tz_minuteswest -60",
        ),
        ("vfat", "vfat", plain, Some(300), ",time_offset=-300", ""),
        (
            "vfat",
            "vfat",
            utc,
            Some(-60),
            ",tz=UTC",
            "as the source's /boot was mounted",
        ),
        ("vfat", "vfat", offset, None, ",time_offset=120", ""),
        ("auto", "vfat", plain, Some(-60), ",time_offset=60", ""),
        ("auto", "ext4", "rw", Some(-60), "", ""),
        ("ext4", "ext4", "rw", Some(-60), "", ""),
    ] {
        let mut v = json(&sample::bios_mbr());
        set(&mut v, "storage.fstab.1.type", ty);
        set(&mut v, "storage.fstab.1.options", "umask=0077");
        let mount = json(&format!(
            r#"[{{"target": "/boot", "source": "/dev/vda1", "fstype": "{live_ty}", "root": "/", "options": "rw,relatime", "super_options": "{live}"}}]"#
        ));
        set(&mut v, "storage.mounts", mount);
        if let Some(minutes) = sys_tz {
            set(&mut v, "storage.sys_tz_minuteswest", minutes);
        }
        let b = built_from(&v, &[]);
        let mount = mount_of(&b, "/boot");
        let case = format!("{ty} {live_ty} {live} {sys_tz:?}");
        assert_eq!(
            mount.argv[..5].join(" "),
            format!("mount -t {ty} -o umask=0077{added}"),
            "{case}"
        );
        assert_has!(mount.why.as_deref().unwrap_or_default(), why, "{case}");
    }
}
