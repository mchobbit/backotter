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

pub fn mkfs_btrfs(devs: &[String], c: &Value, fs: &Value) -> Vec<String> {
    let mut have: Vec<&str> = c
        .get("features")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str())
        .collect();
    have.extend(
        c.get("compat_ro_features")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str()),
    );
    let feats: Vec<String> = BTRFS_FEATURES
        .iter()
        .map(|(sb, opt)| {
            if have.contains(sb) {
                opt.to_string()
            } else {
                format!("^{opt}")
            }
        })
        .collect();
    let mut a = vec![
        "mkfs.btrfs".to_string(),
        "-f".into(),
        "-O".into(),
        feats.join(","),
    ];
    if let Some(u) = s(c, "uuid") {
        a.extend(["-U".into(), u]);
    }
    if let Some(l) = s(c, "label") {
        a.extend(["-L".into(), l]);
    }
    if let Some(cs) = s(c, "checksum") {
        a.extend(["--csum".into(), cs]);
    }
    if let Some(n) = num(c, "node_size") {
        a.extend(["-n".into(), n.to_string()]);
    }
    if let Some(n) = num(c, "sector_size") {
        a.extend(["-s".into(), n.to_string()]);
    }
    if have.contains(&"mixed_groups") {
        a.push("--mixed".into());
    }
    for (kind, flag) in [("data", "-d"), ("metadata", "-m")] {
        if let Some(p) = fs
            .at(&["allocation_profiles", kind, "0"])
            .and_then(Value::as_str)
        {
            a.extend([flag.into(), p.to_string()]);
        }
    }
    // The device's own UUID (dev_item's), which mkfs.btrfs can set for a
    // single device only.
    if let (1, Some(u)) = (
        devs.len(),
        c.at(&["device", "uuid"]).and_then(Value::as_str),
    ) {
        a.extend(["--device-uuid".into(), u.to_string()]);
    }
    a.extend(devs.iter().cloned());
    a
}

/// GRUB's environment block in btrfs's reserved area (probe/btrfs.rs),
/// written to DEV as the source's: its signature, VARS (as GRUB wrote
/// them) and '#' to the sector's end.  mkfs.btrfs zeroed it, and GRUB,
/// told by grubenv's `env_block=512+1` to read it, prints "invalid
/// environment block" at every boot (openSUSE Leap 16; docs/design/leap16.md).
pub fn grub_env_block(dev: &str, vars: &Value) -> Result<Cmd, String> {
    use crate::probe::btrfs::{GRUB_ENV_BLOCK, GRUB_ENV_SIGNATURE, GRUB_ENV_SIZE};
    let mut b = String::from_utf8_lossy(GRUB_ENV_SIGNATURE).into_owned();
    for (k, v) in vars.as_object().into_iter().flatten() {
        b += &format!("{k}={}\n", v.as_str().unwrap_or_default());
    }
    if b.len() > GRUB_ENV_SIZE {
        return Err(format!(
            "GRUB's environment block on it holds {} bytes, more than its {GRUB_ENV_SIZE}",
            b.len()
        ));
    }
    b += &"#".repeat(GRUB_ENV_SIZE - b.len());
    let seek = GRUB_ENV_BLOCK / GRUB_ENV_SIZE as u64;
    Ok(Cmd::new(&["dd".to_string(), format!("of={dev}"), format!("bs={GRUB_ENV_SIZE}"), format!("seek={seek}"), "count=1".into(), "iflag=fullblock".into(), "conv=notrunc,fsync".into(), "status=none".into()])
        .input(b)
        .why(format!("GRUB's environment block in btrfs's reserved area (grubenv's env_block={seek}+1), as the source's: mkfs.btrfs zeroed it")))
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

pub fn mkfs_f2fs(dev: &str, c: &Value) -> Vec<String> {
    let feats: Vec<String> = c
        .get("features")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|f| f.as_str())
        .filter(|f| F2FS_SETTABLE.contains(f))
        .map(str::to_string)
        .collect();
    let mut a = vec!["mkfs.f2fs".to_string(), "-f".into(), "-q".into()];
    if let Some(u) = s(c, "uuid") {
        a.extend(["-U".into(), u]);
    }
    if let Some(l) = s(c, "label") {
        a.extend(["-l".into(), l]);
    }
    if !feats.is_empty() {
        a.extend(["-O".into(), feats.join(",")]);
    }
    if s(c, "encoding").as_deref() == Some("utf8") {
        a.extend(["-C".into(), "utf8".into()]);
    }
    if let Some(n) = num(c, "segments_per_section").filter(|&n| n > 1) {
        a.extend(["-s".into(), n.to_string()]);
    }
    if let Some(n) = num(c, "sections_per_zone").filter(|&n| n > 1) {
        a.extend(["-z".into(), n.to_string()]);
    }
    a.push(dev.to_string());
    a
}

/// `BCH_VERSION(major`, minor) = major << 10 | minor, from "1.13".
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
    let mut a = vec![
        "bcachefs".to_string(),
        "format".into(),
        "--force".into(),
        "--no_initialize".into(),
    ];
    // Left to itself, format writes the tools' newest version (1.39 from
    // the Linux image's 1.39 tools), which the source's older kernel may
    // not mount: the one-kernel rescue recreates the source's version
    // instead.  The number is BCH_VERSION as a decimal integer, which
    // both tools generations take the same way: 1.13's C cmd_format.c
    // reads --version with kstrtouint base 10, and 1.39's Rust
    // version_parse reads a bare integer as the minor with major 0, the
    // same number.  "1.13" wouldn't parse in the C tools.
    if let Some(n) = s(c, "version_min")
        .or_else(|| s(c, "version"))
        .as_deref()
        .and_then(bcachefs_version)
    {
        a.push(format!("--version={n}"));
    }
    if let Some(u) = s(c, "uuid") {
        a.push(format!("--uuid={u}"));
    }
    if let Some(l) = s(c, "label") {
        a.push(format!("--fs_label={l}"));
    }
    for k in ["block_size", "btree_node_size"] {
        if let Some(n) = num(c, k).filter(|&n| n > 0) {
            a.push(format!("--{k}={n}"));
        }
    }
    for k in [
        "metadata_checksum",
        "data_checksum",
        "compression",
        "str_hash",
    ] {
        // No compression is the default, and isn't a value --compression takes.
        if let Some(v) = s(c, k).filter(|v| !(k == "compression" && v == "none")) {
            a.push(format!("--{k}={v}"));
        }
    }
    if c.get("acl").and_then(Value::as_bool) == Some(true) {
        a.push("--acl".into());
    }
    for k in ["metadata_replicas", "data_replicas"] {
        if let Some(n) = num(c, k).filter(|&n| n > 1) {
            a.push(format!("--{k}={n}"));
        }
    }
    a.push(dev.to_string());
    a
}

/// mkfs.nilfs2 can't set a UUID: `nilfs-tune -U` sets it after (`nilfs_tune`).
pub fn mkfs_nilfs2(dev: &str, c: &Value) -> Vec<String> {
    let have: Vec<&str> = c
        .get("features")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|f| f.as_str())
        .collect();
    let mut a = vec!["mkfs.nilfs2".to_string(), "-f".into(), "-q".into()];
    if let Some(l) = s(c, "label") {
        a.extend(["-L".into(), l]);
    }
    if let Some(n) = num(c, "block_size") {
        a.extend(["-b".into(), n.to_string()]);
    }
    if let Some(n) = num(c, "blocks_per_segment") {
        a.extend(["-B".into(), n.to_string()]);
    }
    if let Some(n) = num(c, "reserved_segments_percentage") {
        a.extend(["-m".into(), n.to_string()]);
    }
    let feats: Vec<String> = crate::probe::nilfs2::FEATURES
        .iter()
        .map(|(_, _, n)| {
            if have.contains(n) {
                n.to_string()
            } else {
                format!("^{n}")
            }
        })
        .collect();
    a.extend(["-O".into(), feats.join(",")]);
    a.push(dev.to_string());
    a
}

pub fn nilfs_tune(dev: &str, c: &Value) -> Option<Vec<String>> {
    s(c, "uuid").map(|u| vec!["nilfs-tune".to_string(), "-U".into(), u, dev.to_string()])
}

/// mkfs.jfs: 4 KiB blocks only, and no UUID option (`jfs_tune` sets it).
pub fn mkfs_jfs(dev: &str, c: &Value) -> Vec<String> {
    let mut a = vec!["mkfs.jfs".to_string(), "-q".into()];
    if let Some(l) = s(c, "label") {
        a.extend(["-L".into(), l]);
    }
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
    let mut a = vec!["mkswap".to_string()];
    if let Some(u) = s(c, "uuid") {
        a.extend(["-U".into(), u]);
    }
    if let Some(l) = s(c, "label") {
        a.extend(["-L".into(), l]);
    }
    if let Some(p) = num(c, "page_size") {
        a.extend(["--pagesize".into(), p.to_string()]);
    }
    a.push(dev.to_string());
    a
}
