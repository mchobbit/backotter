//! Tests of commands/mkfs.rs: the filesystems that take little more than a
//! command, and btrfs's devices.

use super::{at_mut, built, built_from, json, partition_content, set, step_of, text, told, unset};
use crate::json::Value;
use crate::load::Stage;
use crate::load::commands::Built;
use crate::load::commands::cmd::Cmd;
use crate::load::commands::mkfs::{
    bcachefs_version, grub_env_block, jfs_tune, jfs_version1, mkfs_bcachefs, mkfs_btrfs, mkfs_f2fs,
    mkfs_jfs, mkfs_nilfs2, mkswap, nilfs_tune,
};
use crate::load::layout::sample;

#[test]
fn nilfs2_is_made_with_the_sources_geometry_and_uuid() {
    // autorewritten
    let content = json(
        r#"{"type": "nilfs2", "uuid": "64962903-fd78-434b-9633-b73fd5eba5e8", "label": null,
            "block_size": 4096, "blocks_per_segment": 2048, "reserved_segments_percentage": 5, "features": []}"#,
    );
    assert_eq!(
        mkfs_nilfs2("/dev/vdb3", &content).join(" "),
        "mkfs.nilfs2 -f -q -b 4096 -B 2048 -m 5 -O ^block_count /dev/vdb3"
    );
    assert_eq!(
        nilfs_tune("/dev/vdb3", &content).unwrap().join(" "),
        "nilfs-tune -U 64962903-fd78-434b-9633-b73fd5eba5e8 /dev/vdb3"
    );
}

#[test]
fn nilfs2_is_made_with_the_sources_label_and_features() {
    let content = json(r#"{"type": "nilfs2", "label": "data", "features": ["block_count"]}"#);
    assert_eq!(
        mkfs_nilfs2("/dev/vdb3", &content).join(" "),
        "mkfs.nilfs2 -f -q -L data -O block_count /dev/vdb3"
    );
}

#[test]
fn jfs_is_made_with_the_sources_label_and_uuid() {
    // autorewritten
    let content = json(
        r#"{"type": "jfs", "uuid": "d12ea338-ce14-4c47-90c8-7e72c24a87c6", "label": "root", "block_size": 4096}"#,
    );
    assert_eq!(
        mkfs_jfs("/dev/vdb3", &content).join(" "),
        "mkfs.jfs -q -L root /dev/vdb3"
    );
    assert_eq!(
        jfs_tune("/dev/vdb3", &content).unwrap().join(" "),
        "jfs_tune -U d12ea338-ce14-4c47-90c8-7e72c24a87c6 /dev/vdb3"
    );
    // Version 1, in both superblocks.
    assert_eq!(
        jfs_version1("/dev/vdb3")[2],
        "printf '\\001' | dd of=/dev/vdb3 bs=1 seek=32772 count=1 conv=notrunc status=none && printf '\\001' | dd of=/dev/vdb3 bs=1 seek=61444 count=1 conv=notrunc status=none"
    );
}

#[test]
fn bcachefs_is_made_as_the_sources() {
    let content = json(
        r#"{"type": "bcachefs", "uuid": "c9cbba71-4054-4849-a19c-e7d40fb5b1e4", "label": null, "version": "1.13", "block_size": 4096, "btree_node_size": 262144, "metadata_checksum": "crc32c", "data_checksum": "crc32c", "compression": "none", "str_hash": "siphash", "metadata_replicas": 1, "data_replicas": 1}"#,
    );
    assert_eq!(
        mkfs_bcachefs("/dev/vdb3", &content).join(" "),
        "bcachefs format --force --no_initialize --version=1037 --uuid=c9cbba71-4054-4849-a19c-e7d40fb5b1e4 --block_size=4096 --btree_node_size=262144 --metadata_checksum=crc32c --data_checksum=crc32c --str_hash=siphash /dev/vdb3"
    );
}

#[test]
fn bcachefs_is_made_with_the_sources_label_compression_and_acls() {
    let content =
        json(r#"{"type": "bcachefs", "label": "data", "compression": "lz4", "acl": true}"#);
    assert_eq!(
        mkfs_bcachefs("/dev/vdb3", &content).join(" "),
        "bcachefs format --force --no_initialize --fs_label=data --compression=lz4 --acl /dev/vdb3"
    );
}

/// `version_min`, not the version a newer kernel raised it to (nixos2605's);
/// with none, or one that doesn't parse, no flag.
#[test]
fn bcachefs_is_made_at_its_oldest_version() {
    // autorewritten
    for (versions, flag) in [
        (
            r#", "version": "1.39", "version_min": "1.13""#,
            " --version=1037",
        ),
        ("", ""),
        (r#", "version": "1.x", "version_min": "junk""#, ""),
    ] {
        let content = json(&format!(r#"{{"type": "bcachefs"{versions}}}"#));
        assert_eq!(
            mkfs_bcachefs("/dev/vdb3", &content).join(" "),
            format!("bcachefs format --force --no_initialize{flag} /dev/vdb3")
        );
    }
    assert_eq!(bcachefs_version("1.39"), Some(1063));
    assert_eq!(bcachefs_version("0.24"), Some(24));
}

/// One copy is what it makes unasked.
#[test]
fn bcachefs_keeps_more_than_one_copy_of_its_data() {
    let content = json(r#"{"type": "bcachefs", "metadata_replicas": 2, "data_replicas": 3}"#);
    assert_eq!(
        mkfs_bcachefs("/dev/vdb3", &content).join(" "),
        "bcachefs format --force --no_initialize --metadata_replicas=2 --data_replicas=3 /dev/vdb3"
    );
}

/// But for `atomic_write`, which mkfs.f2fs has no option for.
#[test]
fn f2fs_is_made_with_the_sources_features() {
    let content = json(
        r#"{"type": "f2fs", "uuid": "84cf3639-67d8-4237-9980-8dc6392e778c", "label": null,
            "features": ["extra_attr", "inode_checksum", "atomic_write", "sb_checksum"], "segments_per_section": 1, "sections_per_zone": 1}"#,
    );
    assert_eq!(
        mkfs_f2fs("/dev/vdb3", &content).join(" "),
        "mkfs.f2fs -f -q -U 84cf3639-67d8-4237-9980-8dc6392e778c -O extra_attr,inode_checksum,sb_checksum /dev/vdb3"
    );
}

/// F2FS's names compare without case (casefold).
#[test]
fn f2fs_is_made_with_the_sources_encoding() {
    let content = json(r#"{"type": "f2fs", "features": ["casefold"], "encoding": "utf8"}"#);
    assert_eq!(
        mkfs_f2fs("/dev/vdb3", &content).join(" "),
        "mkfs.f2fs -f -q -O casefold -C utf8 /dev/vdb3"
    );
}

#[test]
fn f2fs_is_made_with_the_sources_label_and_geometry() {
    let content = json(
        r#"{"type": "f2fs", "uuid": "u1", "label": "data", "features": [], "segments_per_section": 2, "sections_per_zone": 4}"#,
    );
    assert_eq!(
        mkfs_f2fs("/dev/vdb3", &content).join(" "),
        "mkfs.f2fs -f -q -U u1 -l data -s 2 -z 4 /dev/vdb3"
    );
}

/// The device's own UUID can be set for a single device only.
#[test]
fn btrfs_is_made_as_the_sources() {
    // autorewritten
    let content = json(
        r#"{"uuid": "u1", "label": "data", "features": ["mixed_groups", "extended_iref", "no_holes"], "compat_ro_features": ["free_space_tree"],
            "checksum": "xxhash", "node_size": 4096, "sector_size": 4096, "device": {"uuid": "d1"}}"#,
    );
    let fs = json(r#"{"allocation_profiles": {"data": ["single"], "metadata": ["dup"]}}"#);
    let command = |devs: &[&str]| {
        let devs: Vec<String> = devs.iter().map(ToString::to_string).collect();
        mkfs_btrfs(&devs, &content, &fs).join(" ")
    };
    let made = "mkfs.btrfs -f -O extref,^skinny-metadata,no-holes,^raid56,^raid1c34,^zoned,^squota,free-space-tree,^block-group-tree -U u1 -L data --csum xxhash -n 4096 -s 4096 --mixed -d single -m dup";
    assert_eq!(
        command(&["/dev/x1"]),
        format!("{made} --device-uuid d1 /dev/x1")
    );
    assert_eq!(
        command(&["/dev/x1", "/dev/x2"]),
        format!("{made} /dev/x1 /dev/x2")
    );
}

#[test]
fn swap_is_made_with_the_sources_label_and_page_size() {
    let content = json(r#"{"uuid": "u1", "label": "SWAP", "page_size": 16384}"#);
    assert_eq!(
        mkswap("/dev/vdb2", &content).join(" "),
        "mkswap -U u1 -L SWAP --pagesize 16384 /dev/vdb2"
    );
}

// GRUB's environment block in btrfs's reserved area (openSUSE's
// `env_block=512+1`).

/// B's steps that write one.
fn env_block_steps(b: &Built) -> Vec<&Cmd> {
    let format = b.stage(Stage::Format).iter();
    let writes = |c: &&Cmd| c.argv.iter().any(|a| a == "seek=512");
    format.filter(writes).collect()
}

/// Written again after mkfs.btrfs, the source's variables in it, to the device
/// that had it.
#[test]
fn btrfs_grub_env_block() {
    // autorewritten
    let mut v = json(&sample::bios_mbr());
    let block = json(r#"{"next_entry": "1"}"#);
    partition_content(&mut v, "vda3").put("grub_env_block", block);
    let b = built_from(&v, &[]);
    assert_empty!(b.problems);
    let padding = "#".repeat(512 - 38);
    let block = format!("# GRUB Environment Block\nnext_entry=1\n{padding}");
    let step = format!(
        "# GRUB's environment block in btrfs's reserved area (grubenv's env_block=512+1), as the source's: mkfs.btrfs zeroed it\n\
         dd of=/dev/vdb3 bs=512 seek=512 count=1 iflag=fullblock conv=notrunc,fsync status=none <<'EOF'\n{block}\nEOF\n"
    );
    let format = text(b.stage(Stage::Format));
    assert_order!(format, ["mkfs.btrfs", &step, "subvolume create"]);
    let steps = env_block_steps(&b);
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0].stdin.as_ref().unwrap().len(), 512);

    assert_empty!(env_block_steps(&built(&[])), "none in the dump");
}

/// A sector: with no variables the signature and padding, and more than it
/// holds is refused.
#[test]
fn a_grub_env_block_is_one_sector() {
    let empty = grub_env_block("/dev/vdb3", &json("{}")).unwrap();
    let padding = "#".repeat(512 - 25);
    let block = format!("# GRUB Environment Block\n{padding}");
    assert_eq!(empty.stdin.unwrap(), block);

    let big = json(&format!(r#"{{"x": "{}"}}"#, "y".repeat(600)));
    let why = grub_env_block("/dev/vdb3", &big).unwrap_err();
    assert_has!(why, "more than its 512");
}

// `bios_mbr` with its btrfs on two partitions.

/// V3 and V4 are the devids of vda3 and vda4 (`content.device.devid`, as the
/// probe writes it), and in each one's GRUB environment block; vda4 is listed
/// first.
fn two_device_btrfs(v3: u64, v4: u64) -> Value {
    // autorewritten
    let mut v = json(&sample::bios_mbr());
    let devid = |id| json(&format!(r#"{{"devid": {id}}}"#));
    let block = |id| json(&format!(r#"{{"next_entry": "{id}"}}"#));
    set(&mut v, "storage.btrfs.0.devices", vec!["vda4", "vda3"]);
    set(
        &mut v,
        "storage.disks.0.partitions.2.sectors",
        13_846_528u64,
    );
    let content = partition_content(&mut v, "vda3");
    unset(content, "devid");
    content.put("device", devid(v3));
    content.put("grub_env_block", block(v3));
    let mut vda4 = json(
        r#"{"name": "vda4", "number": 4, "start_lba": 19707904, "sectors": 13846528, "type": "0x83", "bootable": false,
            "content": {"type": "btrfs", "usage": "filesystem", "uuid": "b7b7b7b7-0000-4000-8000-000000000003", "label": null, "features": []}}"#,
    );
    set(&mut vda4, "content.device", devid(v4));
    set(&mut vda4, "content.grub_env_block", block(v4));
    let partitions = at_mut(&mut v, "storage.disks.0.partitions").as_array_mut();
    partitions.unwrap().push(vda4);
    v
}

/// The devices that B gives mkfs.btrfs.
fn mkfs_btrfs_devices(b: &Built) -> Vec<&str> {
    let argv = &step_of(b, Stage::Format, &["mkfs.btrfs"]).argv;
    let words = argv.iter().map(String::as_str);
    words.filter(|w| w.starts_with("/dev/")).collect()
}

/// mkfs.btrfs numbers its devices in the order it is given them: the source's,
/// not the order the dump happens to list them in.
#[test]
fn btrfs_members_are_made_in_the_sources_device_order() {
    let b = built_from(&two_device_btrfs(1, 2), &[]);
    assert_eq!(mkfs_btrfs_devices(&b), ["/dev/vdb3", "/dev/vdb4"]);
}

/// Each its own back, not only the first.
#[test]
fn btrfs_grub_env_block_of_every_member() {
    // autorewritten
    let b = built_from(&two_device_btrfs(1, 2), &[]);
    let steps = env_block_steps(&b);
    let written = steps.iter().map(|c| {
        let block = c.stdin.as_ref().unwrap();
        (&*c.argv[1], block.lines().nth(1).unwrap())
    });
    assert_eq!(
        written.collect::<Vec<_>>(),
        [
            ("of=/dev/vdb3", "next_entry=1"),
            ("of=/dev/vdb4", "next_entry=2"),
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
    let b = built_from(&two_device_btrfs(2, 1), &[]);
    assert_eq!(mkfs_btrfs_devices(&b), ["/dev/vdb4", "/dev/vdb3"]);
}

/// Audit mut-3: devids 1 and 3 (2 was removed).  mkfs.btrfs numbers 1 and
/// 2, so load has to make the second 3, or say that the number changes.
#[test]
#[ignore = "mut-3: a gap in btrfs devids is neither made nor said"]
fn a_gap_in_btrfs_devids_is_made_or_said() {
    let b = built_from(&two_device_btrfs(1, 3), &[]);
    let format = text(b.stage(Stage::Format));
    let made = format.contains("btrfs replace ") || format.contains("btrfs device remove ");
    assert!(
        made || told(&b, |m| m.contains("devid")),
        "devid 3 is made as 2 without a word: {:?}\n{format}",
        b.notes
    );
}
