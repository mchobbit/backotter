//! Tests of commands/format.rs: the filesystems and swap that load makes, and
//! those that it leaves to the restored system.

use super::{
    Dump, at_mut, btrfs_top_dir, built, built_from, built_on, corpus, corpus_json, disk_mut,
    err_of, every_step, fakes, json, options, renamed_all, run_script, set, text,
};
use crate::json::Value;
use crate::load::commands::cmd::Cmd;
use crate::load::commands::names::num;
use crate::load::commands::{Built, build};
use crate::load::fit::{By, Target, fit_each};
use crate::load::layout::sample;
use crate::load::target::Mapping;
use crate::load::{RUN_DIR, Stage};
use crate::testutil::TempDir;

const TIB: u64 = 1 << 40;

/// The first command of STAGE whose program is PROGRAM.
fn command_of<'a>(b: &'a Built, stage: Stage, program: &str) -> &'a Cmd {
    let mut commands = b.stage(stage).iter();
    commands
        .find(|c| c.argv.first().is_some_and(|a| a == program))
        .unwrap_or_else(|| panic!("no {program}"))
}

/// The sample's: ext4, swap and btrfs.
#[test]
fn filesystems_are_made_as_the_dump_has_them() {
    // autorewritten
    let b = built(&[]);
    assert_empty!(b.problems);
    let format = text(b.stage(Stage::Format));
    let rootfs = format!("{}/@rootfs", btrfs_top_dir());
    for want in [
        "mke2fs -F -q -t ext4 -O none,has_journal,ext_attr,resize_inode,dir_index,filetype,extent,64bit,flex_bg,sparse_super,large_file,huge_file,dir_nlink,extra_isize,metadata_csum -U 0b0e2c6e-1111-4222-8333-444455556666",
        "-E hash_seed=9a6c1c0e-aaaa-4bbb-8ccc-dddddddddddd /dev/vdb1",
        "tune2fs -r 12211 /dev/vdb1\n",
        "mkswap -U 5e5e5e5e-0000-4000-8000-000000000002 --pagesize 4096 /dev/vdb2",
        "mkfs.btrfs -f -O extref,skinny-metadata,no-holes,^raid56,^raid1c34,^zoned,^squota,free-space-tree,block-group-tree -U b7b7b7b7-0000-4000-8000-000000000003 --csum crc32c -n 16384 -s 4096 -d single -m dup /dev/vdb3",
        &format!("btrfs subvolume create {rootfs}"),
        &format!("btrfs property set {rootfs} compression zstd"),
    ] {
        assert_has!(format, want);
    }
    assert_lacks!(format, "needs_recovery");
    assert_lacks!(format, " -m 5");
}

/// OG4 C-LOAD (4Kn): debian13-stack's two disks (ESP, md raid1 /boot, md
/// raid1 under LUKS2 under LVM: ext4, xfs, swap) as a 4Kn machine has
/// them: 4096-byte logical sectors on the disks, the arrays and the
/// mappings, every LBA a disk's in 4096-byte units (the corpus's divided by
/// 8), the ESP's FAT of 4096-byte sectors, LUKS2's segment and XFS's
/// sectors 4096.
fn debian13_stack_4kn() -> Value {
    // autorewritten
    let mut v = corpus("debian13-stack");
    let total = 12 * (1u64 << 30) / 4096;
    for disk in ["storage.disks.0", "storage.disks.1"] {
        for (key, n) in [
            ("logical_sector_size", 4096),
            ("physical_sector_size", 4096),
            ("partition_table.sector_size", 4096),
            ("partition_table.first_usable_lba", 256),
            ("partition_table.last_usable_lba", total - 6),
            ("partition_table.backup_lba", total - 1),
            (
                "partition_table.protective_mbr.entries.0.sectors",
                total - 1,
            ),
        ] {
            set(&mut v, &format!("{disk}.{key}"), n);
        }
        for p in 0..3 {
            let part = at_mut(&mut v, &format!("{disk}.partitions.{p}"));
            let eighth = |key: &str| part.get_u64(key).unwrap() / 8;
            let (start, sectors) = (eighth("start_lba"), eighth("sectors"));
            set(part, "start_lba", start);
            set(part, "sectors", sectors);
            set(part, "end_lba", start + sectors - 1);
        }
        // The ESP's FAT32 as mkfs.fat makes it on 4096-byte sectors: one a
        // cluster, its sector counts an eighth, its start in them, its size
        // whole 63-sector tracks of them (the corpus's debian13-4kn: 2080
        // tracks of its 131072-sector partition).
        for (key, n) in [
            ("bytes_per_sector", 4096u64),
            ("sectors_per_cluster", 1),
            ("fat_sectors", 128),
            ("total_sectors", 131_040),
            ("hidden_sectors", 256),
        ] {
            set(&mut v, &format!("{disk}.partitions.0.content.{key}"), n);
        }
    }
    for sector_size in [
        "md_arrays.0.logical_sector_size",
        "md_arrays.0.physical_sector_size",
        "md_arrays.1.logical_sector_size",
        "md_arrays.1.physical_sector_size",
        "md_arrays.1.content.segments.0.sector_size",
        "dm_devices.0.logical_sector_size",
        "dm_devices.1.logical_sector_size",
        "dm_devices.2.logical_sector_size",
        "dm_devices.3.logical_sector_size",
        "dm_devices.2.content.sector_size",
    ] {
        set(&mut v, &format!("storage.{sector_size}"), 4096u64);
    }
    v
}

/// What load makes matches: sfdisk's sector-size and 4096-unit starts, the
/// zeroing in 4096-byte blocks, mkfs.fat -S 4096 with its start in those
/// sectors, LUKS2 --sector-size=4096 (its --offset in cryptsetup's 512-byte
/// units, as always), mdadm's data offset in bytes, LVM's `pe_start` in LVM's
/// 512-byte units, mkfs.xfs -s size=4096, and mke2fs's, mkswap's own sizes,
/// none of them in 512-byte counts.
#[test]
fn a_4kn_layout_makes_what_the_source_had() {
    // autorewritten
    let v = debian13_stack_4kn();
    let disk = &v.layout().disks[0];
    assert_eq!((disk.sector_size, disk.parts[0].start_lba), (4096, 256));
    let b = built_on(&v, &[("vda", "sdq"), ("vdb", "sdr")], &[]);
    assert_empty!(b.problems);

    let partition = text(b.stage(Stage::Partition));
    for want in [
        "sector-size: 4096\n",
        "first-lba: 256\n",
        "last-lba: 3145722\n",
        "/dev/sdq1 : start=256, size=131072, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B",
        "/dev/sdq2 : start=131328, size=262144, ",
        "/dev/sdq3 : start=393472, size=2752000, ",
        "/dev/sdr3 : start=393472, size=2752000, ",
        // The zeroing: 4 MiB is 1024 of its sectors, 1 MiB 256.
        "(blocks of 4096 bytes, at their start= sectors)",
        "dd if=/dev/zero of=/dev/sdq bs=4096 seek=256 count=1024 conv=fsync\n",
        "dd if=/dev/zero of=/dev/sdq bs=4096 seek=131072 count=256 conv=fsync\n",
    ] {
        assert_has!(partition, want);
    }
    assert_lacks!(partition, "bs=512 seek=2048 ");

    let assemble = text(b.stage(Stage::Assemble));
    for want in [
        "--data-offset=2048K --bitmap=none /dev/sdq2 /dev/sdr2\n",
        "--data-offset=9216K --bitmap=none /dev/sdq3 /dev/sdr3\n",
        "cryptsetup luksFormat --batch-mode --type=luks2 --cipher=aes-xts-plain64 --key-size=512 --sector-size=4096 --offset=32768 ",
        "\t\t\tpe_start = 2048\n",
    ] {
        assert_has!(assemble, want);
    }

    let format = text(b.stage(Stage::Format));
    for want in [
        "mkfs.fat -F 32 -i BC000001 -S 4096 -s 1 -f 2 -R 32 -h 256 -M 0xf8 /dev/sdq1\n",
        "mkfs.fat -F 32 -i BC000002 -S 4096 -s 1 -f 2 -R 32 -h 256 -M 0xf8 /dev/sdr1\n",
        " -b 4096 -I 256 -N 65408 -g 32768 ",
        " -b size=4096 -s size=4096 -d size=2147483648,agsize=536870912 ",
        "mkswap -U bc000000-0000-4000-8000-000000000015 --pagesize 4096 /dev/mapper/host--1--vg-swap_1\n",
    ] {
        assert_has!(format, want);
    }
    assert_lacks!(format, " -S 512 ");
    assert_lacks!(format, "-s size=512 ");
}

// Plain dm-crypt swap: no header, so load can't know its key.  With a random
// key the restored system makes it at every boot; load makes the partition and
// nothing on it, adds no keyslot, and notes it.

/// The sample with its swap on a mapping NAME of vda2, of dm-crypt's TYPE.
fn mapped_swap(name: &str, crypt_type: &str) -> Value {
    // autorewritten
    let mut v = json(&sample::bios_mbr());
    set(&mut v, "storage.disks.0.partitions.1.content", Value::Null);
    let mapping = json(&format!(
        r#"[{{
            "name": "dm-0", "kind": "dm", "size_bytes": 1999634432, "slaves": ["vda2"], "holders": [],
            "content": {{"type": "swap", "usage": "other", "uuid": "de0ff632-a412-4f03-bc76-41b6f2566ced", "label": null, "version": "1"}},
            "dm": {{"dm_name": "{name}", "dm_uuid": "CRYPT-{crypt_type}-{name}", "mapper_path": "/dev/mapper/{name}", "target": "crypt", "crypt_type": "{crypt_type}"}}
        }}]"#
    ));
    set(&mut v, "storage.dm_devices", mapping);
    set(&mut v, "storage.fstab.2.resolves_to", "dm-0");
    v
}

/// Ubuntu's installer's (26.10, ZFS + encryption): crypttab's `dm_crypt-0
/// PARTUUID=... KEY_FILE ...,plain,swap`, and fstab naming the mapping.
fn crypttab_swap(key_file: &str, crypt_type: &str) -> Value {
    // autorewritten
    let mut v = mapped_swap("dm_crypt-0", crypt_type);
    let by_id = "/dev/disk/by-id/dm-uuid-CRYPT-PLAIN-dm_crypt-0";
    set(&mut v, "storage.fstab.2.spec", by_id);
    set(&mut v, "storage.dm_devices.0.content.label", "dm_crypt-0");
    let crypttab = json(&format!(
        r#"[{{"name": "dm_crypt-0", "device": "/dev/vda2", "key_file": "{key_file}", "options": ["cipher=aes-cbc-essiv:sha256", "initramfs", "plain", "size=256", "swap"], "resolves_to": "vda2"}}]"#
    ));
    set(&mut v, "storage.crypttab", crypttab);
    v
}

const NOT_PLAIN: &str =
    "dm-0: vda2 doesn't hold a LUKS header in the dump (plain dm-crypt isn't supported)";

#[test]
fn plain_dm_crypt_swap_with_a_random_key_is_left_to_crypttab() {
    // autorewritten
    let b = built_from(&crypttab_swap("/dev/urandom", "PLAIN"), &[]);
    assert_empty!(b.problems);
    let every_stage = every_step(&b);
    for made in ["cryptsetup", "dm_crypt-0", "mkswap"] {
        assert_lacks!(every_stage, made);
    }
    assert_one_is!(
        b.notes,
        "dm-0 (dm_crypt-0): plain dm-crypt that crypttab makes at every boot with a random key from /dev/urandom (swap): nothing is made on vda2 but the partition (its ends zeroed, as every new partition's); the restored system's crypttab makes it at its first boot"
    );
    assert_has!(
        text(b.stage(Stage::Partition)),
        "vda2: its first 4 MiB and its last 1 MiB"
    );
}

/// Whether the dump has crypttab's options as a list or, edited by hand, as the
/// line does.
#[test]
fn a_plain_swap_is_known_by_a_line_of_options_too() {
    let listed = crypttab_swap("/dev/urandom", "PLAIN");
    let mut as_line = listed.clone();
    set(
        &mut as_line,
        "storage.crypttab.0.options",
        "plain, size=256,swap",
    );
    let (listed, as_line) = (built_from(&listed, &[]), built_from(&as_line, &[]));
    assert_empty!(as_line.problems);
    assert_eq!(as_line.notes, listed.notes);
    assert_eq!(every_step(&as_line), every_step(&listed));
}

/// A name that device-mapper escapes: crypttab's line as it is written, the
/// mapping's name as the kernel has it.
#[test]
fn a_plain_swaps_escaped_name_is_found_in_crypttab() {
    // autorewritten
    let mut v = crypttab_swap("/dev/urandom", "PLAIN");
    let as_the_kernel = r"\\xc3\\xa9change";
    v = json(&v.compact().replace("dm_crypt-0", as_the_kernel));
    set(&mut v, "storage.crypttab.0.name", "\u{e9}change");
    let b = built_from(&v, &[]);
    assert_empty!(b.problems);
    assert_starts!(
        b.notes,
        "dm-0 (\u{e9}change): plain dm-crypt that crypttab makes at every boot"
    );
}

/// Load can't make one with a real key; nor is a LUKS one with crypttab's
/// `swap` option such a swap.
#[test]
fn plain_dm_crypt_swap_with_a_real_key_is_a_problem() {
    let b = built_from(&crypttab_swap("/etc/keys/swap.key", "PLAIN"), &[]);
    assert_one_is!(b.problems, NOT_PLAIN);
    let b = built_from(&crypttab_swap("/dev/urandom", "LUKS2"), &[]);
    assert_one_is!(b.problems, NOT_PLAIN);
}

/// `OpenRC`'s dmcrypt (Gentoo, Alpine) `swap=crypt-swap` with no `key=`, as the
/// stock /etc/conf.d/dmcrypt's swap example has it: dmcrypt opens it with its
/// default options `-c aes -h sha1 -d /dev/urandom`.  Options of its own
/// naming a random key file do as well; ones naming none (a passphrase at
/// every boot) stay a Problem.
#[test]
fn dmcrypt_keyless_swap_is_a_random_key_plain_swap() {
    // autorewritten
    let plan = |options: &str| {
        let mut v = mapped_swap("crypt-swap", "PLAIN");
        set(&mut v, "storage.fstab.2.spec", "/dev/mapper/crypt-swap");
        let dmcrypt = json(&format!(
            r#"{{"entries": [{{"name": "crypt-swap", "type": "swap", "device": "/dev/vda2", "key_file": null, "key_path": null, "key_mode": null, "key_present": null, "header": null, "loop_file": null, "remdev": null, "cryptsetup_options": {options}, "options": ["swap"], "resolves_to": "vda2"}}], "other_lines": []}}"#
        ));
        set(&mut v, "storage.dmcrypt", dmcrypt);
        built_from(&v, &[])
    };
    for (options, key_file) in [
        ("null", "/dev/urandom"),
        (
            r#""-c aes-xts-plain64 -s 512 --key-file=/dev/random""#,
            "/dev/random",
        ),
    ] {
        let b = plan(options);
        assert_empty!(b.problems, "{options}");
        assert_lacks!(every_step(&b), "cryptsetup", "{options}");
        assert_lacks!(every_step(&b), "mkswap", "{options}");
        assert_one_is!(
            b.notes,
            format!(
                "dm-0 (crypt-swap): plain dm-crypt that /etc/conf.d/dmcrypt makes at every boot with a random key from {key_file} (swap): nothing is made on vda2 but the partition (its ends zeroed, as every new partition's); the restored system's /etc/conf.d/dmcrypt makes it at its first boot"
            )
        );
    }
    let b = plan(r#""-c aes-xts-plain64 -s 512""#);
    assert_one_is!(b.problems, NOT_PLAIN);
}

// mkfs.f2fs refuses a device of over 16 TiB ("F2FS can support 16TB at
// most!!!") unless it's told how much of it to use (QA 53): there it is told
// 16 TiB, the size that a fit records; on a smaller one nothing, as ever.

/// aerynos's f2fs, and the mkfs.f2fs command of a plan.
const AERYNOS_F2FS: &str = "storage.disks.0.partitions.2.content";

fn mkfs_f2fs(b: &Built) -> String {
    command_of(b, Stage::Format, "mkfs.f2fs").argv.join(" ")
}

/// COMMAND, told to use 16 TiB.
fn told_16_tib(command: &str) -> String {
    let (mkfs, dev) = command.rsplit_once(' ').unwrap();
    format!("{mkfs} -w 512 {dev} 34359738368")
}

/// The disk NAME of V with no table: CONTENT is on the whole of it.
fn put_on_whole_disk(v: &mut Value, name: &str, content: Value) {
    let disk = disk_mut(v, name);
    disk.put("partition_table", Value::Null);
    disk.put("partitions", Vec::<Value>::new());
    disk.put("content", content);
}

/// The mkfs.f2fs of the plan of V with each disk onto a target: its name, the
/// target's, and that one's size.
fn mkfs_f2fs_on(v: &Value, targets: &[(String, String, u64)]) -> String {
    let mut onto = Mapping::default();
    for (disk, target, bytes) in targets {
        onto.pairs.push((disk.clone(), target.clone()));
        onto.target_bytes.push((disk.clone(), *bytes));
    }
    mkfs_f2fs(&build(&v.layout(), &options(&[]), &onto))
}

#[test]
fn f2fs_on_a_device_of_over_16_tib() {
    // autorewritten
    let aerynos = corpus("aerynos");
    let as_ever = mkfs_f2fs(&built_from(&aerynos, &[]));
    assert!(as_ever.ends_with(" /dev/vdb3"), "{as_ever}");
    let told = told_16_tib(&as_ever);

    // On a partition that --fit grew.
    for (tib, want) in [(16, &as_ever), (18, &told)] {
        let to = Target {
            disk: "vda".into(),
            path: "/dev/vdb".into(),
            size_bytes: tib * TIB,
        };
        let f = fit_each(&aerynos, &[(to, By::Fill)]);
        assert_empty!(f.problems);
        let mut v = f.v.unwrap();
        assert_eq!(&mkfs_f2fs(&built_from(&v, &[])), want, "{tib} TiB");
        let vda3 = at_mut(&mut v, "storage.disks.0.partitions.2");
        let filled = num(vda3, "size_bytes").unwrap() / 4096;
        let blocks = if tib == 16 { filled } else { 1 << 32 };
        let content = vda3.get("content").unwrap();
        assert_eq!(num(content, "blocks"), Some(blocks), "{tib} TiB");
    }

    // On the whole of a disk that is bigger here.
    let mut v = json(
        &aerynos
            .compact()
            .replace(r#""resolves_to":"vda3""#, r#""resolves_to":"vda""#),
    );
    let f2fs = at_mut(&mut v, AERYNOS_F2FS).clone();
    put_on_whole_disk(&mut v, "vda", f2fs);
    for (tib, want) in [(16, &as_ever), (18, &told)] {
        assert_eq!(
            mkfs_f2fs_on(&v, &[("vda".into(), "vdb".into(), tib * TIB)]),
            want.replace("/dev/vdb3", "/dev/vdb"),
            "{tib} TiB"
        );
    }
}

/// LUKS's header, and an md member's.
const HEADER: u64 = 2 << 20;

/// GUEST's dump with aerynos's f2fs on its device DEV, which is on the whole
/// of the first COUNT disks, not on their partitions PARTITION; and those
/// disks.  DEV has the size of DATA of them, less a header each.
fn f2fs_on_whole_disks(
    guest: &str,
    partition: usize,
    dev: &str,
    data: u64,
    count: usize,
) -> (Value, Vec<String>) {
    // autorewritten
    let mut v = corpus(guest);
    let partition = format!("storage.disks.0.partitions.{partition}.content");
    let member = at_mut(&mut v, &partition).clone();
    let disks = at_mut(&mut v, "storage.disks").as_array().unwrap();
    let bytes = num(&disks[count - 1], "size_bytes").unwrap();
    let names = disks[..count].iter().map(|d| d.get_str("name").unwrap());
    let names: Vec<String> = names.map(str::to_string).collect();
    for name in &names {
        put_on_whole_disk(&mut v, name, member.clone());
    }
    let dev = at_mut(&mut v, dev);
    dev.put("size_bytes", (bytes - HEADER) * data);
    dev.put(
        "content",
        at_mut(&mut corpus("aerynos"), AERYNOS_F2FS).clone(),
    );
    dev.put("slaves", names.clone());
    (v, names)
}

/// The mkfs.f2fs on a LUKS container that is the whole of a disk, whose target
/// has BYTES.
fn f2fs_in_luks(bytes: u64) -> String {
    let (v, _) = f2fs_on_whole_disks("pearos2611", 1, "storage.dm_devices.0", 1, 1);
    mkfs_f2fs_on(&v, &[("vda".into(), "sda".into(), bytes)])
}

/// A corpus guest's md array, made one of whole disks.
struct Array {
    guest: &'static str,
    /// The partition that each member is there.
    partition: usize,
    dev: &'static str,
    level: &'static str,
    /// How many of its disks' worth it holds.
    data: u64,
}

/// The mkfs.f2fs on ARRAY, of a disk for each of MEMBERS: its slot, and its
/// target's size.
fn f2fs_on_md(array: &Array, members: &[(&str, u64)]) -> String {
    // autorewritten
    let (mut v, disks) = f2fs_on_whole_disks(
        array.guest,
        array.partition,
        array.dev,
        array.data,
        members.len(),
    );
    let raid_disks = members
        .iter()
        .filter(|(slot, _)| *slot != "journal")
        .count();
    let md = at_mut(&mut v, &format!("{}.md", array.dev));
    md.put("level", array.level);
    md.put("raid_disks", raid_disks as u64);
    let mut targets = vec![];
    for (i, (disk, (slot, bytes))) in disks.iter().zip(members).enumerate() {
        set(md, &format!("members.{i}.device"), disk);
        set(md, &format!("members.{i}.slot"), *slot);
        targets.push((disk.clone(), format!("sd{i}"), *bytes));
    }
    mkfs_f2fs_on(&v, &targets)
}

/// Each is made as big as its disks make it, not as the layout has it, and
/// mkfs.f2fs refused it with them wiped.  One that comes to 16 TiB or less is
/// made as ever.
#[test]
fn f2fs_in_luks_or_md_on_bigger_whole_disks() {
    // autorewritten
    #[track_caller]
    fn assert_told(case: &str, as_ever: &str, more: &str) {
        let (mkfs, dev) = as_ever.rsplit_once(' ').unwrap();
        assert!(dev.starts_with("/dev/"), "{case}: {as_ever}");
        assert_lacks!(mkfs, " -w ", "{case}");
        assert_eq!(more, told_16_tib(as_ever), "{case}");
    }
    let limit = 16 * TIB + HEADER;
    assert_told("LUKS", &f2fs_in_luks(limit), &f2fs_in_luks(limit + 512));
    let (less, more) = (f2fs_in_luks(16 * TIB), f2fs_in_luks(20 * TIB));
    assert_told("LUKS, 20 TiB", &less, &more);

    let raid1 = Array {
        guest: "debian13-stack",
        partition: 2,
        dev: "storage.md_arrays.1",
        level: "raid1",
        data: 1,
    };
    let raid0 = Array {
        level: "raid0",
        data: 2,
        ..raid1
    };
    let raid5 = Array {
        guest: "rocky10-raid5",
        partition: 1,
        dev: "storage.md_arrays.1",
        level: "raid5",
        data: 2,
    };
    let raid5_with_journal = Array { data: 1, ..raid5 };
    let raid10 = Array {
        guest: "ubuntu26-raid",
        partition: 1,
        dev: "storage.md_arrays.0",
        level: "raid10",
        data: 2,
    };
    // The TiB of each slot's disk: 16 TiB or less in all, then more.
    #[rustfmt::skip]
    let cases = [
        ("a mirror", &raid1, vec![("0", 20, 20), ("1", 16, 17)]),
        ("a stripe", &raid0, vec![("0", 8, 8), ("1", 8, 9)]),
        ("RAID 5", &raid5, vec![("0", 9, 9), ("1", 9, 9), ("2", 8, 9)]),
        ("RAID 5 and its journal", &raid5_with_journal, vec![("0", 16, 17), ("1", 16, 17), ("journal", 1, 1)]),
        ("RAID 10", &raid10, vec![("0", 8, 9), ("1", 8, 9), ("2", 8, 9), ("3", 8, 9)]),
    ];
    for (case, array, members) in cases {
        let less: Vec<_> = members.iter().map(|m| (m.0, m.1 * TIB)).collect();
        let more: Vec<_> = members.iter().map(|m| (m.0, m.2 * TIB)).collect();
        assert_told(case, &f2fs_on_md(array, &less), &f2fs_on_md(array, &more));
    }
}

/// Audit 2026-12-14 fit-3: a filesystem smaller than its partition (`btrfs
/// filesystem resize -8G /`, or one mkfs was given a size) isn't made filling
/// it: its mkfs, or a step after it, is given the dump's size.
#[test]
#[ignore = "fit-3: a filesystem smaller than its partition is made filling it"]
fn a_filesystem_smaller_than_its_partition_is_made_at_its_size() {
    // autorewritten
    // The dump's figures as they are and made smaller, and that size in bytes.
    let btrfs = [("25745666048", "17155731456")];
    let fat = [
        (r#""total_sectors": 2097144"#, r#""total_sectors": 1048572"#),
        (r#""size_bytes": 1073737728"#, r#""size_bytes": 536868864"#),
    ];
    let f2fs = [
        (r#""blocks": 3407360"#, r#""blocks": 2097152"#),
        (
            r#""size_bytes": 13956546560"#,
            r#""size_bytes": 8589934592"#,
        ),
    ];
    let mut wrong = vec![];
    for (guest, mkfs, smaller, bytes) in [
        ("microos", "mkfs.btrfs", &btrfs[..], 17_155_731_456_u64),
        ("aerynos", "mkfs.fat", &fat, 536_868_864),
        ("aerynos", "mkfs.f2fs", &f2fs, 8_589_934_592),
    ] {
        let b = built_from(&renamed_all(&corpus_json(guest), smaller), &[]);
        assert_empty!(b.problems, "{mkfs}");
        let made = command_of(&b, Stage::Format, mkfs).shell();
        // The size as bytes, KiB (mkfs.fat's blocks), 512-byte or 4 KiB
        // sectors (mkfs.f2fs's), bare, with K, or as --byte-count=N.
        let units = [1, 1024, 512, 4096];
        let mut sizes: Vec<String> = units.map(|n| (bytes / n).to_string()).into();
        sizes.push(format!("{}K", bytes / 1024));
        let stages = [Stage::Format, Stage::Mount, Stage::Restore, Stage::Boot];
        let mut words = stages
            .iter()
            .flat_map(|&s| b.stage(s))
            .flat_map(|c| &c.argv);
        let given = words.any(|word| {
            let word = word.strip_prefix("--byte-count=").unwrap_or(word);
            sizes.iter().any(|size| size == word)
        });
        if !given {
            wrong.push(format!(
                "{bytes} bytes, smaller than its partition: nothing gives it that size: {made}"
            ));
        }
    }
    assert_empty!(wrong);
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
    // autorewritten
    let t = TempDir::new("zfs-format-again");
    let d = t.path().display().to_string();
    let b = built_from(
        &corpus_json("ubuntu26-zfs"),
        &["--target", &format!("{d}/target")],
    );
    assert_empty!(b.problems);
    let exe = std::env::current_exe().unwrap().display().to_string();
    let format = text(b.stage(Stage::Format))
        .replace(&exe, "bko-holt-fake")
        .replace(RUN_DIR, &format!("{d}/run"));
    let script = format!("set -e\n{format}");
    let var = "rpool/ROOT/ubuntu_atq8qv/var";
    assert_has!(script, var);
    let creates = script.matches("zfs create ").count();
    assert!(creates > 2, "{script}");

    let list = t.path().join("datasets");
    let zfs = format!(
        r#"L={d}/datasets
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
    );
    let nothing = String::new;
    let bin = fakes(
        t.path(),
        &[
            ("zfs", zfs),
            ("mkfs.fat", nothing()),
            ("mkswap", nothing()),
            ("udevadm", nothing()),
            ("bko-holt-fake", nothing()),
        ],
    );
    let format = || run_script(&script, &bin, t.path(), &t.path().join("tmp"), None);
    // What assemble leaves: the pools' own datasets.
    let fresh = || std::fs::write(&list, "rpool\nbpool\n").unwrap();
    let datasets = || {
        let text = std::fs::read_to_string(&list).unwrap();
        let mut names: Vec<String> = text.lines().map(str::to_string).collect();
        names.sort();
        names
    };

    // An attempt that nothing interrupts passes.
    fresh();
    assert_ran!(format());
    let want = datasets();

    fresh();
    let fail = t.path().join("fail");
    std::fs::write(&fail, "").unwrap();
    let first = format();
    let said = err_of(&first);
    assert!(!first.status.success(), "{said}");
    assert_has!(said, format!("cannot create '{var}': I/O error"));
    assert!(datasets().len() > 2, "some were made: {:?}", datasets());
    std::fs::remove_file(&fail).unwrap();
    assert_ran!(format());
    assert_eq!(datasets(), want);
}
