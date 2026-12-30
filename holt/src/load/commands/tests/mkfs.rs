//! Tests of commands/mkfs.rs.

use super::{built, built_from, text};
use crate::load::Stage;
use crate::load::commands::mkfs::{
    bcachefs_version, grub_env_block, jfs_tune, jfs_version1, mkfs_bcachefs, mkfs_f2fs, mkfs_jfs,
    mkfs_nilfs2, nilfs_tune,
};
use crate::load::layout::sample;

/// GRUB's environment block in btrfs's reserved area (openSUSE's
/// `env_block=512+1)`: written again after mkfs.btrfs, the source's
/// variables in it, to the device that had it; none when the dump has
/// none.
#[test]
fn btrfs_grub_env_block() {
    let j = sample::bios_mbr().replace(r#""content": {"type": "btrfs", "usage": "filesystem","#, r#""content": {"type": "btrfs", "usage": "filesystem", "grub_env_block": {"next_entry": "1"},"#);
    assert_ne!(j, sample::bios_mbr());
    let b = built_from(&j, &[]);
    assert!(b.problems.is_empty(), "{:?}", b.problems);
    let f = text(b.stage(Stage::Format));
    let block = format!(
        "# GRUB Environment Block\nnext_entry=1\n{}",
        "#".repeat(512 - 38)
    );
    let dd = format!(
        "# GRUB's environment block in btrfs's reserved area (grubenv's env_block=512+1), as the source's: mkfs.btrfs zeroed it\n\
                          dd of=/dev/vdb3 bs=512 seek=512 count=1 iflag=fullblock conv=notrunc,fsync status=none <<'EOF'\n{block}\nEOF\n"
    );
    let at = f.find(&dd).unwrap_or_else(|| panic!("{f}"));
    assert!(
        f.find("mkfs.btrfs").unwrap() < at && at < f.find("subvolume create").unwrap_or(usize::MAX),
        "{f}"
    );
    let c = b
        .stage(Stage::Format)
        .iter()
        .find(|c| {
            c.argv.first().is_some_and(|a| a == "dd") && c.argv.iter().any(|a| a == "seek=512")
        })
        .unwrap();
    assert_eq!(c.stdin.as_deref().map(str::len), Some(512));
    // An empty one: the signature and padding.
    let e = grub_env_block("/dev/vdb3", &crate::json::parse("{}").unwrap()).unwrap();
    assert_eq!(
        e.stdin.unwrap(),
        format!("# GRUB Environment Block\n{}", "#".repeat(512 - 25))
    );
    // More than a sector: refused by name.
    let big = crate::json::parse(&format!(r#"{{"x": "{}"}}"#, "y".repeat(600))).unwrap();
    assert!(
        grub_env_block("/dev/vdb3", &big)
            .unwrap_err()
            .contains("more than its 512")
    );
    // None in the dump: nothing written.
    assert!(!text(built(&[]).stage(Stage::Format)).contains("seek=512"));
}

#[test]
fn nilfs2() {
    let c = crate::json::parse(r#"{"type": "nilfs2", "uuid": "64962903-fd78-434b-9633-b73fd5eba5e8", "label": null,
            "block_size": 4096, "blocks_per_segment": 2048, "reserved_segments_percentage": 5, "features": []}"#).unwrap();
    assert_eq!(
        mkfs_nilfs2("/dev/vdb3", &c).join(" "),
        "mkfs.nilfs2 -f -q -b 4096 -B 2048 -m 5 -O ^block_count /dev/vdb3"
    );
    assert_eq!(
        nilfs_tune("/dev/vdb3", &c).unwrap().join(" "),
        "nilfs-tune -U 64962903-fd78-434b-9633-b73fd5eba5e8 /dev/vdb3"
    );
}

#[test]
fn jfs() {
    let c = crate::json::parse(r#"{"type": "jfs", "uuid": "d12ea338-ce14-4c47-90c8-7e72c24a87c6", "label": "root", "block_size": 4096}"#).unwrap();
    assert_eq!(
        mkfs_jfs("/dev/vdb3", &c).join(" "),
        "mkfs.jfs -q -L root /dev/vdb3"
    );
    let b = crate::json::parse(r#"{"type": "bcachefs", "uuid": "c9cbba71-4054-4849-a19c-e7d40fb5b1e4", "label": null, "version": "1.13", "block_size": 4096, "btree_node_size": 262144, "metadata_checksum": "crc32c", "data_checksum": "crc32c", "compression": "none", "str_hash": "siphash", "metadata_replicas": 1, "data_replicas": 1}"#).unwrap();
    assert_eq!(
        mkfs_bcachefs("/dev/vdb3", &b).join(" "),
        "bcachefs format --force --no_initialize --version=1037 --uuid=c9cbba71-4054-4849-a19c-e7d40fb5b1e4 --block_size=4096 --btree_node_size=262144 --metadata_checksum=crc32c --data_checksum=crc32c --str_hash=siphash /dev/vdb3"
    );
    // version_min, not the version a newer kernel raised it to (nixos2605's).
    let b2 =
        crate::json::parse(r#"{"type": "bcachefs", "version": "1.39", "version_min": "1.13"}"#)
            .unwrap();
    assert_eq!(
        mkfs_bcachefs("/dev/vdb3", &b2).join(" "),
        "bcachefs format --force --no_initialize --version=1037 /dev/vdb3"
    );
    // No version, or one that doesn't parse: no flag.
    for v in [
        r#"{"type": "bcachefs"}"#,
        r#"{"type": "bcachefs", "version": "1.x", "version_min": "junk"}"#,
    ] {
        let x = crate::json::parse(v).unwrap();
        assert_eq!(
            mkfs_bcachefs("/dev/vdb3", &x).join(" "),
            "bcachefs format --force --no_initialize /dev/vdb3"
        );
    }
    assert_eq!(bcachefs_version("1.39"), Some(1063));
    assert_eq!(bcachefs_version("0.24"), Some(24));
    assert_eq!(
        jfs_tune("/dev/vdb3", &c).unwrap().join(" "),
        "jfs_tune -U d12ea338-ce14-4c47-90c8-7e72c24a87c6 /dev/vdb3"
    );
    assert_eq!(
        jfs_version1("/dev/vdb3")[2],
        "printf '\\001' | dd of=/dev/vdb3 bs=1 seek=32772 count=1 conv=notrunc status=none && printf '\\001' | dd of=/dev/vdb3 bs=1 seek=61444 count=1 conv=notrunc status=none"
    );
}

#[test]
fn f2fs() {
    let c = crate::json::parse(r#"{"type": "f2fs", "uuid": "84cf3639-67d8-4237-9980-8dc6392e778c", "label": null,
            "features": ["extra_attr", "inode_checksum", "atomic_write", "sb_checksum"], "segments_per_section": 1, "sections_per_zone": 1}"#).unwrap();
    assert_eq!(
        mkfs_f2fs("/dev/vdb3", &c).join(" "),
        "mkfs.f2fs -f -q -U 84cf3639-67d8-4237-9980-8dc6392e778c -O extra_attr,inode_checksum,sb_checksum /dev/vdb3"
    );
}

/// `bios_mbr` with its btrfs on two partitions, listed vda4 first: devid 1
/// is vda3 and devid 2 vda4 (`content.device.devid`, as the probe writes
/// it), each with a GRUB environment block of its own.
fn two_device_btrfs() -> String {
    let own = |devid: u8| {
        format!(r#""device": {{"devid": {devid}}}, "grub_env_block": {{"next_entry": "{devid}"}},"#)
    };
    sample::bios_mbr()
        .replace(r#""devices": ["vda3"]"#, r#""devices": ["vda4", "vda3"]"#)
        .replace(r#""sectors": 27693056"#, r#""sectors": 13846528"#)
        .replace(r#""devid": 1,"#, &own(1))
        .replace(
            r#""block_group_tree"]}}"#,
            &format!(
                r#""block_group_tree"]}}}},
        {{"name": "vda4", "number": 4, "start_lba": 19707904, "sectors": 13846528, "type": "0x83", "bootable": false,
         "content": {{"type": "btrfs", "usage": "filesystem", "uuid": "b7b7b7b7-0000-4000-8000-000000000003", "label": null, {} "features": []}}}}"#,
                own(2)
            ),
        )
}

/// mkfs.btrfs numbers its devices in the order it is given them: a
/// two-device btrfs's members are given in the source's order, not the
/// order the dump happens to list them in.
#[test]
fn btrfs_members_are_made_in_the_sources_device_order() {
    let f = text(built_from(&two_device_btrfs(), &[]).stage(Stage::Format));
    let mkfs = f.lines().find(|l| l.starts_with("mkfs.btrfs ")).unwrap();
    assert!(mkfs.ends_with(" /dev/vdb3 /dev/vdb4"), "{mkfs}");
}

/// Every member of a btrfs that had a GRUB environment block gets its own
/// back, not only the first.
#[test]
fn btrfs_grub_env_block_of_every_member() {
    let b = built_from(&two_device_btrfs(), &[]);
    let got: Vec<(String, bool)> = b
        .stage(Stage::Format)
        .iter()
        .filter(|c| c.argv.iter().any(|a| a == "seek=512"))
        .map(|c| {
            let first = c.stdin.as_deref().unwrap().contains("next_entry=1\n");
            (c.argv[1].clone(), first)
        })
        .collect();
    assert_eq!(
        got,
        [
            ("of=/dev/vdb3".into(), true),
            ("of=/dev/vdb4".into(), false)
        ]
    );
}

/// Audit mut-2: the members go to mkfs.btrfs in devid order whatever their
/// node names are.  Here devid 1 is vda4 and devid 2 vda3, as after a
/// `btrfs replace` or `device add` (the probe writes `content.device.devid`,
/// never a top-level `devid`).
#[test]
#[ignore = "mut-2: btrfs members go to mkfs in node-name order, not devid order"]
fn btrfs_devids_that_do_not_follow_the_node_names_are_kept() {
    let j = two_device_btrfs()
        .replace(r#""device": {"devid": 1}"#, r#""device": {"devid": 9}"#)
        .replace(r#""device": {"devid": 2}"#, r#""device": {"devid": 1}"#)
        .replace(r#""device": {"devid": 9}"#, r#""device": {"devid": 2}"#);
    let f = text(built_from(&j, &[]).stage(Stage::Format));
    let mkfs = f.lines().find(|l| l.starts_with("mkfs.btrfs ")).unwrap();
    assert!(mkfs.ends_with(" /dev/vdb4 /dev/vdb3"), "{mkfs}");
}

/// Audit mut-3: devids 1 and 3 (2 was removed).  mkfs.btrfs numbers 1 and
/// 2, so load has to make the second 3, or say that the number changes.
#[test]
#[ignore = "mut-3: a gap in btrfs devids is neither made nor said"]
fn a_gap_in_btrfs_devids_is_made_or_said() {
    let j = two_device_btrfs().replace(r#""device": {"devid": 2}"#, r#""device": {"devid": 3}"#);
    let b = built_from(&j, &[]);
    let f = text(b.stage(Stage::Format));
    assert!(
        f.contains("btrfs replace ")
            || f.contains("btrfs device remove ")
            || b.notes
                .iter()
                .chain(&b.problems)
                .any(|n| n.contains("devid")),
        "devid 3 is made as 2 without a word: {:?}\n{f}",
        b.notes
    );
}
