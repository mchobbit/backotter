//! Tests of commands/fat.rs.

use super::{built_from, text};
use crate::load::Stage;
use crate::load::commands::build;
use crate::load::commands::fat::{fat_time_option, mkfs_fat, mkfs_fat_on};
use crate::load::layout::{Layout, sample};
use crate::load::target::Mapping;

/// PCLinuxOS's ESP (mkfs.vfat of dosfstools 3.0.28) has a FAT of 571
/// sectors, 8 to a cluster, which mkfs.fat 4.2 makes 576 without `-a`;
/// every other ESP's FAT is whole clusters, and gets no `-a`.
#[test]
fn mkfs_fat_keeps_an_unaligned_fat() {
    let esp = |fat: u32, spc: u32| {
        let c = format!(
            r#"{{"fat_bits":32,"uuid":"A99C-C32B","bytes_per_sector":512,"sectors_per_cluster":{spc},"fats":2,"fat_sectors":{fat},"reserved_sectors":32,"hidden_sectors":4096,"media":"0xf8"}}"#
        );
        mkfs_fat("/dev/sdq1", &crate::json::parse(&c).unwrap()).join(" ")
    };
    assert_eq!(
        esp(571, 8),
        "mkfs.fat -a -F 32 -i A99CC32B -S 512 -s 8 -f 2 -R 32 -h 4096 -M 0xf8 /dev/sdq1"
    );
    for (fat, spc) in [(576, 8), (561, 1), (8066, 1)] {
        assert!(!esp(fat, spc).contains(" -a "), "{fat} {spc}");
    }
}

/// Tiny Hat's ESP (TH6): mkfs.fat in a 16 MiB image file, 32768 sectors,
/// which mkfs.fat 4.2 on a disk of 63-sector tracks (a QEMU disk) made
/// 32760 (520 tracks) without `-g`.  A FAT whose count isn't whole 63-sector
/// tracks is told a geometry dividing it, mkfs.fat's own for an image file
/// where that one does (2/32 here, as the source's boot sector has it);
/// one of whole 63-sector tracks, or with no count, gets no `-g`, as before.
#[test]
fn mkfs_fat_keeps_a_sector_count_of_part_tracks() {
    let fat = |total: Option<u64>, bps: u64| {
        let t = total.map_or(String::new(), |t| format!(r#","total_sectors":{t}"#));
        let c = format!(
            r#"{{"fat_bits":16,"uuid":"1234-ABCD","bytes_per_sector":{bps},"sectors_per_cluster":4,"fats":2,"fat_sectors":32,"reserved_sectors":4,"root_entries":512,"hidden_sectors":0,"media":"0xf8"{t}}}"#
        );
        mkfs_fat("/dev/vdb1", &crate::json::parse(&c).unwrap()).join(" ")
    };
    assert_eq!(
        fat(Some(32_768), 512),
        "mkfs.fat -F 16 -i 1234ABCD -S 512 -s 4 -f 2 -R 4 -r 512 -h 0 -g 2/32 -M 0xf8 /dev/vdb1"
    );
    // Whole 63-sector tracks (QEMU's disks' ESPs), or no count: no -g.
    for t in [Some(32_760), Some(1_048_572), None] {
        assert!(!fat(t, 512).contains(" -g "), "{t:?}");
    }
    let g = |t: u64, bps: u64| {
        let f = fat(Some(t), bps);
        let w: Vec<&str> = f.split(' ').collect();
        let i = w
            .iter()
            .position(|&x| x == "-g")
            .unwrap_or_else(|| panic!("{f}"));
        w[i + 1].to_string()
    };
    // mkfs.fat's own geometry for an image file of that size, where its
    // sectors per track divide the count (seen with mkfs.fat 4.2).
    assert_eq!(g(4_096, 512), "2/16"); // 2 MiB
    assert_eq!(g(71_680, 512), "8/32"); // 35 MiB
    assert_eq!(g(524_288, 512), "16/32"); // 256 MiB
    // Else Linux's 64/32, where 32 divides it (the Thinkpad's NVMe ESPs).
    assert_eq!(g(1_048_576, 512), "64/32"); // 512 MiB: 32/63 by the table
    assert_eq!(g(2_201_600, 512), "64/32"); // bs1-ubuntu2610-zfsenc's
    assert_eq!(g(16_777_216, 512), "64/32"); // 8 GiB: 255/63 by the table
    // Else the largest sectors per track up to 63 that divide it.
    assert_eq!(g(1_000_005, 512), "16/15"); // 3 x 5 x 163 x 409
    assert_eq!(g(32_755, 512), "2/5"); // 5 x 6551
    assert_eq!(g(2_053, 512), "2/1"); // a prime
    // The table counts bytes: 4096-byte sectors make a bigger disk.
    assert_eq!(g(4_096, 4_096), "2/32"); // 16 MiB
    for t in [
        4_096_u64, 32_768, 71_680, 524_288, 1_048_576, 1_228_672, 1_000_005, 32_755, 2_053,
    ] {
        let s: u64 = g(t, 512).split_once('/').unwrap().1.parse().unwrap();
        assert!(s <= 63 && t % s == 0, "{t}: {s}");
    }
}

/// F5 (the user's decision of 2026-12-16): a FAT of whole 63-sector tracks
/// (made on a QEMU disk) restored onto an NVMe target, which reports 64/32,
/// is told 63 sectors to a track, so mkfs.fat rounds its partition down to
/// the source's count instead of filling it; on other targets it is told
/// nothing, as before.  Its heads are mkfs.fat's own for that size where
/// those have 63-sector tracks, else 255.  A count of part 63-sector tracks
/// gets the same -g on NVMe as anywhere.
#[test]
fn mkfs_fat_keeps_whole_63_sector_tracks_on_nvme() {
    let fat = |total: Option<u64>, dev: &str| {
        let t = total.map_or(String::new(), |t| format!(r#","total_sectors":{t}"#));
        let c = format!(
            r#"{{"fat_bits":32,"uuid":"1234-ABCD","bytes_per_sector":512,"sectors_per_cluster":8,"fats":2,"fat_sectors":1024,"reserved_sectors":32,"hidden_sectors":2048,"media":"0xf8"{t}}}"#
        );
        mkfs_fat(dev, &crate::json::parse(&c).unwrap()).join(" ")
    };
    let g = |t: u64, dev: &str| {
        let f = fat(Some(t), dev);
        let w: Vec<&str> = f.split(' ').collect();
        w.iter()
            .position(|&x| x == "-g")
            .map(|i| w[i + 1].to_string())
    };
    assert_eq!(
        fat(Some(1_048_572), "/dev/nvme0n1p1"),
        "mkfs.fat -F 32 -i 1234ABCD -S 512 -s 8 -f 2 -R 32 -h 2048 -g 32/63 -M 0xf8 /dev/nvme0n1p1"
    );
    // 63-sector tracks on NVMe: mkfs.fat's heads for the size where its
    // table has 63 sectors to a track (256 MiB to 4032 MiB), else 255.
    assert_eq!(g(1_048_572, "/dev/nvme1n1p3").as_deref(), Some("32/63")); // 512 MiB
    assert_eq!(g(614_376, "/dev/nvme0n1p1").as_deref(), Some("16/63")); // 300 MiB
    assert_eq!(g(32_760, "/dev/nvme0n1p1").as_deref(), Some("255/63")); // 16 MiB
    assert_eq!(g(16_777_152, "/dev/nvme0n1p1").as_deref(), Some("255/63")); // 8 GiB
    assert_eq!(
        g(1_050_624 / 2016 * 2016, "/dev/nvme0n1p1").as_deref(),
        Some("32/63")
    ); // whole 32- and 63-sector tracks
    // Elsewhere, as before: no -g, the target's own geometry.
    for dev in [
        "/dev/sdq1",
        "/dev/vdb1",
        "/dev/md127",
        "/dev/mapper/nvme0n1p1",
        "/dev/nvme-fabrics",
    ] {
        assert_eq!(g(1_048_572, dev), None, "{dev}");
    }
    // No count: nothing on any target.
    assert!(!fat(None, "/dev/nvme0n1p1").contains(" -g "));
    // Part 63-sector tracks: the same -g on NVMe as on any other target.
    for t in [32_768_u64, 1_048_576, 1_000_005] {
        assert_eq!(g(t, "/dev/nvme0n1p1"), g(t, "/dev/sdq1"), "{t}");
        assert!(g(t, "/dev/nvme0n1p1").is_some(), "{t}");
    }
    // What mkfs.fat makes of the partition: whole tracks of the -g's sectors
    // (or 32, the NVMe's, with none), the source's count when it is told 63.
    for (t, part) in [
        (1_048_572_u64, 1_048_576_u64),
        (614_376, 614_400),
        (32_760, 32_768),
    ] {
        let spt: u64 = g(t, "/dev/nvme0n1p1")
            .unwrap()
            .split_once('/')
            .unwrap()
            .1
            .parse()
            .unwrap();
        assert_eq!(part / spt * spt, t, "{t}");
        assert_ne!(part / 32 * 32, t, "{t}: without -g it fills the partition");
    }
}

/// The review of F5 (2026-12-16): a dump that has the source FAT's own
/// geometry (its boot sector's heads and sectors per track) gives mkfs.fat
/// that, on every target (NVMe, eMMC, virtio, SCSI alike), so the FAT has
/// the source's sector count and boot sector whatever the target reports.
/// A count that isn't whole tracks of it (made by another tool) keeps the
/// count: the source's heads, the sectors per track the older rule picks.
/// An older dump, without them: as before.
#[test]
fn mkfs_fat_takes_the_sources_geometry() {
    let fat = |total: u64, geo: Option<(u64, u64)>, dev: &str| {
        let g = geo.map_or(String::new(), |(h, s)| {
            format!(r#","heads":{h},"sectors_per_track":{s}"#)
        });
        let c = format!(
            r#"{{"fat_bits":32,"uuid":"1234-ABCD","bytes_per_sector":512,"sectors_per_cluster":8,"fats":2,"fat_sectors":1024,"reserved_sectors":32,"hidden_sectors":2048,"media":"0xf8","total_sectors":{total}{g}}}"#
        );
        mkfs_fat(dev, &crate::json::parse(&c).unwrap()).join(" ")
    };
    let g = |total: u64, geo: Option<(u64, u64)>, dev: &str| {
        let f = fat(total, geo, dev);
        let w: Vec<&str> = f.split(' ').collect();
        w.iter()
            .position(|&x| x == "-g")
            .map(|i| w[i + 1].to_string())
    };
    let targets = [
        "/dev/nvme0n1p1",
        "/dev/mmcblk0p1",
        "/dev/vda1",
        "/dev/sdq1",
        "/dev/md127",
    ];
    assert_eq!(
        fat(1_562_589, Some((255, 63)), "/dev/mmcblk0p1"),
        "mkfs.fat -F 32 -i 1234ABCD -S 512 -s 8 -f 2 -R 32 -h 2048 -g 255/63 -M 0xf8 /dev/mmcblk0p1"
    );
    for dev in targets {
        // ubuntu26-luks's ESP (a QEMU disk's, 255/63), on any target.
        assert_eq!(
            g(1_562_589, Some((255, 63)), dev).as_deref(),
            Some("255/63"),
            "{dev}"
        );
        // 63-sector tracks with another tool's heads.
        assert_eq!(
            g(614_376, Some((16, 63)), dev).as_deref(),
            Some("16/63"),
            "{dev}"
        );
        // Made on an NVMe disk (64/32): whole 32-sector tracks, the
        // partition's whole MiB, and so on another target too.
        assert_eq!(
            g(1_562_624, Some((64, 32)), dev).as_deref(),
            Some("64/32"),
            "{dev}"
        );
        // An eMMC's or an SD card's (4/16).
        assert_eq!(
            g(524_288, Some((4, 16)), dev).as_deref(),
            Some("4/16"),
            "{dev}"
        );
        // Not whole tracks of its own geometry (no mkfs.fat's): its count
        // kept, its heads with the sectors per track the old rule picks.
        assert_eq!(
            g(1_000_005, Some((255, 63)), dev).as_deref(),
            Some("255/15"),
            "{dev}"
        );
        assert_eq!(
            g(1_048_572, Some((128, 32)), dev).as_deref(),
            Some("128/63"),
            "{dev}"
        );
        // A zero geometry is none: as an older dump.
        assert_eq!(
            g(1_048_572, Some((0, 0)), dev),
            g(1_048_572, None, dev),
            "{dev}"
        );
        assert_eq!(g(32_768, Some((0, 63)), dev), g(32_768, None, dev), "{dev}");
    }
    // What mkfs.fat makes of the partition (whole tracks of the -g's
    // sectors): the source's count wherever the source's count is whole
    // tracks of its own geometry.
    for (t, geo, part) in [
        (1_562_589_u64, (255, 63), 1_562_624_u64),
        (1_562_624, (64, 32), 1_562_624),
        (614_376, (16, 63), 614_400),
    ] {
        for dev in targets {
            let spt: u64 = g(t, Some(geo), dev)
                .unwrap()
                .split_once('/')
                .unwrap()
                .1
                .parse()
                .unwrap();
            assert_eq!(part / spt * spt, t, "{t} {dev}");
        }
    }
    // An older dump (no heads, no sectors per track): as before, no -g for
    // whole 63-sector tracks but on NVMe.
    assert_eq!(
        g(1_562_589, None, "/dev/nvme0n1p1").as_deref(),
        Some("32/63")
    );
    for dev in ["/dev/mmcblk0p1", "/dev/vda1", "/dev/sdq1"] {
        assert_eq!(g(1_562_589, None, dev), None, "{dev}");
        assert_eq!(g(32_768, None, dev).as_deref(), Some("2/32"), "{dev}");
    }
}

/// HoltTest2 holt:pclinuxos (2026-12-17): PCLinuxOS's ESP (dosfstools
/// 3.0.28's, unaligned: 571 FAT sectors, 8 to a cluster) has 16/63 and
/// 585728 sectors, no whole 63-sector tracks.  It takes `-a`, and with it
/// mkfs.fat 4.2 rounds nothing to whole tracks, so it is told the source's
/// 16/63 (not 16/32): the source's count and boot sector alike.
#[test]
fn mkfs_fat_unaligned_takes_the_sources_geometry() {
    let c = r#"{"fat_bits":32,"uuid":"A99C-C32B","bytes_per_sector":512,"sectors_per_cluster":8,"fats":2,"fat_sectors":571,"reserved_sectors":32,"hidden_sectors":4096,"media":"0xf8","total_sectors":585728,"heads":16,"sectors_per_track":63}"#;
    for dev in ["/dev/vdb1", "/dev/nvme0n1p1", "/dev/mmcblk0p1", "/dev/sdq1"] {
        assert_eq!(
            mkfs_fat(dev, &crate::json::parse(c).unwrap()).join(" "),
            format!(
                "mkfs.fat -a -F 32 -i A99CC32B -S 512 -s 8 -f 2 -R 32 -h 4096 -g 16/63 -M 0xf8 {dev}"
            )
        );
    }
    // Aligned (its FAT whole clusters), the same count isn't whole tracks
    // of 63 and mkfs.fat would round it down: as before, 16/32.
    let aligned = c.replace(r#""fat_sectors":571"#, r#""fat_sectors":576"#);
    assert_eq!(
        mkfs_fat("/dev/vdb1", &crate::json::parse(&aligned).unwrap()).join(" "),
        "mkfs.fat -F 32 -i A99CC32B -S 512 -s 8 -f 2 -R 32 -h 4096 -g 16/32 -M 0xf8 /dev/vdb1"
    );
}

/// The review of the whole-disk FAT (V1, 2026-12-23): a FAT on a whole disk
/// is told its size in KiB, and mkfs.fat 4.2 adds the disk's own odd
/// 512-byte sector to it (and, without `-a`, rounds down to whole tracks),
/// so the size it is told comes out as the source's `total_sectors` on
/// that disk, never past it.  Rounded up (as before), a FAT of 1000003
/// sectors made with `-a` came out 1000005 on a disk of 1000003.  Where no
/// size can give the count, the plan says so.  The sizes and what
/// dosfstools 4.2 makes of them were checked on image files on Bigfoot.
#[test]
fn mkfs_fat_on_a_whole_disk_has_the_sources_count() {
    let kib = |total: u64, fat: u64, geo: &str, disk: Option<u64>| {
        let c = format!(
            r#"{{"fat_bits":32,"bytes_per_sector":512,"sectors_per_cluster":8,"fats":2,"fat_sectors":{fat},"reserved_sectors":32,"hidden_sectors":0,"total_sectors":{total}{geo},"mbr":{{"disk_signature":"5a3cf017","entries":[]}}}}"#
        );
        let c = crate::json::parse(&c).unwrap();
        mkfs_fat_on("/dev/sdr", &c, disk.map(|d| d * 512)).map(|a| {
            assert_eq!(a[..2], ["mkfs.fat", "-I"], "{a:?}");
            let at = a.iter().position(|x| x == "/dev/sdr").unwrap();
            assert_eq!(a.len(), at + 2, "{a:?}");
            a[at + 1].parse::<u64>().unwrap()
        })
    };
    let geo = r#","heads":16,"sectors_per_track":63"#;
    // Unaligned (-a, its FAT no whole clusters): nothing rounded.  1000003
    // sectors: 500001 KiB and the disk's odd sector, on a disk with one.
    for disk in [None, Some(1_000_003), Some(2_000_001)] {
        assert_eq!(kib(1_000_003, 1023, geo, disk), Ok(500_001), "{disk:?}");
    }
    assert_eq!(kib(1_000_004, 1023, geo, Some(2_000_000)), Ok(500_002));
    // On a disk with no odd sector it is 1000002 or 1000004, never 1000003.
    let e = kib(1_000_003, 1023, geo, Some(2_000_000)).unwrap_err();
    assert!(e.contains("1000002 or 1000004 sectors, not 1000003"), "{e}");
    assert!(kib(1_000_004, 1023, geo, Some(2_000_001)).is_err());
    // Aligned, of whole 63-sector tracks: one sector more where the disk
    // has no odd one, which mkfs.fat rounds off again.
    assert_eq!(kib(999_999, 1024, geo, Some(999_999)), Ok(499_999));
    assert_eq!(kib(999_999, 1024, geo, Some(2_000_000)), Ok(500_000));
    assert_eq!(kib(999_999, 1024, geo, Some(2_000_001)), Ok(499_999));
    // A prime count, no geometry in the dump: 1 sector to a track, which
    // rounds nothing off.
    assert_eq!(kib(1_000_003, 1024, "", Some(1_000_003)), Ok(500_001));
    assert!(kib(1_000_003, 1024, "", Some(2_000_000)).is_err());
    // A disk smaller than the FAT.
    assert!(kib(1_000_003, 1023, geo, Some(999_999)).is_err());
    // A FAT in a partition is told no size.
    let part = r#"{"fat_bits":32,"bytes_per_sector":512,"sectors_per_cluster":8,"fat_sectors":1023,"total_sectors":1000003}"#;
    let a = mkfs_fat_on(
        "/dev/sdr1",
        &crate::json::parse(part).unwrap(),
        Some(1 << 40),
    )
    .unwrap();
    assert_eq!(a.last().map(String::as_str), Some("/dev/sdr1"));
}

/// OG4 C-LOAD (H7-09's -M, Linux): a FAT's media byte other than 0xf8 goes
/// to mkfs.fat as the source's, in the spellings dump writes (0x-hex text,
/// as the corpus's three 0xf0 BSD ESPs have it) and as a plain number.
#[test]
fn mkfs_fat_keeps_a_non_default_media_byte() {
    let m = |media: &str| {
        let c = format!(
            r#"{{"fat_bits":32,"uuid":"A99C-C32B","bytes_per_sector":512,"sectors_per_cluster":8,"fats":2,"reserved_sectors":32,"hidden_sectors":2048{media}}}"#
        );
        mkfs_fat("/dev/sdq1", &crate::json::parse(&c).unwrap()).join(" ")
    };
    let base = "mkfs.fat -F 32 -i A99CC32B -S 512 -s 8 -f 2 -R 32 -h 2048";
    for (media, flag) in [
        (r#","media":"0xf0""#, " -M 0xf0"),
        (r#","media":"0xf9""#, " -M 0xf9"),
        (r#","media":"0xff""#, " -M 0xff"),
        (r#","media":"0xf8""#, " -M 0xf8"),
        // A number is the byte as well.
        (r#","media":240"#, " -M 0xf0"),
        (r#","media":"240""#, " -M 0xf0"),
    ] {
        assert_eq!(m(media), format!("{base}{flag} /dev/sdq1"), "{media}");
    }
    // Malformed values keep today's behaviour (documented, not changed):
    // whatever `get_u64_lenient` reads is passed on as two hex digits or
    // more, a media byte mkfs.fat itself refuses outside 0xf0 and
    // 0xf8..=0xff ("0x1" is -M 0x01, 1000 is -M 0x3e8), and what it
    // doesn't read (bare hex "f0", "0xzz", "", a negative, a fraction,
    // none) gives no -M, so mkfs.fat's own 0xf8.
    for (media, flag) in [
        (r#","media":"0x1""#, " -M 0x01"),
        (r#","media":1"#, " -M 0x01"),
        (r#","media":1000"#, " -M 0x3e8"),
        (r#","media":"f0""#, ""),
        (r#","media":"0xzz""#, ""),
        (r#","media":"""#, ""),
        (r#","media":-16"#, ""),
        (r#","media":240.5"#, ""),
        (r#","media":null"#, ""),
        ("", ""),
    ] {
        assert_eq!(m(media), format!("{base}{flag} /dev/sdq1"), "{media}");
    }
}

/// OG4 C-LOAD: an ESP the dump keeps as its bytes (`esp_image`: alpinebsd's,
/// media 0xf0) is written whole with the partition table, its BPB's media
/// byte with it, so no mkfs.fat or newfs_msdos runs on it and nothing
/// else in the plan names the byte.
#[test]
fn an_imaged_esp_keeps_its_media_byte_and_is_never_formatted() {
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/alpinebsd/src.json"
    ))
    .unwrap();
    assert!(
        j.contains(r#""media": "0xf0""#) && j.contains(r#""esp_image""#),
        "the corpus changed"
    );
    let l = Layout::from_json(crate::json::parse(&j).unwrap()).unwrap();
    let o = match crate::load::parse_args(&["l.json".to_string()]).unwrap() {
        crate::load::Parsed::Run(o) => o,
        _ => unreachable!(),
    };
    let b = build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("ld0".into(), "sdq".into())],
            ..Mapping::default()
        },
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let all: String = [
        Stage::Partition,
        Stage::Assemble,
        Stage::Format,
        Stage::Mount,
        Stage::Boot,
    ]
    .iter()
    .map(|st| text(b.stage(*st)))
    .collect();
    for mkfs in [
        "mkfs.fat",
        "mkfs.vfat",
        "newfs_msdos",
        "mkdosfs",
        " -M 0x",
        " -m 0x",
    ] {
        assert!(!all.contains(mkfs), "{mkfs}: {all}");
    }
    assert!(
        text(b.stage(Stage::Partition)).contains(" write-table "),
        "{all}"
    );
    assert!(
        b.notes
            .iter()
            .any(|n| n == "dk0: the ESP, written as the source's with the partition table"),
        "{:?}",
        b.notes
    );
}

/// FAT's local-time stamps (`BackShot1` artix-20261123-102328: Artix's
/// hwclock --systz left `sys_tz` at -60, and boot/intel-ucode.img came
/// back an hour early): the dump's `sys_tz` as `time_offset`=, or the
/// source mount's own `tz=/time_offset`=, never over fstab's own.
#[test]
fn fat_time_options() {
    assert_eq!(fat_time_option("defaults", None, None), None);
    assert_eq!(
        fat_time_option("defaults", None, Some(0)).as_deref(),
        Some("tz=UTC")
    );
    assert_eq!(
        fat_time_option("umask=0077", None, Some(-60)).as_deref(),
        Some("time_offset=60")
    );
    assert_eq!(
        fat_time_option(
            "defaults",
            Some("rw,relatime,rw,fmask=0022,dmask=0022,codepage=437"),
            Some(300)
        )
        .as_deref(),
        Some("time_offset=-300")
    );
    assert_eq!(
        fat_time_option(
            "defaults",
            Some("rw,relatime,rw,fmask=0022,tz=UTC,errors=remount-ro"),
            Some(-60)
        )
        .as_deref(),
        Some("tz=UTC")
    );
    assert_eq!(
        fat_time_option(
            "defaults",
            Some("rw,relatime,rw,time_offset=-120,errors=remount-ro"),
            None
        )
        .as_deref(),
        Some("time_offset=-120")
    );
    assert_eq!(
        fat_time_option("umask=0077,tz=UTC", Some("rw,tz=UTC"), Some(-60)),
        None
    );
    assert_eq!(fat_time_option("time_offset=30", None, Some(-60)), None);
    // More than a day: vfat would refuse the mount.
    assert_eq!(fat_time_option("defaults", None, Some(-1500)), None);

    // fstab's type for /boot, the source's running /boot's fstype.
    let plan_ty = |ty: &str, live_ty: &str, sys_tz: Option<i64>, live: &str| {
        let mut j = sample::bios_mbr()
            .replace(r#""file": "/boot", "type": "ext4", "options": "defaults""#, &format!(r#""file": "/boot", "type": "{ty}", "options": "umask=0077""#))
            .replace(r#""mounts": [],"#, &format!(r#""mounts": [{{"target": "/boot", "source": "/dev/vda1", "fstype": "{live_ty}", "root": "/", "options": "rw,relatime", "super_options": "{live}"}}],"#));
        if let Some(m) = sys_tz {
            j = j.replace(
                r#""crypttab": null,"#,
                &format!(r#""crypttab": null, "sys_tz_minuteswest": {m},"#),
            );
        }
        let b = built_from(&j, &[]);
        let c = b
            .stage(Stage::Mount)
            .iter()
            .find(|c| {
                c.argv.first().map(String::as_str) == Some("mount")
                    && c.argv.last().map(String::as_str) == Some("/mnt/bko-target/boot")
            })
            .cloned()
            .expect("the /boot mount");
        (c.argv[2..5].join(" "), c.why.unwrap_or_default())
    };
    let plan = |sys_tz: Option<i64>, live: &str| plan_ty("vfat", "vfat", sys_tz, live);
    let plain = "rw,fmask=0022,dmask=0022,codepage=437,iocharset=ascii,shortname=mixed,utf8,errors=remount-ro";
    assert_eq!(plan(None, plain).0, "vfat -o umask=0077");
    let (o, why) = plan(Some(0), plain);
    assert_eq!(o, "vfat -o umask=0077,tz=UTC");
    assert!(
        why.contains("whatever the rescue's kernel time zone"),
        "{why}"
    );
    let (o, why) = plan(Some(-60), plain);
    assert_eq!(o, "vfat -o umask=0077,time_offset=60");
    assert!(why.contains("sys_tz tz_minuteswest -60"), "{why}");
    assert_eq!(
        plan(Some(300), plain).0,
        "vfat -o umask=0077,time_offset=-300"
    );
    let (o, why) = plan(Some(-60), "rw,fmask=0022,tz=UTC");
    assert_eq!(o, "vfat -o umask=0077,tz=UTC");
    assert!(why.contains("as the source's /boot was mounted"), "{why}");
    assert_eq!(
        plan(None, "rw,time_offset=120").0,
        "vfat -o umask=0077,time_offset=120"
    );
    // fstab's auto: by what the source had mounted there.
    assert_eq!(
        plan_ty("auto", "vfat", Some(-60), plain).0,
        "auto -o umask=0077,time_offset=60"
    );
    assert_eq!(
        plan_ty("auto", "ext4", Some(-60), "rw").0,
        "auto -o umask=0077"
    );
    assert_eq!(
        plan_ty("ext4", "ext4", Some(-60), "rw").0,
        "ext4 -o umask=0077"
    );
}
