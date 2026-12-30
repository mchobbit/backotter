//! Tests of commands/format.rs.

use super::{
    at_mut, built, built_from, corpus_json, fakes, run_script, swapped, text, unread_opts,
};
use crate::json::Value;
use crate::load::commands::cmd::Cmd;
use crate::load::commands::names::{num, s};
use crate::load::commands::{Built, build};
use crate::load::layout::{Layout, sample};
use crate::load::target::Mapping;
use crate::load::{RUN_DIR, Stage};

/// Audit 2026-12-14 fit-3: a filesystem smaller than its partition (`btrfs
/// filesystem resize -8G /`, or one mkfs was given a size) isn't made filling
/// it: its mkfs, or a step after it, is given the dump's size.
#[test]
#[ignore = "fit-3: a filesystem smaller than its partition is made filling it"]
fn a_filesystem_smaller_than_its_partition_is_made_at_its_size() {
    let mut wrong = vec![];
    // (the corpus dump, the filesystem, its mkfs, the dump's figures as they
    // are and made smaller, the smaller size in bytes)
    let cases: [(&str, &str, &str, &[(&str, &str)], u64); 3] = [
        (
            "microos",
            "btrfs",
            "mkfs.btrfs",
            &[("25745666048", "17155731456")],
            17_155_731_456,
        ),
        (
            "aerynos",
            "FAT",
            "mkfs.fat",
            &[
                (r#""total_sectors": 2097144"#, r#""total_sectors": 1048572"#),
                (r#""size_bytes": 1073737728"#, r#""size_bytes": 536868864"#),
            ],
            536_868_864,
        ),
        (
            "aerynos",
            "f2fs",
            "mkfs.f2fs",
            &[
                (r#""blocks": 3407360"#, r#""blocks": 2097152"#),
                (
                    r#""size_bytes": 13956546560"#,
                    r#""size_bytes": 8589934592"#,
                ),
            ],
            8_589_934_592,
        ),
    ];
    for (corpus, what, mkfs, smaller, bytes) in cases {
        let mut j = std::fs::read_to_string(format!(
            "{}/tests/corpus/{corpus}/src.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        for (from, to) in smaller {
            assert!(j.contains(from), "{corpus}: {from}");
            j = j.replace(from, to);
        }
        let b = built_from(&j, &[]);
        assert!(b.problems.is_empty(), "{what}: {:?}", b.problems);
        let after: Vec<&Cmd> = [Stage::Format, Stage::Mount, Stage::Restore, Stage::Boot]
            .iter()
            .flat_map(|&s| b.stage(s))
            .collect();
        let made = after
            .iter()
            .find(|c| c.argv.first().is_some_and(|a| a == mkfs))
            .unwrap_or_else(|| panic!("{what}: no {mkfs}"));
        // The size as bytes, KiB (mkfs.fat's blocks), 512-byte or 4 KiB
        // sectors (mkfs.f2fs's), bare, with K, or as --byte-count=N.
        let sizes: Vec<String> = [bytes, bytes / 1024, bytes / 512, bytes / 4096]
            .iter()
            .map(u64::to_string)
            .chain([format!("{}K", bytes / 1024)])
            .collect();
        let given = after.iter().flat_map(|c| &c.argv).any(|a| {
            let a = a.strip_prefix("--byte-count=").unwrap_or(a);
            sizes.iter().any(|s| s == a)
        });
        if !given {
            wrong.push(format!(
                "{what} of {bytes} bytes, smaller than its partition: nothing gives it that size: {}",
                made.shell().trim_end()
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// OG4 C-LOAD (4Kn): debian13-stack's two disks (ESP, md raid1 /boot, md
/// raid1 under LUKS2 under LVM: ext4, xfs, swap) as a 4Kn machine has
/// them: 4096-byte logical sectors on the disks, the arrays and the
/// mappings, every LBA a disk's in 4096-byte units (the corpus's divided by
/// 8), the ESP's FAT of 4096-byte sectors, LUKS2's segment and XFS's
/// sectors 4096.  What load makes matches: sfdisk's sector-size and
/// 4096-unit starts, the zeroing in 4096-byte blocks, mkfs.fat -S 4096 with
/// its start in those sectors, LUKS2 --sector-size=4096 (its --offset in
/// cryptsetup's 512-byte units, as always), mdadm's data offset in bytes,
/// LVM's pe_start in LVM's 512-byte units, mkfs.xfs -s size=4096, and
/// mke2fs's, mkswap's own sizes, none of them in 512-byte counts.
#[test]
fn a_4kn_layout_makes_what_the_source_had() {
    fn set<S: AsRef<str>>(v: &mut Value, path: &[S], to: Value) {
        let Some((k, rest)) = path.split_first() else {
            *v = to;
            return;
        };
        let k = k.as_ref();
        match v {
            Value::Arr(a) => set(&mut a[k.parse::<usize>().unwrap()], rest, to),
            Value::Obj(o) => match o.iter_mut().find(|(n, _)| n == k) {
                Some((_, x)) => set(x, rest, to),
                None => {
                    o.push((k.to_string(), Value::Null));
                    set(&mut o.last_mut().unwrap().1, rest, to);
                }
            },
            _ => panic!("no {k}"),
        }
    }
    let j = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/corpus/debian13-stack/src.json"
    ))
    .unwrap();
    let mut v = crate::json::parse(&j).unwrap();
    let total = 12 * (1u64 << 30) / 4096;
    for d in 0..2 {
        let ds = d.to_string();
        let disk = |k: &[&str]| -> Vec<String> {
            ["storage", "disks", ds.as_str()]
                .iter()
                .chain(k)
                .map(ToString::to_string)
                .collect()
        };
        set(&mut v, &disk(&["logical_sector_size"]), 4096u64.into());
        set(&mut v, &disk(&["physical_sector_size"]), 4096u64.into());
        for (k, x) in [
            ("sector_size", 4096),
            ("first_usable_lba", 256),
            ("last_usable_lba", total - 6),
            ("backup_lba", total - 1),
        ] {
            set(&mut v, &disk(&["partition_table", k]), x.into());
        }
        set(
            &mut v,
            &disk(&[
                "partition_table",
                "protective_mbr",
                "entries",
                "0",
                "sectors",
            ]),
            (total - 1).into(),
        );
        for p in 0..3 {
            let ps = p.to_string();
            let at = |k: &str| disk(&["partitions", ps.as_str(), k]);
            let n = |k: &str| {
                let p = at(k);
                let p: Vec<&str> = p.iter().map(String::as_str).collect();
                v.at(&p).and_then(Value::as_u64).unwrap()
            };
            let (start, sectors) = (n("start_lba") / 8, n("sectors") / 8);
            set(&mut v, &at("start_lba"), start.into());
            set(&mut v, &at("sectors"), sectors.into());
            set(&mut v, &at("end_lba"), (start + sectors - 1).into());
        }
        // The ESP's FAT32 as mkfs.fat makes it on 4096-byte sectors: one a
        // cluster, its sector counts an eighth, its start in them, its size
        // whole 63-sector tracks of them (the corpus's debian13-4kn: 2080
        // tracks of its 131072-sector partition).
        let esp = |k: &str| disk(&["partitions", "0", "content", k]);
        for (k, x) in [
            ("bytes_per_sector", 4096u64),
            ("sectors_per_cluster", 1),
            ("fat_sectors", 128),
            ("total_sectors", 131_040),
            ("hidden_sectors", 256),
        ] {
            set(&mut v, &esp(k), x.into());
        }
    }
    for m in 0..2 {
        set(
            &mut v,
            &[
                "storage",
                "md_arrays",
                m.to_string().as_str(),
                "logical_sector_size",
            ],
            4096u64.into(),
        );
        set(
            &mut v,
            &[
                "storage",
                "md_arrays",
                m.to_string().as_str(),
                "physical_sector_size",
            ],
            4096u64.into(),
        );
    }
    set(
        &mut v,
        &[
            "storage",
            "md_arrays",
            "1",
            "content",
            "segments",
            "0",
            "sector_size",
        ],
        4096u64.into(),
    );
    for d in 0..4 {
        set(
            &mut v,
            &[
                "storage",
                "dm_devices",
                d.to_string().as_str(),
                "logical_sector_size",
            ],
            4096u64.into(),
        );
    }
    set(
        &mut v,
        &["storage", "dm_devices", "2", "content", "sector_size"],
        4096u64.into(),
    );
    let l = Layout::from_json(v).unwrap();
    assert_eq!(
        (l.disks[0].sector_size, l.disks[0].parts[0].start_lba),
        (4096, 256)
    );
    let o = match crate::load::parse_args(&["l.json".to_string()]).unwrap() {
        crate::load::Parsed::Run(o) => o,
        _ => unreachable!(),
    };
    let b = build(
        &l,
        &o,
        &Mapping {
            pairs: vec![("vda".into(), "sdq".into()), ("vdb".into(), "sdr".into())],
            ..Mapping::default()
        },
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let part = text(b.stage(Stage::Partition));
    let asm = text(b.stage(Stage::Assemble));
    let fmt = text(b.stage(Stage::Format));
    for want in [
        "sector-size: 4096\n",
        "first-lba: 256\n",
        &format!("last-lba: {}\n", total - 6),
        "/dev/sdq1 : start=256, size=131072, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B",
        "/dev/sdq2 : start=131328, size=262144, ",
        "/dev/sdq3 : start=393472, size=2752000, ",
        "/dev/sdr3 : start=393472, size=2752000, ",
        // The zeroing: 4 MiB is 1024 of its sectors, 1 MiB 256.
        "(blocks of 4096 bytes, at their start= sectors)",
        "dd if=/dev/zero of=/dev/sdq bs=4096 seek=256 count=1024 conv=fsync\n",
        "dd if=/dev/zero of=/dev/sdq bs=4096 seek=131072 count=256 conv=fsync\n",
    ] {
        assert!(part.contains(want), "{want}\n{part}");
    }
    assert!(!part.contains("bs=512 seek=2048 "), "{part}");
    for want in [
        "--data-offset=2048K --bitmap=none /dev/sdq2 /dev/sdr2\n",
        "--data-offset=9216K --bitmap=none /dev/sdq3 /dev/sdr3\n",
        "cryptsetup luksFormat --batch-mode --type=luks2 --cipher=aes-xts-plain64 --key-size=512 --sector-size=4096 --offset=32768 ",
        "\t\t\tpe_start = 2048\n",
    ] {
        assert!(asm.contains(want), "{want}\n{asm}");
    }
    for want in [
        "mkfs.fat -F 32 -i BC000001 -S 4096 -s 1 -f 2 -R 32 -h 256 -M 0xf8 /dev/sdq1\n",
        "mkfs.fat -F 32 -i BC000002 -S 4096 -s 1 -f 2 -R 32 -h 256 -M 0xf8 /dev/sdr1\n",
        " -b 4096 -I 256 -N 65408 -g 32768 ",
        " -b size=4096 -s size=4096 -d size=2147483648,agsize=536870912 ",
        "mkswap -U bc000000-0000-4000-8000-000000000015 --pagesize 4096 /dev/mapper/host--1--vg-swap_1\n",
    ] {
        assert!(fmt.contains(want), "{want}\n{fmt}");
    }
    assert!(
        !fmt.contains(" -S 512 ") && !fmt.contains("-s size=512 "),
        "{fmt}"
    );
}

#[test]
fn filesystems() {
    let b = built(&[]);
    let t = text(b.stage(Stage::Format));
    assert!(t.contains("mke2fs -F -q -t ext4 -O none,has_journal,ext_attr,resize_inode,dir_index,filetype,extent,64bit,flex_bg,sparse_super,large_file,huge_file,dir_nlink,extra_isize,metadata_csum -U 0b0e2c6e-1111-4222-8333-444455556666"), "{t}");
    assert!(!t.contains("needs_recovery"));
    assert!(
        t.contains("-E hash_seed=9a6c1c0e-aaaa-4bbb-8ccc-dddddddddddd /dev/vdb1"),
        "{t}"
    );
    assert!(t.contains("tune2fs -r 12211 /dev/vdb1\n"), "{t}");
    assert!(!t.contains(" -m 5"), "{t}");
    assert!(
        t.contains("mkswap -U 5e5e5e5e-0000-4000-8000-000000000002 --pagesize 4096 /dev/vdb2"),
        "{t}"
    );
    assert!(t.contains("mkfs.btrfs -f -O extref,skinny-metadata,no-holes,^raid56,^raid1c34,^zoned,^squota,free-space-tree,block-group-tree -U b7b7b7b7-0000-4000-8000-000000000003 --csum crc32c -n 16384 -s 4096 -d single -m dup /dev/vdb3"), "{t}");
    assert!(
        t.contains(&format!(
            "btrfs subvolume create {RUN_DIR}/btrfs/b7b7b7b7-0000-4000-8000-000000000003/@rootfs"
        )),
        "{t}"
    );
    assert!(t.contains(&format!("btrfs property set {RUN_DIR}/btrfs/b7b7b7b7-0000-4000-8000-000000000003/@rootfs compression zstd")), "{t}");
    assert!(b.problems.is_empty(), "{:?}", b.problems);
}

/// The sample's swap as Ubuntu's installer encrypts it (26.10, ZFS +
/// encryption): plain dm-crypt dm-0 on vda2, which holds no header, and
/// crypttab's `dm_crypt-0 PARTUUID=... /dev/urandom ...,plain,swap`,
/// fstab naming the mapping.  crypttab makes it at every boot with a
/// random key and mkswaps it: load makes the partition and nothing on
/// it, adds no keyslot, and notes it.  With a real key file it stays a
/// Problem, as does a LUKS one's `swap` option (no PLAIN).
#[test]
fn plain_dm_crypt_swap_with_a_random_key_is_left_to_crypttab() {
    let layout = |key: &str, crypt_type: &str| {
        sample::bios_mbr()
            .replace(
                r#""content": {"type": "swap", "usage": "other", "uuid": "5e5e5e5e-0000-4000-8000-000000000002", "label": null, "page_size": 4096}"#,
                r#""content": null"#,
            )
            .replace(
                r#""dm_devices": []"#,
                &format!(
                    r#""dm_devices": [{{"name": "dm-0", "kind": "dm", "size_bytes": 1999634432, "slaves": ["vda2"], "holders": [],
                            "content": {{"type": "swap", "usage": "other", "uuid": "de0ff632-a412-4f03-bc76-41b6f2566ced", "label": "dm_crypt-0", "version": "1"}},
                            "dm": {{"dm_name": "dm_crypt-0", "dm_uuid": "CRYPT-{crypt_type}-dm_crypt-0", "mapper_path": "/dev/mapper/dm_crypt-0", "target": "crypt", "crypt_type": "{crypt_type}"}}}}]"#
                ),
            )
            .replace(
                r#"{"spec": "UUID=5e5e5e5e-0000-4000-8000-000000000002", "file": "none", "type": "swap", "options": "sw", "freq": 0, "passno": 0, "resolves_to": "vda2"}"#,
                r#"{"spec": "/dev/disk/by-id/dm-uuid-CRYPT-PLAIN-dm_crypt-0", "file": "none", "type": "swap", "options": "sw", "freq": 0, "passno": 0, "resolves_to": "dm-0"}"#,
            )
            .replace(
                r#""crypttab": null"#,
                &format!(r#""crypttab": [{{"name": "dm_crypt-0", "device": "/dev/vda2", "key_file": "{key}", "options": ["cipher=aes-cbc-essiv:sha256", "initramfs", "plain", "size=256", "swap"], "resolves_to": "vda2"}}]"#),
            )
    };
    let j = layout("/dev/urandom", "PLAIN");
    assert!(
        j.contains("CRYPT-PLAIN")
            && j.contains("\"resolves_to\": \"dm-0\"")
            && j.contains("\"content\": null")
    );
    let b = built_from(&j, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let all: String = b.stages.iter().map(|(_, c)| text(c)).collect();
    assert!(
        !all.contains("cryptsetup") && !all.contains("dm_crypt-0") && !all.contains("mkswap"),
        "{all}"
    );
    assert!(b.notes.iter().any(|n| n
        == "dm-0 (dm_crypt-0): plain dm-crypt that crypttab makes at every boot with a random key from /dev/urandom (swap): nothing is made on vda2 but the partition (its ends zeroed, as every new partition's); the restored system's crypttab makes it at its first boot"), "{:?}", b.notes);
    let part = text(b.stage(Stage::Partition));
    assert!(
        part.contains("vda2: its first 4 MiB and its last 1 MiB"),
        "{part}"
    );
    // A name device-mapper escapes: crypttab's line as it is written, the
    // mapping's name as the kernel has it.
    let escaped = swapped(
        &j,
        r#""crypttab": [{"name": "dm_crypt-0""#,
        r#""crypttab": [{"name": "\u00e9change""#,
    )
    .replace("dm_crypt-0", r"\\xc3\\xa9change");
    let b = built_from(&escaped, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        b.notes.iter().any(|n| n
            .starts_with("dm-0 (\u{e9}change): plain dm-crypt that crypttab makes at every boot")),
        "{:?}",
        b.notes
    );
    // A real key: plain dm-crypt load can't make.
    let b = built_from(&layout("/etc/keys/swap.key", "PLAIN"), &[]);
    assert!(b.problems.iter().any(|p| p == "dm-0: vda2 doesn't hold a LUKS header in the dump (plain dm-crypt isn't supported)"), "{:?}", b.problems);
    let b = built_from(&layout("/dev/urandom", "LUKS2"), &[]);
    assert!(
        b.problems
            .iter()
            .any(|p| p.contains("doesn't hold a LUKS header")),
        "{:?}",
        b.problems
    );
}

/// OpenRC's dmcrypt (Gentoo, Alpine) `swap=crypt-swap` with no `key=`, as
/// the stock /etc/conf.d/dmcrypt's swap example has it: dmcrypt opens it
/// with its default options `-c aes -h sha1 -d /dev/urandom`, so it is
/// the random-key plain swap above, made at every boot by the restored
/// dmcrypt.  Options of its own naming a random key file are too; ones
/// naming none (a passphrase at every boot) stay a Problem.
#[test]
fn dmcrypt_keyless_swap_is_a_random_key_plain_swap() {
    let layout = |opts: &str| {
        sample::bios_mbr()
            .replace(
                r#""content": {"type": "swap", "usage": "other", "uuid": "5e5e5e5e-0000-4000-8000-000000000002", "label": null, "page_size": 4096}"#,
                r#""content": null"#,
            )
            .replace(
                r#""dm_devices": []"#,
                r#""dm_devices": [{"name": "dm-0", "kind": "dm", "size_bytes": 1999634432, "slaves": ["vda2"], "holders": [],
                        "content": {"type": "swap", "usage": "other", "uuid": "de0ff632-a412-4f03-bc76-41b6f2566ced", "label": null, "version": "1"},
                        "dm": {"dm_name": "crypt-swap", "dm_uuid": "CRYPT-PLAIN-crypt-swap", "mapper_path": "/dev/mapper/crypt-swap", "target": "crypt", "crypt_type": "PLAIN"}}]"#,
            )
            .replace(
                r#"{"spec": "UUID=5e5e5e5e-0000-4000-8000-000000000002", "file": "none", "type": "swap", "options": "sw", "freq": 0, "passno": 0, "resolves_to": "vda2"}"#,
                r#"{"spec": "/dev/mapper/crypt-swap", "file": "none", "type": "swap", "options": "sw", "freq": 0, "passno": 0, "resolves_to": "dm-0"}"#,
            )
            .replace(
                r#""crypttab": null"#,
                &format!(r#""crypttab": null, "dmcrypt": {{"entries": [{{"name": "crypt-swap", "type": "swap", "device": "/dev/vda2", "key_file": null, "key_path": null, "key_mode": null, "key_present": null, "header": null, "loop_file": null, "remdev": null, "cryptsetup_options": {opts}, "options": ["swap"], "resolves_to": "vda2"}}], "other_lines": []}}"#),
            )
    };
    let j = layout("null");
    assert!(j.contains("\"dmcrypt\": {") && j.contains("CRYPT-PLAIN-crypt-swap"));
    let b = built_from(&j, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let all: String = b.stages.iter().map(|(_, c)| text(c)).collect();
    assert!(
        !all.contains("cryptsetup") && !all.contains("mkswap"),
        "{all}"
    );
    assert!(b.notes.iter().any(|n| n
        == "dm-0 (crypt-swap): plain dm-crypt that /etc/conf.d/dmcrypt makes at every boot with a random key from /dev/urandom (swap): nothing is made on vda2 but the partition (its ends zeroed, as every new partition's); the restored system's /etc/conf.d/dmcrypt makes it at its first boot"), "{:?}", b.notes);
    let b = built_from(
        &layout(r#""-c aes-xts-plain64 -s 512 --key-file=/dev/random""#),
        &[],
    );
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    assert!(
        b.notes
            .iter()
            .any(|n| n.contains("random key from /dev/random (swap)")),
        "{:?}",
        b.notes
    );
    // Options of its own with no key file: a passphrase, not a random key.
    let b = built_from(&layout(r#""-c aes-xts-plain64 -s 512""#), &[]);
    assert!(b.problems.iter().any(|p| p == "dm-0: vda2 doesn't hold a LUKS header in the dump (plain dm-crypt isn't supported)"), "{:?}", b.problems);
}

/// mkfs.f2fs refuses a device of over 16 TiB ("F2FS can support 16TB at
/// most!!!") unless it's told how much of it to use (QA 53): on a partition
/// `--fit` grew past that, or a whole disk that is bigger here, it is told
/// 16 TiB, the size the fit records; on a smaller one nothing, as ever.
#[test]
fn f2fs_on_a_device_of_over_16_tib() {
    use crate::load::fit::{By, Target, fit_each};
    const TIB: u64 = 1 << 40;
    let j = std::fs::read_to_string(format!(
        "{}/tests/corpus/aerynos/src.json",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let words = |b: &Built| {
        let c = b
            .stage(Stage::Format)
            .iter()
            .find(|c| c.argv.first().is_some_and(|a| a == "mkfs.f2fs"));
        c.unwrap().argv.join(" ")
    };
    let mkfs = |j: &str| words(&built_from(j, &[]));
    let as_ever = mkfs(&j);
    assert!(as_ever.ends_with(" /dev/vdb3"), "{as_ever}");
    let told = format!(
        "{} -w 512 /dev/vdb3 34359738368",
        as_ever.strip_suffix(" /dev/vdb3").unwrap()
    );
    for (disk, want, blocks) in [(16 * TIB, &as_ever, None), (18 * TIB, &told, Some(1 << 32))] {
        let to = Target {
            disk: "vda".into(),
            path: "/dev/vdb".into(),
            size_bytes: disk,
        };
        let f = fit_each(&crate::json::parse(&j).unwrap(), &[(to, By::Fill)]);
        assert!(f.problems.is_empty(), "{:?}", f.problems);
        let v = f.v.unwrap();
        assert_eq!(&mkfs(&v.compact()), want);
        let p = v.at(&["storage", "disks", "0", "partitions", "2"]).unwrap();
        assert_eq!(
            num(p.get("content").unwrap(), "blocks"),
            blocks.or(num(p, "size_bytes").map(|b| b / 4096))
        );
    }
    // The same filesystem on the whole of vda, which has no table.
    let mut v =
        crate::json::parse(&j.replace(r#""resolves_to": "vda3""#, r#""resolves_to": "vda""#))
            .unwrap();
    let c = v
        .at(&["storage", "disks", "0", "partitions", "2", "content"])
        .unwrap()
        .clone();
    let d = v.at_mut(&["storage", "disks", "0"]).unwrap();
    d.put("partition_table", Value::Null);
    d.put("partitions", Vec::<Value>::new());
    d.put("content", c);
    let l = Layout::from_json(v).unwrap();
    for (disk, want) in [(16 * TIB, &as_ever), (18 * TIB, &told)] {
        let m = Mapping {
            pairs: vec![("vda".into(), "vdb".into())],
            target_bytes: vec![("vda".into(), disk)],
            ..Mapping::default()
        };
        let b = build(&l, &unread_opts(&[]), &m);
        assert_eq!(
            words(&b),
            want.replace("/dev/vdb3", "/dev/vdb"),
            "{:?}",
            b.problems
        );
    }
}

/// The same in LUKS on a whole disk that is bigger here, or on an md array
/// of some (QA 53): each is made as big as its disks make it, not as the
/// layout has it, and mkfs.f2fs refused it with them wiped.  One that comes
/// to 16 TiB or less is made as ever.
#[test]
fn f2fs_in_luks_or_md_on_bigger_whole_disks() {
    const TIB: u64 = 1 << 40;
    const HEADER: u64 = 2 << 20;
    let read = |name: &str| {
        let j = std::fs::read_to_string(format!(
            "{}/tests/corpus/{name}/src.json",
            env!("CARGO_MANIFEST_DIR")
        ));
        crate::json::parse(&j.unwrap()).unwrap()
    };
    let part = |v: &Value, n: &str| {
        let c = v.at(&["storage", "disks", "0", "partitions", n, "content"]);
        c.unwrap().clone()
    };
    let f2fs = part(&read("aerynos"), "2");
    // Partition N of NAME's disks on the whole of each, and on them the
    // device LIST/I, with the f2fs: as big as DATA of them, less a header
    // each.  ON: each disk's slot in the array, and the size of its target.
    let words =
        |name: &str, n: &str, dev: [&str; 2], (level, data): (&str, u64), on: &[(&str, u64)]| {
            let mut v = read(name);
            let under = part(&v, n);
            let mut bytes = 0;
            let mut map = Mapping::default();
            let mut names = vec![];
            for (disk, (_, b)) in on.iter().enumerate() {
                let d = at_mut(&mut v, &["storage", "disks", &disk.to_string()]);
                d.put("partition_table", Value::Null);
                d.put("partitions", Vec::<Value>::new());
                d.put("content", under.clone());
                bytes = num(d, "size_bytes").unwrap();
                let name = s(d, "name").unwrap();
                map.pairs.push((name.clone(), format!("sd{disk}")));
                map.target_bytes.push((name.clone(), *b));
                names.push(name);
            }
            let d = at_mut(&mut v, &["storage", dev[0], dev[1]]);
            d.put("size_bytes", (bytes - HEADER) * data);
            d.put("content", f2fs.clone());
            d.put("slaves", names.clone());
            if dev[0] == "md_arrays" {
                let disks = on.iter().filter(|(slot, _)| *slot != "journal").count();
                let md = at_mut(d, &["md"]);
                md.put("level", level);
                md.put("raid_disks", disks as u64);
                for (k, (name, (slot, _))) in names.iter().zip(on).enumerate() {
                    let m = at_mut(md, &["members", &k.to_string()]);
                    m.put("device", name.as_str());
                    m.put("slot", *slot);
                }
            }
            let plan = build(&Layout::from_json(v).unwrap(), &unread_opts(&[]), &map);
            let mut cmds = plan.stage(Stage::Format).iter().map(|c| c.argv.join(" "));
            cmds.find(|c| c.starts_with("mkfs.f2fs ")).unwrap()
        };
    let luks = |b: u64| words("pearos2611", "1", ["dm_devices", "0"], ("", 1), &[("", b)]);
    let md = |name: &str, n: &str, i: &str, level: (&str, u64), on: [&[(&str, u64)]; 2]| {
        on.map(|on| words(name, n, ["md_arrays", i], level, on))
    };
    let (t8, t9, t16, t17) = (8 * TIB, 9 * TIB, 16 * TIB, 17 * TIB);
    // Each one that comes to 16 TiB or less, then one that comes to more.
    #[rustfmt::skip]
    let cases = [
        ("LUKS", [luks(t16 + HEADER), luks(t16 + HEADER + 512)]),
        ("LUKS, 20 TiB", [luks(t16), luks(20 * TIB)]),
        ("a mirror", md("debian13-stack", "2", "1", ("raid1", 1),
            [&[("0", 20 * TIB), ("1", t16)], &[("0", 20 * TIB), ("1", t17)]])),
        ("a stripe", md("debian13-stack", "2", "1", ("raid0", 2),
            [&[("0", t8), ("1", t8)], &[("0", t8), ("1", t9)]])),
        ("RAID 5", md("rocky10-raid5", "1", "1", ("raid5", 2),
            [&[("0", t9), ("1", t9), ("2", t8)], &[("0", t9), ("1", t9), ("2", t9)]])),
        ("RAID 5 and its journal", md("rocky10-raid5", "1", "1", ("raid5", 1),
            [&[("0", t16), ("1", t16), ("journal", TIB)], &[("0", t17), ("1", t17), ("journal", TIB)]])),
        ("RAID 10", md("ubuntu26-raid", "1", "0", ("raid10", 2),
            [&[("0", t8), ("1", t8), ("2", t8), ("3", t8)], &[("0", t9), ("1", t9), ("2", t9), ("3", t9)]])),
    ];
    for (what, [as_ever, more]) in cases {
        let (mkfs, dev) = as_ever.rsplit_once(' ').unwrap();
        assert!(
            dev.starts_with("/dev/") && !mkfs.contains(" -w "),
            "{what}: {as_ever}"
        );
        assert_eq!(more, format!("{mkfs} -w 512 {dev} 34359738368"), "{what}");
    }
}

/// Audit r2rerun-4: Try again and `--through` run the whole format stage
/// again over what a failed or stopped attempt left.  The datasets it made
/// are still there (the pool is assemble's), and a bare `zfs create` of one
/// fails, "dataset already exists".  Ubuntu's ZFS root: the stage run by sh
/// over a fake zfs (a list of datasets) whose create of one of them, past
/// the first, fails once.
#[test]
#[ignore = "r2rerun-4: a failed ZFS format stage cannot be run again"]
fn audit_r2rerun4_a_failed_zfs_format_stage_can_be_run_again() {
    let t = crate::testutil::TempDir::new("zfs-format-again");
    let d = t.path().display().to_string();
    let (tmp, target) = (t.path().join("tmp"), format!("{d}/target"));
    let b = built_from(&corpus_json("ubuntu26-zfs"), &["--target", &target]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let exe = std::env::current_exe().unwrap().display().to_string();
    let script = format!(
        "set -e\n{}",
        text(b.stage(Stage::Format))
            .replace(&exe, "bko-holt-fake")
            .replace(RUN_DIR, &format!("{d}/run"))
    );
    let var = "rpool/ROOT/ubuntu_atq8qv/var";
    assert!(
        script.matches("zfs create ").count() > 2 && script.contains(var),
        "{script}"
    );
    let list = format!("{d}/datasets");
    let bin = fakes(
        t.path(),
        &[
            (
                "zfs",
                format!(
                    r#"L={list}
for ds; do :; done
case $1 in
create)
    ! grep -qxF -- "$ds" $L || {{ echo "cannot create '$ds': dataset already exists" >&2; exit 1; }}
    [ ! -e {d}/fail ] || [ "$ds" != {var} ] || {{ echo "cannot create '$ds': I/O error" >&2; exit 1; }}
    echo "$ds" >>$L ;;
list)
    case $ds in
    */* | rpool | bpool)
        grep -qxF -- "$ds" $L || {{ echo "cannot open '$ds': dataset does not exist" >&2; exit 1; }}
        echo "$ds" ;;
    *) cat $L ;;
    esac ;;
destroy) awk -v d="$ds" '$0 != d && index($0, d "/") != 1' $L >$L.new && mv $L.new $L ;;
esac"#
                ),
            ),
            ("mkfs.fat", String::new()),
            ("mkswap", String::new()),
            ("udevadm", String::new()),
            ("bko-holt-fake", String::new()),
        ],
    );
    let format = || run_script(&script, &bin, t.path(), &tmp, None);
    // What assemble leaves: the pools' own datasets.
    let fresh = || std::fs::write(&list, "rpool\nbpool\n").unwrap();
    let datasets = || {
        let mut v: Vec<String> = std::fs::read_to_string(&list)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect();
        v.sort();
        v
    };

    // Control: an attempt that nothing interrupts passes.
    fresh();
    let clean = format();
    assert!(
        clean.status.success(),
        "{}\n{script}",
        String::from_utf8_lossy(&clean.stderr)
    );
    let want = datasets();

    fresh();
    std::fs::write(t.path().join("fail"), "").unwrap();
    let first = format();
    let err = String::from_utf8_lossy(&first.stderr).into_owned();
    assert!(
        !first.status.success() && err.contains(&format!("cannot create '{var}': I/O error")),
        "{err}\n{script}"
    );
    assert!(datasets().len() > 2, "some were made: {:?}", datasets());
    std::fs::remove_file(t.path().join("fail")).unwrap();
    let again = format();
    assert!(
        again.status.success(),
        "the format stage run again fails: {}",
        String::from_utf8_lossy(&again.stderr)
    );
    assert_eq!(datasets(), want);
}
