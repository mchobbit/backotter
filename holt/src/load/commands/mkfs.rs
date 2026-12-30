//! The arguments that make the other filesystems: btrfs, F2FS, bcachefs,
//! NILFS2, JFS and swap; and GRUB's environment block.

use super::cmd::Cmd;
use super::names::{num, s};
use crate::json::Value;
use crate::load::shell_quote;

/// btrfs's superblock names to mkfs.btrfs -O names, for the features
/// mkfs.btrfs can choose.
pub(crate) const BTRFS_FEATURES: [(&str, &str); 9] = [
    ("extended_iref", "extref"),
    ("skinny_metadata", "skinny-metadata"),
    ("no_holes", "no-holes"),
    ("raid56", "raid56"),
    ("raid1c34", "raid1c34"),
    ("zoned", "zoned"),
    ("simple_quota", "squota"),
    ("free_space_tree", "free-space-tree"),
    ("block_group_tree", "block-group-tree"),
];

/// Adds to ARGV each of OPTIONS (a flag, its value) that has a value.
fn add(argv: &mut Vec<String>, options: impl IntoIterator<Item = (&'static str, Option<String>)>) {
    for (flag, value) in options {
        argv.extend(value.into_iter().flat_map(|v| [flag.to_string(), v]));
    }
}

/// C's number K, as an option's value.
fn number(c: &Value, k: &str) -> Option<String> {
    num(c, k).map(|n| n.to_string())
}

/// The words in C's list K.
fn words<'a>(c: &'a Value, k: &str) -> impl Iterator<Item = &'a str> {
    c.arr_at(&[k]).iter().filter_map(Value::as_str)
}

/// NAME, or ^NAME where it is off.
fn on_or_off(name: &str, is_on: bool) -> String {
    if is_on {
        name.to_string()
    } else {
        format!("^{name}")
    }
}

/// mkfs.btrfs of the btrfs content C (FS: its entry among the dump's btrfs
/// filesystems) on DEVS.
pub fn mkfs_btrfs(devs: &[String], c: &Value, fs: &Value) -> Vec<String> {
    // autorewritten
    let have: Vec<&str> = words(c, "features")
        .chain(words(c, "compat_ro_features"))
        .collect();
    let feats = BTRFS_FEATURES.map(|(sb, opt)| on_or_off(opt, have.contains(&sb)));
    let mut a = vec!["mkfs.btrfs".to_string(), "-f".into()];
    add(
        &mut a,
        [
            ("-O", Some(feats.join(","))),
            ("-U", s(c, "uuid")),
            ("-L", s(c, "label")),
            ("--csum", s(c, "checksum")),
            ("-n", number(c, "node_size")),
            ("-s", number(c, "sector_size")),
        ],
    );
    if have.contains(&"mixed_groups") {
        a.push("--mixed".into());
    }
    let profile = |kind: &str| {
        let first = fs.str_at(&["allocation_profiles", kind, "0"]);
        first.map(str::to_string)
    };
    // The device's own UUID (dev_item's), which mkfs.btrfs can set for a
    // single device only.
    let uuid = c.str_at(&["device", "uuid"]).filter(|_| devs.len() == 1);
    add(
        &mut a,
        [
            ("-d", profile("data")),
            ("-m", profile("metadata")),
            ("--device-uuid", uuid.map(str::to_string)),
        ],
    );
    a.extend(devs.iter().cloned());
    a
}

/// GRUB's environment block in btrfs's reserved area (probe/btrfs.rs),
/// written to DEV as the source's: its signature, VARS (as GRUB wrote
/// them) and '#' to the sector's end.  mkfs.btrfs zeroed it, and GRUB,
/// told by grubenv's `env_block=512+1` to read it, prints "invalid
/// environment block" at every boot (openSUSE Leap 16; docs/design/leap16.md).
pub fn grub_env_block(dev: &str, vars: &Value) -> Result<Cmd, String> {
    // autorewritten
    use crate::probe::btrfs::{GRUB_ENV_BLOCK, GRUB_ENV_SIGNATURE, GRUB_ENV_SIZE};
    let mut block = String::from_utf8_lossy(GRUB_ENV_SIGNATURE).into_owned();
    for (k, v) in vars.as_object().into_iter().flatten() {
        block += &format!("{k}={}\n", v.as_str().unwrap_or_default());
    }
    if block.len() > GRUB_ENV_SIZE {
        return Err(format!(
            "GRUB's environment block on it holds {} bytes, more than its {GRUB_ENV_SIZE}",
            block.len()
        ));
    }
    block += &"#".repeat(GRUB_ENV_SIZE - block.len());
    let seek = GRUB_ENV_BLOCK / GRUB_ENV_SIZE as u64;
    let dd = [
        "dd",
        &format!("of={dev}"),
        &format!("bs={GRUB_ENV_SIZE}"),
        &format!("seek={seek}"),
        "count=1",
        "iflag=fullblock",
        "conv=notrunc,fsync",
        "status=none",
    ];
    Ok(Cmd::new(&dd).input(block).why(format!(
        "GRUB's environment block in btrfs's reserved area (grubenv's env_block={seek}+1), as the source's: mkfs.btrfs zeroed it"
    )))
}

/// F2FS features mkfs.f2fs -O can set; the rest of the superblock's bits
/// (`atomic_write`, blkzoned) aren't chosen there.
pub(crate) const F2FS_SETTABLE: [&str; 13] = [
    "encrypt",
    "extra_attr",
    "project_quota",
    "inode_checksum",
    "flexible_inline_xattr",
    "quota",
    "inode_crtime",
    "lost_found",
    "verity",
    "sb_checksum",
    "casefold",
    "compression",
    "ro",
];

/// The most mkfs.f2fs makes: it refuses a bigger device ("F2FS can support
/// 16TB at most!!!"), unless it's told to use fewer of its sectors.
pub(crate) const F2FS_MOST: u64 = 16 << 40;

/// mkfs.f2fs of the F2FS content C on DEV.
pub fn mkfs_f2fs(dev: &str, c: &Value) -> Vec<String> {
    // autorewritten
    let feats: Vec<&str> = words(c, "features")
        .filter(|f| F2FS_SETTABLE.contains(f))
        .collect();
    let feats = Some(feats.join(",")).filter(|f| !f.is_empty());
    let above_one = |k: &str| num(c, k).filter(|&n| n > 1).map(|n| n.to_string());
    let mut a = vec!["mkfs.f2fs".to_string(), "-f".into(), "-q".into()];
    add(
        &mut a,
        [
            ("-U", s(c, "uuid")),
            ("-l", s(c, "label")),
            ("-O", feats),
            ("-C", s(c, "encoding").filter(|e| e == "utf8")),
            ("-s", above_one("segments_per_section")),
            ("-z", above_one("sections_per_zone")),
        ],
    );
    a.push(dev.to_string());
    a
}

/// `BCH_VERSION(major, minor)` = major << 10 | minor, from "1.13".
pub(crate) fn bcachefs_version(v: &str) -> Option<u32> {
    let (major, minor) = v.split_once('.')?;
    let (major, minor): (u32, u32) = (major.parse().ok()?, minor.parse().ok()?);
    (major < 64 && minor < 1024).then_some(major << 10 | minor)
}

/// bcachefs format with the source's UUID, label, options and on-disk
/// version: its `version_min` (the oldest version anything on it is
/// written in), or its version when it has none.
///
/// --`no_initialize` leaves the journal and the root directory to the
/// kernel's first mount, which is what format does by itself whenever the
/// version asked for isn't the tools' own (the image's 1.39 tools
/// recreating a 1.13 source).  When it is the tools' own, format would
/// open the filesystem in userspace to initialize it, and 1.13's tools
/// (the `HoltTest` rescuer's) corrupt their heap there in about one run of
/// three, dying of SIGSEGV or SIGABRT (`tcache_thread_shutdown(): unaligned
/// tcache chunk detected`) after the superblock is written.  The kernel
/// initializes it at its first mount instead, load's or the restored
/// system's, as it does for every other version.
pub fn mkfs_bcachefs(dev: &str, c: &Value) -> Vec<String> {
    // autorewritten
    // Left to itself, format writes the tools' newest version (1.39 from
    // the Linux image's 1.39 tools), which the source's older kernel may
    // not mount: the one-kernel rescue recreates the source's version
    // instead.  The number is BCH_VERSION as a decimal integer, which
    // both tools generations take the same way: 1.13's C cmd_format.c
    // reads --version with kstrtouint base 10, and 1.39's Rust
    // version_parse reads a bare integer as the minor with major 0, the
    // same number.  "1.13" wouldn't parse in the C tools.
    let version = c.get_str("version_min").or_else(|| c.get_str("version"));
    let version = version.and_then(bcachefs_version).map(|n| n.to_string());
    let above = |least: u64, k: &str| num(c, k).filter(|&n| n > least).map(|n| n.to_string());
    let options = [
        ("version", version),
        ("uuid", s(c, "uuid")),
        ("fs_label", s(c, "label")),
        ("block_size", above(0, "block_size")),
        ("btree_node_size", above(0, "btree_node_size")),
        ("metadata_checksum", s(c, "metadata_checksum")),
        ("data_checksum", s(c, "data_checksum")),
        // No compression is the default, and isn't a value --compression
        // takes.
        ("compression", s(c, "compression").filter(|v| v != "none")),
        ("str_hash", s(c, "str_hash")),
    ];
    let replicas = ["metadata_replicas", "data_replicas"].map(|k| (k, above(1, k)));
    let long = |(name, value): (&str, Option<String>)| value.map(|v| format!("--{name}={v}"));
    let mut a: Vec<String> = ["bcachefs", "format", "--force", "--no_initialize"]
        .map(str::to_string)
        .to_vec();
    a.extend(options.into_iter().filter_map(long));
    if c.get_bool("acl") == Some(true) {
        a.push("--acl".into());
    }
    a.extend(replicas.into_iter().filter_map(long));
    a.push(dev.to_string());
    a
}

/// mkfs.nilfs2 can't set a UUID: `nilfs-tune -U` sets it after (`nilfs_tune`).
pub fn mkfs_nilfs2(dev: &str, c: &Value) -> Vec<String> {
    // autorewritten
    let have: Vec<&str> = words(c, "features").collect();
    let feats: Vec<String> = crate::probe::nilfs2::FEATURES
        .iter()
        .map(|(_, _, name)| on_or_off(name, have.contains(name)))
        .collect();
    let mut a = vec!["mkfs.nilfs2".to_string(), "-f".into(), "-q".into()];
    add(
        &mut a,
        [
            ("-L", s(c, "label")),
            ("-b", number(c, "block_size")),
            ("-B", number(c, "blocks_per_segment")),
            ("-m", number(c, "reserved_segments_percentage")),
            ("-O", Some(feats.join(","))),
        ],
    );
    a.push(dev.to_string());
    a
}

pub fn nilfs_tune(dev: &str, c: &Value) -> Option<Vec<String>> {
    s(c, "uuid").map(|u| vec!["nilfs-tune".to_string(), "-U".into(), u, dev.to_string()])
}

/// mkfs.jfs: 4 KiB blocks only, and no UUID option (`jfs_tune` sets it).
pub fn mkfs_jfs(dev: &str, c: &Value) -> Vec<String> {
    let mut a = vec!["mkfs.jfs".to_string(), "-q".into()];
    add(&mut a, [("-L", s(c, "label"))]);
    a.push(dev.to_string());
    a
}

pub fn jfs_tune(dev: &str, c: &Value) -> Option<Vec<String>> {
    s(c, "uuid").map(|u| vec!["jfs_tune".to_string(), "-U".into(), u, dev.to_string()])
}

/// `s_version` back to 1 in both superblocks (at 32 KiB and 60 KiB; the
/// field is their fifth byte).  A version-1 superblock still has its UUID
/// field: mkfs.jfs writes one there.
pub fn jfs_version1(dev: &str) -> Vec<String> {
    // autoreviewed: original kept
    let qdev = shell_quote(dev);
    let w = |off: u32| {
        format!("printf '\\001' | dd of={qdev} bs=1 seek={off} count=1 conv=notrunc status=none")
    };
    vec![
        "sh".to_string(),
        "-c".into(),
        format!("{} && {}", w(0x8000 + 4), w(0xF000 + 4)),
    ]
}

pub fn mkswap(dev: &str, c: &Value) -> Vec<String> {
    // autorewritten
    let mut a = vec!["mkswap".to_string()];
    add(
        &mut a,
        [
            ("-U", s(c, "uuid")),
            ("-L", s(c, "label")),
            ("--pagesize", number(c, "page_size")),
        ],
    );
    a.push(dev.to_string());
    a
}
