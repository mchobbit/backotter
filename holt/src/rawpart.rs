//! Raw GPT partitions (docs/design/gnome-os.md, GN3): partitions a backup
//! takes as their bytes, not as a filesystem, and load writes back byte for
//! byte.  Generic: nothing here is one system's but for `rule_for`, which
//! knows GNOME OS.
//!
//! - **dump** (`mark`): which GPT partitions are raw, by a `Rule` the caller
//!   chooses (`rule_for`).  By default it is those of the Discoverable
//!   Partitions Specification's usr, usr-verity and usr-verity-sig types,
//!   unless they are mounted read-write, held by something but dm-verity, or
//!   hold what load makes itself with no dm-verity on them.  Each gets
//!   `raw_partition` {image, why, empty, `size_bytes`, sha256} in
//!   `storage.disks[].partitions[]`, and, unless it's an empty slot, a backup
//!   source `fstype: "raw"` with `from: null` at `RAWPART_DIR/<PARTUUID>.img`
//!   of the backup's tree.  An empty slot (its GPT name one of the rule's:
//!   systemd-sysupdate's `_empty`) keeps its GPT entry, but not its bytes:
//!   load writes zeros (R6), so stale old data is neither backed up nor kept.
//!   A raw partition mounted itself (an erofs, read-only) is no backup source
//!   of files: report leaves the mount out, as load's mount stage does.
//! - **staging** (`stage`, `bko-holt rawpart-stage LAYOUT DIR`): the online
//!   backup's step that copies each raw partition sparse to
//!   `DIR/<PARTUUID>.img`, checking its size and SHA-256 against the dump's;
//!   the caller bind-mounts DIR at `RAWPART_DIR` of the tree it backs up
//!   (ht1.sh in GN7, bs1-backup in GN10).
//! - **load**: `load::rawvol` writes each image back (`bko-holt raw-write
//!   --size --sha256`), zeros an empty slot, and refuses a plan whose raw
//!   partition changed size; `format` leaves them alone and `--fit-largest`
//!   never resizes one.
//!
//! Images live under their own `RAWPART_DIR`, not `crate::qubes::RAW_DIR`,
//! whose `VG/LV.img` names a volume group called `part` would collide with.
//! They are named by PARTUUID, which stays, not by GPT name, which a
//! sysupdate system changes at each update.

use crate::json::{Obj, Value};
use crate::mounts::Mount;
use crate::sys::Sys;

/// The directory of the backup's tree that holds the raw partitions'
/// images, one per partition at `RAWPART_DIR/<PARTUUID>.img`.
pub const RAWPART_DIR: &str = "/.bko-holt/rawpart";

/// Which GPT partitions dump takes raw.  The OS detection that knows a
/// system (GN2's GNOME OS, say) chooses one by `rule_for`, or builds its
/// own and calls `mark` (or `mark_with` for a rule of its own making).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rule {
    /// A partition of one of `DPS_USR_TYPES`, whose content isn't one load
    /// makes (`MADE`) unless dm-verity is on it.
    pub dps_usr: bool,
    /// A partition whose content isn't one load makes (`MADE`), or that
    /// holds nothing bko-holt recognises, not mounted read-write.  Off by
    /// default: a BIOS boot partition or another system's partition holds
    /// such content too, and what load does with those is unchanged.
    pub unmade: bool,
    /// GPT names (exact) of an empty slot: its entry kept, zeros written.
    pub empty_labels: &'static [&'static str],
    /// GPT names that start so are empty slots too.
    pub empty_prefixes: &'static [&'static str],
}

/// A raw partition: its image backed up, or an empty slot made zero.  Each
/// with why, in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    Image(String),
    Empty(String),
}

impl Rule {
    /// Every system's: DPS usr types, and sysupdate's `_empty` slot.
    pub const GENERIC: Rule = Rule {
        dps_usr: true,
        unmade: false,
        empty_labels: &["_empty"],
        empty_prefixes: &[],
    };

    /// What the rule makes of partition P (its dump JSON), in use as U.
    /// Never raw: one mounted read-write, or held by anything but
    /// dm-verity (dm-crypt, LVM, md: its bytes change under use, and load
    /// makes what holds it), and one whose content load makes itself,
    /// which comes back as files, unless dm-verity is on it, or it is the
    /// old data of an idle empty slot of a /usr type (`Pick::Empty`).
    pub fn decide(&self, p: &Value, u: Use) -> Option<Pick> {
        // autorewritten
        if u.rw || u.held || p.get_bool("extended") == Some(true) {
            return None;
        }
        let content = p.str_at(&["content", "type"]);
        let load_makes_it = !u.verity && content.is_some_and(|t| MADE.contains(&t));
        let why = self.why_raw(p, content, load_makes_it)?;

        // A slot in use (mounted, or verity on it) isn't empty, whatever its
        // name.  One with stale old data is, even data load would make, but
        // not a container assemble would make on it.
        let label = p.get_str("partlabel").unwrap_or_default();
        let in_use = u.mounted || u.verity;
        if self.names_empty_slot(label) && !in_use && !content.is_some_and(assembled_if_empty) {
            return Some(Pick::Empty(format!(
                "an empty slot (GPT name \"{label}\"): its entry is kept, and zeros written, not its old bytes; {why}"
            )));
        }
        (!load_makes_it).then_some(Pick::Image(why))
    }

    /// Why the rule covers partition P, which holds CONTENT; None if it
    /// doesn't.  A /usr type is covered even if load makes its content: it
    /// may still be an empty slot.
    fn why_raw(&self, p: &Value, content: Option<&str>, load_makes_it: bool) -> Option<String> {
        // autorewritten
        let ty = p.get_str("type").unwrap_or_default().to_ascii_lowercase();
        if self.dps_usr && DPS_USR_TYPES.contains(&ty.as_str()) {
            let name = p.get_str("type_name").unwrap_or(&ty);
            return Some(format!(
                "its type is {name}, a Discoverable Partitions /usr type: its bytes, not its files"
            ));
        }
        if !self.unmade || load_makes_it {
            return None;
        }
        Some(match content {
            None => "nothing bko-holt recognises is on it".to_string(),
            Some(t) => format!("it holds {t}, which bko-holt load can't make as it is"),
        })
    }

    /// Whether LABEL is a GPT name the rule has for empty slots.
    fn names_empty_slot(&self, label: &str) -> bool {
        self.empty_labels.contains(&label)
            || self.empty_prefixes.iter().any(|x| label.starts_with(x))
    }
}

/// The rule for the system os-release's ID names: GNOME OS's (GN2) has
/// `unmade` on, and its installer's empty slots (`gnomeos_usr_empty`,
/// `gnomeos_usr_v_empty`, which sysupdate itself matches as version
/// "empty": seen on gnomeos51, docs/design/gnome-os.md "What GN2 found");
/// every other system takes `Rule::GENERIC`.
pub fn rule_for(os_id: Option<&str>) -> Rule {
    // autorewritten
    use crate::sysupdate::gnomeos;
    if os_id != Some(gnomeos::OS_ID) {
        return Rule::GENERIC;
    }
    Rule {
        unmade: true,
        empty_labels: &gnomeos::EMPTY_LABELS,
        ..Rule::GENERIC
    }
}

/// Whether content type T on an empty slot, held by nothing, would still
/// have load's assemble stage make something on the partition (a LUKS
/// container is made only where it's open).
pub(crate) fn assembled_if_empty(t: &str) -> bool {
    t != "crypto_LUKS" && crate::load::commands::MADE_BY_ASSEMBLE.contains(&t)
}

/// Content types bko-holt load makes (format's, or assemble's): a partition
/// holding one is not taken raw, unless dm-verity is on it.  With
/// `Rule::unmade`, a partition holding anything else, not in use but
/// read-only, is.  `geli` isn't in the list, though assemble makes it
/// (`MADE_BY_ASSEMBLE`): it counts as anything else.  (`crate::qubes` has the
/// same list for LVs, but takes only unmounted ones.)
pub const MADE: [&str; 17] = [
    "ext2",
    "ext3",
    "ext4",
    "xfs",
    "btrfs",
    "f2fs",
    "vfat",
    "msdos",
    "swap",
    "bcachefs",
    "nilfs2",
    "jfs",
    "crypto_LUKS",
    "LVM2_member",
    "linux_raid_member",
    "zfs_member",
    "xfs_external_log",
];

/// The Discoverable Partitions Specification's /usr, /usr verity and /usr
/// verity signature types, for the architectures bko-holt might meet
/// (`systemd-id128 show --uuid`, systemd 257).
pub const DPS_USR_TYPES: [&str; 24] = [
    // x86-64: usr, usr-verity, usr-verity-sig
    "8484680c-9521-48c6-9c11-b0720656f69e",
    "77ff5f63-e7b6-4633-acf4-1565b864c0e6",
    "e7bb33fb-06cf-4e81-8273-e543b413e2e2",
    // x86
    "75250d76-8cc6-458e-bd66-bd47cc81a812",
    "8f461b0d-14ee-4e81-9aa9-049b6fb97abd",
    "974a71c0-de41-43c3-be5d-5c5ccd1ad2c0",
    // arm64
    "b0e01050-ee5f-4390-949a-9101b17104e9",
    "6e11a4e7-fbca-4ded-b9e9-e1a512bb664e",
    "c23ce4ff-44bd-4b00-b2d4-b41b3419e02a",
    // arm
    "7d0359a3-02b3-4f0a-865c-654403e70625",
    "c215d751-7bcd-4649-be90-6627490a4c05",
    "d7ff812f-37d1-4902-a810-d76ba57b975a",
    // riscv64
    "beaec34b-8442-439b-a40b-984381ed097d",
    "8f1056be-9b05-47c4-81d6-be53128e5b54",
    "d2f9000a-7a18-453f-b5cd-4d32f77a7b32",
    // loongarch64
    "e611c702-575c-4cbe-9a46-434fa0bf7e3f",
    "f46b2c26-59ae-48f0-9106-c50ed47f673d",
    "b024f315-d330-444c-8461-44bbde524e99",
    // ppc64le
    "15bb03af-77e7-4d4a-b12b-c0d084f7491c",
    "ee2b9983-21e8-4153-86d9-b6901a54d1ce",
    "c8bfbd1e-268e-4521-8bba-bf314c399557",
    // s390x
    "8a4f5770-50aa-4ed3-874a-99b710db6fea",
    "31741cc4-1a2a-4111-a581-e00b447d2d06",
    "3f324816-667b-46ae-86ee-9b0c0c6c11b4",
];

/// How a partition is in use on the running system.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Use {
    /// Mounted itself (not through a dm device on it).
    pub mounted: bool,
    /// Mounted itself, read-write.
    pub rw: bool,
    /// A dm-verity device is on it (its data or its hash), so its bytes
    /// don't change while it is.
    pub verity: bool,
    /// Anything else is on it: dm-crypt, LVM, md, a linear dm device.
    pub held: bool,
}

impl Use {
    /// How MOUNTS and sysfs's holders use partition P (its dump JSON).
    fn of(sys: &Sys, p: &Value, mounts: &[Mount]) -> Use {
        // autorewritten
        let mut u = Use::default();
        for m in mounts.iter().filter(|m| mount_is_of(sys, m, p)) {
            u.mounted = true;
            // mountinfo's first option is "rw" or "ro".
            u.rw |= m.options.split(',').next() == Some("rw");
        }
        for holder in strs(p, "holders") {
            if is_verity(sys, holder) {
                u.verity = true;
            } else {
                u.held = true;
            }
        }
        u
    }
}

/// Whether the block device HOLDER is a dm-verity one.
fn is_verity(sys: &Sys, holder: &str) -> bool {
    sys.read_trim(&format!("/sys/block/{holder}/dm/uuid"))
        .is_some_and(|uuid| uuid.starts_with("CRYPT-VERITY-"))
}

/// Whether mount M is of partition P itself: by device number, or (btrfs
/// and others have an anonymous one, 0:NN) by the device its source names:
/// P's path, one of its links, or a link that leads to its node.
fn mount_is_of(sys: &Sys, m: &Mount, p: &Value) -> bool {
    // autorewritten
    let is = |key: &str, value: &str| p.get_str(key) == Some(value);
    // Two unknown device numbers ("") are no match.
    if !m.devno.is_empty() && is("devno", &m.devno) {
        return true;
    }
    let source = m.source.as_str();
    let is_link_to_p = || {
        let name = p.get_str("name");
        std::fs::canonicalize(sys.p(source))
            .is_ok_and(|node| name.is_some_and(|n| node.file_name() == Some(n.as_ref())))
    };
    source.starts_with("/dev/")
        && (is("path", source) || strs(p, "links").any(|l| l == source) || is_link_to_p())
}

/// The strings in V's array K; none if it has no such array.
fn strs<'a>(v: &'a Value, k: &str) -> impl Iterator<Item = &'a str> {
    v.get_arr(k).into_iter().flatten().filter_map(Value::as_str)
}

/// `mark_with` by RULE.
pub fn mark(sys: &Sys, disks: &mut [Value], mounts: &[Mount], rule: &Rule) -> Vec<Value> {
    mark_with(sys, disks, mounts, &|p, u| rule.decide(p, u))
}

/// Marks each GPT partition of DISKS that DECIDE picks (its dump JSON, and
/// how it's in use) with `raw_partition`, and gives the backup sources of
/// those that aren't empty slots; none on a RAM disk or a ZFS volume, which
/// load makes no table on.  Each image's size is the GPT entry's, exact, and
/// its SHA-256 is read off the partition device here (None, with a warning,
/// when dump can't read it: load then refuses the plan).
pub fn mark_with(
    sys: &Sys,
    disks: &mut [Value],
    mounts: &[Mount],
    decide: &dyn Fn(&Value, Use) -> Option<Pick>,
) -> Vec<Value> {
    // autorewritten
    let is_gpt = |d: &Value| d.str_at(&["partition_table", "type"]) == Some("gpt");
    let parts = disks
        .iter_mut()
        .filter(|d| !unmapped_kind(d) && is_gpt(d))
        .filter_map(|d| d.get_mut("partitions")?.as_array_mut())
        .flatten();
    let mut sources = Vec::new();
    for p in parts {
        if let Some(pick) = decide(p, Use::of(sys, p, mounts)) {
            sources.extend(mark_part(sys, p, &pick));
        }
    }
    sources
}

/// Gives partition P its `raw_partition`, as PICK says, and returns its
/// backup source (an empty slot has none).  Without a PARTUUID, which names
/// its image, it is left as it is.
fn mark_part(sys: &Sys, p: &mut Value, pick: &Pick) -> Option<Value> {
    // autorewritten
    let name = p.get_str("name").unwrap_or_default().to_string();
    let Some(uuid) = p.get_str("uuid").map(str::to_ascii_lowercase) else {
        sys.warn(format!(
            "{name} would be a raw partition, but its GPT entry has no PARTUUID: left as it is"
        ));
        return None;
    };
    let size = p.get_u64("size_bytes").unwrap_or(0);
    let (why, image, sha256) = match pick {
        Pick::Image(why) => (
            why,
            Some(image_path(&uuid)),
            part_sha256(sys, p, &name, size),
        ),
        Pick::Empty(why) => (why, None, None),
    };
    p.put(
        "raw_partition",
        Obj::new()
            .set("image", image.clone())
            .set("why", why)
            .set("empty", image.is_none())
            .set("size_bytes", size)
            .set("sha256", sha256),
    );
    // An empty slot has nothing to back up.
    let image = image?;
    let source = Obj::new()
        .set("path", image)
        .set("from", Value::Null)
        .set("device", name)
        .set("fstype", "raw")
        .set("source", format!("/dev/disk/by-partuuid/{uuid}"))
        .set("subvol", Value::Null)
        .set("note", format!(
            "a raw partition ({why}): its {size} bytes as a sparse image file at this path of the backup's tree, not a mount (`bko-holt rawpart-stage LAYOUT DIR`, DIR bind-mounted at TREE{RAWPART_DIR}); load writes it back to the partition, exact"
        ));
    Some(source.build())
}

/// SHA-256 of the first SIZE bytes of partition P, called NAME, read off its
/// device; None, with a warning, when they can't be read.
fn part_sha256(sys: &Sys, p: &Value, name: &str, size: u64) -> Option<String> {
    // autorewritten
    use crate::bytes::ByteSource;
    let path = p
        .get_str("path")
        .map_or_else(|| format!("/dev/{name}"), str::to_string);
    let Some(dev) = sys.open_dev(&path) else {
        sys.warn_refused(format!("{name}: a raw partition, but dump couldn't open {path} for its SHA-256 (not root?): load refuses a plan without it"), None);
        return None;
    };
    if dev.size() != size {
        sys.warn(format!("{name}: the device is {} bytes, its GPT entry {size}: the raw partition's image is the entry's", dev.size()));
    }
    let sha256 = sha256_of(&dev, size);
    if sha256.is_none() {
        sys.warn_refused(format!("{name}: a raw partition, but its {size} bytes couldn't all be read for its SHA-256: load refuses a plan without it"), None);
    }
    sha256
}

/// SHA-256 of the first SIZE bytes of SRC, as `sha256sum` prints it, read a
/// MiB at a time; None when they can't all be read.
fn sha256_of(src: &dyn crate::bytes::ByteSource, size: u64) -> Option<String> {
    let mut sha256 = crate::bytes::Sha256::new();
    for at in (0..size).step_by(1 << 20) {
        let len = (size - at).min(1 << 20) as usize;
        sha256.update(&src.read_exact_at(at, len)?);
    }
    Some(sha256.hex())
}

/// The raw partitions of a dump LAYOUT: (partition name, its PARTUUID,
/// its `raw_partition`).  Those on a RAM disk or a ZFS volume (a dump from
/// before they were left out) aren't: load makes no table there.
pub fn of_layout(layout: &Value) -> Vec<(String, String, Value)> {
    // autorewritten
    let text = |p: &Value, key: &str| p.get_str(key).unwrap_or_default().to_string();
    layout
        .arr_at(&["storage", "disks"])
        .iter()
        .filter(|d| !unmapped_kind(d))
        .flat_map(|d| d.arr_at(&["partitions"]))
        .filter_map(|p| {
            let raw = p.get("raw_partition").filter(|r| !r.is_null())?;
            let uuid = text(p, "uuid").to_ascii_lowercase();
            Some((text(p, "name"), uuid, raw.clone()))
        })
        .collect()
}

/// Whether disk D of a dump (its JSON) is one load neither maps nor makes a
/// table on: a RAM disk, or a ZFS volume (made inside its pool).  Its
/// partitions are never raw.
pub(crate) fn unmapped_kind(d: &Value) -> bool {
    d.get_str("kind") == Some("ram") || strs(d, "links").any(|l| l.starts_with("/dev/zvol/"))
}

/// The image path of the partition PARTUUID in the backup's tree.
pub fn image_path(partuuid: &str) -> String {
    format!("{RAWPART_DIR}/{}.img", partuuid.to_ascii_lowercase())
}

/// Whether H is a SHA-256 as `sha256sum` prints it: 64 hex digits, in either
/// case (`raw-write --sha256` takes no other).
pub(crate) fn is_sha256(h: &str) -> bool {
    h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())
}

// ---- staging: bko-holt rawpart-stage ---------------------------------------

/// Copies DEV (SIZE bytes) to OUT, sparse: a 4 KiB block of zeros is a
/// hole.  Whatever OUT was (a file, a symbolic link) is unlinked first and
/// OUT is made anew, 0600, so nothing is written through a link.  Returns
/// its SHA-256.
fn copy_sparse(dev: &std::path::Path, out: &std::path::Path, size: u64) -> Result<String, String> {
    // autorewritten
    const PIECE_MAX: u64 = 1 << 20;
    // DEV first: OUT stays as it was when DEV can't be opened.
    let mut src = std::fs::File::open(dev).map_err(error_at(dev))?;
    let image = make_anew(out).map_err(error_at(out))?;
    let mut hash = crate::bytes::Sha256::new();
    let mut buf = vec![0u8; size.min(PIECE_MAX) as usize];
    let mut at = 0u64;
    while at < size {
        let n = (size - at).min(PIECE_MAX) as usize;
        let piece = &mut buf[..n];
        read_piece(&mut src, piece, at, size).map_err(error_at(dev))?;
        hash.update(piece);
        write_data_blocks(&image, piece, at).map_err(error_at(out))?;
        at += n as u64;
    }
    // The length too: a hole at the end was never written.
    image
        .set_len(size)
        .and_then(|()| image.sync_all())
        .map_err(error_at(out))?;
    Ok(hash.hex())
}

/// For `map_err`: the text of an error with PATH, which it names first.
fn error_at<E: std::fmt::Display>(path: &std::path::Path) -> impl Fn(E) -> String {
    move |e| format!("{}: {e}", path.display())
}

/// OUT unlinked, and made as a new file, 0600, open for writing.
fn make_anew(out: &std::path::Path) -> std::io::Result<std::fs::File> {
    // autorewritten
    use std::os::unix::fs::OpenOptionsExt;
    if let Err(e) = std::fs::remove_file(out)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        return Err(e);
    }
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(out)
}

/// Fills PIECE from SRC, which has been read up to AT and should have SIZE
/// bytes.  An error says how far SRC could be read.
fn read_piece(src: &mut std::fs::File, piece: &mut [u8], at: u64, size: u64) -> Result<(), String> {
    // autorewritten
    use std::io::Read;
    let mut got = 0;
    while got < piece.len() {
        let end = at + got as u64;
        match src.read(&mut piece[got..]) {
            Ok(0) => return Err(format!("ended after {end} bytes, not {size}")),
            Ok(n) => got += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(format!("reading at {end}: {e}")),
        }
    }
    Ok(())
}

/// Writes PIECE to IMAGE at AT, but its 4 KiB blocks of zeros: they stay
/// holes.
fn write_data_blocks(image: &std::fs::File, piece: &[u8], at: u64) -> std::io::Result<()> {
    use std::os::unix::fs::FileExt;
    const BLOCK: usize = 4096;
    for (i, block) in piece.chunks(BLOCK).enumerate() {
        if block.iter().any(|&b| b != 0) {
            image.write_all_at(block, at + (i * BLOCK) as u64)?;
        }
    }
    Ok(())
}

/// DIR made if it isn't there, and 0700: a directory, not a symbolic link
/// to one (DIR has no trailing `/` or `/.`, which would follow it: `stage`
/// takes them off).  The chmod goes through the open directory, once its
/// device and inode are seen to be the lstat's.
fn private_dir(dir: &std::path::Path) -> Result<(), String> {
    // autorewritten
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    std::fs::create_dir_all(dir).map_err(error_at(dir))?;
    let named = std::fs::symlink_metadata(dir).map_err(error_at(dir))?;
    if !named.is_dir() {
        return Err(format!(
            "{}: not a directory (a symbolic link is refused)",
            dir.display()
        ));
    }
    let open = std::fs::File::open(dir).map_err(error_at(dir))?;
    let opened = open.metadata().map_err(error_at(dir))?;
    if (opened.dev(), opened.ino()) != (named.dev(), named.ino()) {
        return Err(format!("{}: changed while it was checked", dir.display()));
    }
    open.set_permissions(std::fs::Permissions::from_mode(0o700))
        .map_err(error_at(dir))
}

/// One image staged: its file, size and SHA-256.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Staged {
    pub partuuid: String,
    pub file: std::path::PathBuf,
    pub bytes: u64,
    pub sha256: String,
}

/// Stages LAYOUT's raw partitions' images in DIR (made if it isn't there,
/// and 0700 either way): each read from `DEV_DIR/<PARTUUID>`
/// (`/dev/disk/by-partuuid` on a running system) and copied sparse to
/// `DIR/<PARTUUID>.img` (0600).  Other `*.img` files in DIR are removed, so
/// a reused DIR holds this layout's images only.
///
/// # Errors
///
/// Before anything is written: a PARTUUID that isn't one file-name word
/// (ASCII letters, digits and `-`), or a partition without the dump's
/// SHA-256 (64 hex digits).  Then a DIR that is a symbolic link, and an
/// image that can't be made (its device is missing, say), or whose size or
/// SHA-256 isn't the dump's (the partition changed since: dump again); that
/// image is removed.
pub fn stage(
    layout: &Value,
    dir: &std::path::Path,
    dev_dir: &std::path::Path,
) -> Result<Vec<Staged>, String> {
    // autorewritten
    // All of them are checked before anything is touched.
    let wanted = of_layout(layout)
        .into_iter()
        .filter(|(_, _, raw)| raw.get_bool("empty") != Some(true))
        .map(|(name, uuid, raw)| Wanted::checked(name, uuid, &raw))
        .collect::<Result<Vec<_>, _>>()?;
    // Rebuilt from its components: `link/` and `link/.` are `link`, which
    // lstat doesn't follow.
    let dir: std::path::PathBuf = dir.components().collect();
    private_dir(&dir)?;
    remove_other_images(&dir, &wanted)?;
    wanted.iter().map(|w| w.stage(&dir, dev_dir)).collect()
}

/// An image to stage: its partition's name and PARTUUID, and the size and
/// SHA-256 the dump has for it.
struct Wanted {
    name: String,
    uuid: String,
    size: u64,
    sha256: String,
}

impl Wanted {
    /// The image of partition NAME, from its `raw_partition` RAW; refused if
    /// it can't be named by UUID, or not be checked.
    fn checked(name: String, uuid: String, raw: &Value) -> Result<Self, String> {
        // autorewritten
        if uuid.is_empty() {
            return Err(format!("{name}: a raw partition without a PARTUUID"));
        }
        // ext-audit 002: one word under DEV_DIR and DIR.
        if !crate::sys::safe_name(&uuid, b"-") {
            return Err(format!(
                "{name}: its PARTUUID {uuid:?} isn't one (ASCII letters, digits and -)"
            ));
        }
        let sha256 = raw.get_str("sha256").unwrap_or_default().to_string();
        if sha256.is_empty() {
            return Err(format!(
                "{name} ({uuid}): the dump has no SHA-256 for it (dump as root)"
            ));
        }
        if !is_sha256(&sha256) {
            return Err(format!(
                "{name} ({uuid}): the dump's SHA-256 for it, {sha256:?}, isn't one (64 hex digits)"
            ));
        }
        let size = raw.get_u64("size_bytes").unwrap_or(0);
        Ok(Self {
            name,
            uuid,
            size,
            sha256,
        })
    }

    /// Stages it in DIR, from its partition in `DEV_DIR`.
    fn stage(&self, dir: &std::path::Path, dev_dir: &std::path::Path) -> Result<Staged, String> {
        // autorewritten
        let file = dir.join(format!("{}.img", self.uuid));
        let sha256 = self
            .copy_checked(&dev_dir.join(&self.uuid), &file)
            .inspect_err(|_| {
                // ext-audit 009: no image is left that isn't the dump's.
                let _ = std::fs::remove_file(&file);
            })?;
        Ok(Staged {
            partuuid: self.uuid.clone(),
            file,
            bytes: self.size,
            sha256,
        })
    }

    /// Copies DEV to FILE, and returns its SHA-256: an error if it isn't the
    /// dump's.
    fn copy_checked(
        &self,
        dev: &std::path::Path,
        file: &std::path::Path,
    ) -> Result<String, String> {
        // autorewritten
        let (name, uuid, want) = (&self.name, &self.uuid, &self.sha256);
        let sha256 = copy_sparse(dev, file, self.size).map_err(|e| format!("{name}: {e}"))?;
        if !sha256.eq_ignore_ascii_case(want) {
            return Err(format!(
                "{name} ({uuid}): its SHA-256 is {sha256} now, {want} in the dump: it changed since, so dump again"
            ));
        }
        Ok(sha256)
    }
}

/// Removes every `*.img` of DIR that isn't one of WANTED's.
fn remove_other_images(dir: &std::path::Path, wanted: &[Wanted]) -> Result<(), String> {
    // autorewritten
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(uuid) = name.strip_suffix(".img")
            && !wanted.iter().any(|w| w.uuid == uuid)
        {
            std::fs::remove_file(entry.path()).map_err(|e| format!("{name}: {e}"))?;
        }
    }
    Ok(())
}

/// `bko-holt rawpart-stage [--dev-dir DIR] LAYOUT DIR`: the dump LAYOUT's
/// raw partitions copied sparse into DIR, a line each on standard output
/// ("PARTUUID BYTES SHA256"); the caller bind-mounts DIR at
/// TREE/.bko-holt/rawpart for the backup.  Exit 0, 1 on a failure (a layout
/// that can't be read, a size or SHA-256 not the dump's), 2 on bad arguments.
pub fn main(args: &[String]) -> u8 {
    // autorewritten
    const USAGE: &str = "usage: bko-holt rawpart-stage [--dev-dir DIR] LAYOUT DIR";
    match StageArgs::parse(args) {
        Some(StageArgs::Stage {
            layout,
            dir,
            dev_dir,
        }) => match stage_file(layout, dir, dev_dir) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("bko-holt rawpart-stage: {e}");
                1
            }
        },
        Some(StageArgs::Help) => {
            println!(
                "{USAGE}\n\nCopies the raw partitions a bko-holt dump lists (storage.disks[].partitions[].raw_partition, not the empty slots) sparse into DIR as PARTUUID.img, each checked against the dump's size and SHA-256, and removes DIR's other .img files.  Bind-mount DIR at TREE{RAWPART_DIR} while backing up TREE."
            );
            0
        }
        None => {
            eprintln!("{USAGE}");
            2
        }
    }
}

/// What the arguments of `rawpart-stage` ask for.
enum StageArgs<'a> {
    Help,
    Stage {
        layout: &'a str,
        dir: &'a str,
        dev_dir: &'a str,
    },
}

impl<'a> StageArgs<'a> {
    /// None: bad arguments.  The first bad option or `--help` counts, and
    /// the number of operands only without either.
    fn parse(args: &'a [String]) -> Option<Self> {
        // autorewritten
        let mut dev_dir = "/dev/disk/by-partuuid";
        let mut operands = Vec::new();
        let mut args = args.iter().map(String::as_str);
        while let Some(arg) = args.next() {
            match arg {
                "--dev-dir" => dev_dir = args.next()?,
                "-h" | "--help" => return Some(Self::Help),
                _ if arg.starts_with('-') => return None,
                _ => operands.push(arg),
            }
        }
        let [layout, dir] = operands[..] else {
            return None;
        };
        Some(Self::Stage {
            layout,
            dir,
            dev_dir,
        })
    }
}

/// `stage` of the dump in the file LAYOUT, and what it staged printed.
fn stage_file(layout: &str, dir: &str, dev_dir: &str) -> Result<(), String> {
    // autorewritten
    use std::path::Path;
    let dump = crate::bytes::read_to_string_bounded(Path::new(layout), crate::LAYOUT_MAX)
        .map_err(|e| e.to_string())
        .and_then(|text| crate::json::parse(&text).map_err(|e| e.to_string()))
        .map_err(|e| format!("{layout}: {e}"))?;
    let staged = stage(&dump, Path::new(dir), Path::new(dev_dir))?;
    for s in &staged {
        println!("{} {} {}", s.partuuid, s.bytes, s.sha256);
    }
    eprintln!(
        "bko-holt rawpart-stage: {} raw partition images in {dir}",
        staged.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Tree;

    fn part(
        name: &str,
        ty: &str,
        uuid: &str,
        label: &str,
        size: u64,
        content: Option<&str>,
    ) -> Value {
        let c = content.map_or("null".to_string(), |t| format!("{{\"type\": \"{t}\"}}"));
        crate::json::parse(&format!(
            r#"{{"name": "{name}", "path": "/dev/{name}", "devno": "253:{}", "type": "{ty}", "uuid": "{uuid}", "partlabel": "{label}", "size_bytes": {size}, "content": {c}}}"#,
            name.len()
        ))
        .unwrap()
    }

    const USR: &str = "8484680c-9521-48c6-9c11-b0720656f69e";
    const VERITY: &str = "77ff5f63-e7b6-4633-acf4-1565b864c0e6";
    const LINUX: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";

    #[test]
    fn rules() {
        let g = Rule::GENERIC;
        let idle = Use::default();
        let rw = Use {
            mounted: true,
            rw: true,
            ..idle
        };
        assert!(matches!(
            g.decide(
                &part("vda3", USR, "a", "gnomeos_usr_51", 4096, Some("erofs")),
                idle
            ),
            Some(Pick::Image(_))
        ));
        assert!(matches!(
            g.decide(&part("vda4", VERITY, "b", "_empty", 4096, None), idle),
            Some(Pick::Empty(_))
        ));
        // Mounted read-write itself: its files are backed up.
        assert!(
            g.decide(&part("vda3", USR, "a", "usr", 4096, Some("erofs")), rw)
                .is_none()
        );
        // Unmade content counts only with `unmade`.
        let other = part("vda6", LINUX, "c", "x", 4096, Some("erofs"));
        assert!(g.decide(&other, idle).is_none());
        let u = Rule {
            unmade: true,
            empty_prefixes: &["os_usr_empty"],
            ..Rule::GENERIC
        };
        assert!(matches!(u.decide(&other, idle), Some(Pick::Image(w)) if w.contains("erofs")));
        assert!(matches!(
            u.decide(&part("vda7", LINUX, "d", "", 4096, None), idle),
            Some(Pick::Image(_))
        ));
        assert!(
            u.decide(&part("vda8", LINUX, "e", "", 4096, Some("btrfs")), idle)
                .is_none()
        );
        assert!(matches!(
            u.decide(&part("vda9", USR, "f", "os_usr_empty_v", 4096, None), idle),
            Some(Pick::Empty(_))
        ));
        assert_eq!(image_path("AB-CD"), "/.bko-holt/rawpart/ab-cd.img");
    }

    /// dump: the marks, the SHA-256 read off the device, the sources (none
    /// for the empty slot), nothing on an MBR disk.
    #[test]
    fn mark_and_stage() {
        let t = Tree::new("rawpart");
        let img: Vec<u8> = (0..20000u32)
            .map(|i| if i < 9000 { 0 } else { (i % 251) as u8 })
            .collect();
        t.file("/dev/vda3", &img);
        let sys = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let ua = "11111111-2222-4333-8444-555555555555";
        let mut disks = vec![
            crate::json::parse(&format!(
                r#"{{"name": "vda", "partition_table": {{"type": "gpt"}}, "partitions": [{}, {}, {}]}}"#,
                part("vda3", USR, &ua.to_ascii_uppercase(), "gnomeos_usr_51", 20000, Some("erofs")).compact(),
                part("vda4", USR, "99999999-2222-4333-8444-555555555555", "_empty", 8192, None).compact(),
                part("vda5", LINUX, "88888888-2222-4333-8444-555555555555", "root", 8192, Some("btrfs")).compact(),
            ))
            .unwrap(),
            crate::json::parse(&format!(
                r#"{{"name": "vdb", "partition_table": {{"type": "dos"}}, "partitions": [{}]}}"#,
                part("vdb1", USR, "1", "", 512, None).compact()
            ))
            .unwrap(),
        ];
        let src = mark(&sys, &mut disks, &[], &Rule::GENERIC);
        assert_eq!(src.len(), 1);
        assert_eq!(
            src[0].get("path").and_then(Value::as_str),
            Some(image_path(ua).as_str())
        );
        assert_eq!(src[0].get("fstype").and_then(Value::as_str), Some("raw"));
        assert_eq!(
            src[0].get("source").and_then(Value::as_str),
            Some(format!("/dev/disk/by-partuuid/{ua}").as_str())
        );
        assert!(src[0].get("from").is_some_and(Value::is_null));
        let r = disks[0].at(&["partitions", "0", "raw_partition"]).unwrap();
        assert_eq!(
            r.get("sha256").and_then(Value::as_str),
            Some(crate::bytes::sha256_hex(&img).as_str())
        );
        assert_eq!(r.get("size_bytes").and_then(Value::as_u64), Some(20000));
        let e = disks[0].at(&["partitions", "1", "raw_partition"]).unwrap();
        assert_eq!(e.get("empty").and_then(Value::as_bool), Some(true));
        assert!(e.get("image").is_some_and(Value::is_null));
        assert!(disks[0].at(&["partitions", "2", "raw_partition"]).is_none());
        assert!(disks[1].at(&["partitions", "0", "raw_partition"]).is_none());
        assert!(sys.warnings().is_empty(), "{:?}", sys.warnings());

        // Staging: the image copied sparse and checked; a stale .img gone.
        let layout = crate::json::parse(&format!(
            r#"{{"storage": {{"disks": [{}]}}}}"#,
            disks[0].compact()
        ))
        .unwrap();
        let devs = t.p("/by-partuuid");
        std::fs::create_dir_all(&devs).unwrap();
        std::fs::write(devs.join(ua), &img).unwrap();
        let dir = t.p("/stage");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("old.img"), b"x").unwrap();
        let st = stage(&layout, &dir, &devs).unwrap();
        assert_eq!(st.len(), 1);
        let file = dir.join(format!("{ua}.img"));
        assert_eq!(std::fs::read(&file).unwrap(), img);
        assert!(!dir.join("old.img").exists());
        assert_eq!(st[0].sha256, crate::bytes::sha256_hex(&img));
        // Changed since the dump: refused, and no image left (ext-audit
        // 009).
        let mut changed = img.clone();
        changed[100] = 1;
        std::fs::write(devs.join(ua), &changed).unwrap();
        assert!(
            stage(&layout, &dir, &devs)
                .unwrap_err()
                .contains("changed since")
        );
        assert!(!file.exists());
        // Shorter than the dump's size: refused, no image left.
        std::fs::write(devs.join(ua), &img[..1000]).unwrap();
        assert!(
            stage(&layout, &dir, &devs)
                .unwrap_err()
                .contains("ended after 1000")
        );
        assert!(!file.exists());
    }

    /// Staging writes only its own files (ext-audit 002, 009): DIR 0700
    /// and each image 0600, made anew in place of a symbolic link; a
    /// symbolic link for DIR, a PARTUUID that isn't one file-name word, or
    /// a partition without the dump's SHA-256 refused before anything is
    /// made.
    #[test]
    fn stage_writes_only_its_own_files() {
        use std::os::unix::fs::PermissionsExt;
        let t = Tree::new("rawpart-own");
        let img: Vec<u8> = (0..9000u32).map(|i| (i % 7) as u8).collect();
        t.file("/dev/vda3", &img);
        let sys = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let ua = "11111111-2222-4333-8444-555555555555";
        let mut disks = vec![
            crate::json::parse(&format!(
                r#"{{"name": "vda", "partition_table": {{"type": "gpt"}}, "partitions": [{}]}}"#,
                part("vda3", USR, ua, "gnomeos_usr_51", 9000, Some("erofs")).compact(),
            ))
            .unwrap(),
        ];
        assert_eq!(mark(&sys, &mut disks, &[], &Rule::GENERIC).len(), 1);
        let text = format!(r#"{{"storage": {{"disks": [{}]}}}}"#, disks[0].compact());
        let layout = crate::json::parse(&text).unwrap();
        let devs = t.p("/by-partuuid");
        std::fs::create_dir_all(&devs).unwrap();
        std::fs::write(devs.join(ua), &img).unwrap();
        let mode = |p: &std::path::Path| {
            std::fs::symlink_metadata(p).unwrap().permissions().mode() & 0o7777
        };

        // A DIR that is there is made 0700, its image 0600.
        let dir = t.p("/stage");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        stage(&layout, &dir, &devs).unwrap();
        let file = dir.join(format!("{ua}.img"));
        assert_eq!((mode(&dir), mode(&file)), (0o700, 0o600));
        // A symbolic link where the image goes is replaced, not written
        // through.
        let outside = t.p("/outside");
        std::fs::write(&outside, b"keep").unwrap();
        std::fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink(&outside, &file).unwrap();
        stage(&layout, &dir, &devs).unwrap();
        assert_eq!(std::fs::read(&outside).unwrap(), b"keep");
        assert!(std::fs::symlink_metadata(&file).unwrap().is_file());
        assert_eq!(std::fs::read(&file).unwrap(), img);
        assert_eq!(mode(&file), 0o600);

        // No SHA-256 in the dump: refused before DIR is made.
        let sha = format!("\"{}\"", crate::bytes::sha256_hex(&img));
        assert!(text.contains(&sha));
        let fresh = t.p("/fresh");
        for no in ["null", "\"\""] {
            let l = crate::json::parse(&text.replace(&sha, no)).unwrap();
            let e = stage(&l, &fresh, &devs).unwrap_err();
            assert!(e.contains("no SHA-256"), "{no}: {e}");
            assert!(!fresh.exists(), "{no}");
        }
        // A PARTUUID that isn't one file-name word: refused, nothing made.
        assert!(text.contains(ua));
        for bad in ["../x", "a/b", "..", "a b"] {
            let l = crate::json::parse(&text.replace(ua, bad)).unwrap();
            let e = stage(&l, &fresh, &devs).unwrap_err();
            assert!(e.contains("PARTUUID"), "{bad}: {e}");
            assert!(!fresh.exists(), "{bad}");
        }
        // DIR a symbolic link to a directory: refused, nothing copied.
        let real = t.p("/real");
        std::fs::create_dir_all(&real).unwrap();
        let link = t.p("/link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let e = stage(&layout, &link, &devs).unwrap_err();
        assert!(e.contains("symbolic link"), "{e}");
        assert_eq!(std::fs::read_dir(&real).unwrap().count(), 0);
        // A new DIR is made 0700.
        stage(&layout, &fresh, &devs).unwrap();
        assert_eq!(mode(&fresh), 0o700);
    }

    /// Without root, dump can't read the device: no SHA-256, and a warning.
    #[test]
    fn unprivileged_has_no_hash() {
        let t = Tree::new("rawpart-unpriv");
        t.file("/dev/vda3", vec![1u8; 4096]);
        let sys = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), false);
        let mut disks =
            vec![crate::json::parse(&format!(
            r#"{{"name": "vda", "partition_table": {{"type": "gpt"}}, "partitions": [{}]}}"#,
            part("vda3", USR, "11111111-2222-4333-8444-555555555555", "u", 4096, None).compact()
        ))
        .unwrap()];
        assert_eq!(mark(&sys, &mut disks, &[], &Rule::GENERIC).len(), 1);
        assert!(
            disks[0]
                .at(&["partitions", "0", "raw_partition", "sha256"])
                .is_some_and(Value::is_null)
        );
        assert!(sys.warnings().iter().any(|w| w.contains("SHA-256")));
        assert_eq!(sys.restore_refused().map(|r| r.len()), Some(1));
    }

    fn marked(t: &Tree, disk: &str, mounts: &str) -> (Value, Vec<Value>) {
        let sys = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let mut disks = vec![crate::json::parse(disk).unwrap()];
        let src = mark(
            &sys,
            &mut disks,
            &crate::mounts::parse_mountinfo(mounts),
            &Rule::GENERIC,
        );
        (disks.remove(0), src)
    }

    /// One partition of type TY, GPT name LABEL, content CONTENT, held by
    /// HOLDERS, with MOUNTS: "image", "empty" or "no" (not raw).
    fn pick_of(label: &str, content: Option<&str>, holders: &[&str], mounts: &str) -> &'static str {
        let t = Tree::new("rawpart-use");
        t.file("/dev/vda3", vec![7u8; 4096])
            .file("/sys/block/dm-0/dm/uuid", "CRYPT-VERITY-0123-usr\n")
            .file("/sys/block/dm-1/dm/uuid", "CRYPT-LUKS2-0123-usr\n")
            .file("/sys/block/md0/md/level", "raid1\n");
        let mut p = part(
            "vda3",
            USR,
            "11111111-2222-4333-8444-555555555555",
            label,
            4096,
            content,
        );
        p.put(
            "holders",
            holders.iter().map(ToString::to_string).collect::<Vec<_>>(),
        );
        let (d, src) = marked(
            &t,
            &format!(
                r#"{{"name": "vda", "kind": "disk", "partition_table": {{"type": "gpt"}}, "partitions": [{}]}}"#,
                p.compact()
            ),
            mounts,
        );
        let r = d.at(&["partitions", "0", "raw_partition"]);
        let what = match r.map(|r| r.get("empty") == Some(&Value::Bool(true))) {
            None => "no",
            Some(true) => "empty",
            Some(false) => "image",
        };
        assert_eq!(src.len(), usize::from(what == "image"));
        what
    }

    /// A DPS /usr partition in use (GN3's review): read-write by an
    /// anonymous device number (btrfs's, its source the partition), or held
    /// by dm-crypt, md or LVM: not raw.  Neither is one whose content load
    /// makes itself (read-only mounted, or not at all), but what dm-verity
    /// is on is raw, whatever it holds.
    #[test]
    fn in_use_is_not_taken_raw() {
        let ro = "40 1 253:4 / /usr ro,relatime - ext4 /dev/vda3 ro\n";
        // (part()'s devno is 253:<length of its name>.)
        assert_eq!(pick_of("usr", Some("erofs"), &[], ""), "image");
        assert_eq!(pick_of("usr", None, &["dm-0"], ""), "image");
        // Read-write by the mount's source alone, its devno anonymous.
        for (fs, src) in [("btrfs", "/dev/vda3"), ("reiserfs", "/dev/vda3")] {
            let m = format!("40 1 0:37 / /usr rw,relatime - {fs} {src} rw\n");
            assert_eq!(pick_of("usr", Some(fs), &[], &m), "no", "{fs} {src}");
        }
        // Content load makes: files, not bytes.
        for c in ["ext4", "xfs", "btrfs", "vfat", "swap"] {
            assert_eq!(pick_of("usr", Some(c), &[], ro), "no", "{c}");
            assert_eq!(pick_of("usr", Some(c), &[], ""), "no", "{c}");
        }
        for c in [
            "crypto_LUKS",
            "LVM2_member",
            "linux_raid_member",
            "zfs_member",
        ] {
            for h in [&[][..], &["dm-1"], &["md0"]] {
                assert_eq!(pick_of("usr", Some(c), h, ""), "no", "{c} {h:?}");
            }
        }
        // Held by anything but dm-verity (plain dm-crypt, md with its
        // superblock at the end), or by both.
        assert_eq!(pick_of("usr", None, &["dm-1"], ""), "no");
        assert_eq!(pick_of("usr", Some("erofs"), &["md0"], ""), "no");
        assert_eq!(pick_of("usr", Some("erofs"), &["dm-0", "dm-1"], ""), "no");
        // dm-verity on an ext4: its bytes are the content.
        assert_eq!(pick_of("usr", Some("ext4"), &["dm-0"], ""), "image");

        // An empty slot: stale data in it is nothing, unless assemble would
        // make something of it; one in use isn't empty.
        for c in [None, Some("erofs"), Some("ext4"), Some("crypto_LUKS")] {
            assert_eq!(pick_of("_empty", c, &[], ""), "empty", "{c:?}");
        }
        assert_eq!(pick_of("_empty", Some("LVM2_member"), &[], ""), "no");
        assert_eq!(pick_of("_empty", Some("crypto_LUKS"), &["dm-1"], ""), "no");
        assert_eq!(pick_of("_empty", Some("erofs"), &["dm-0"], ""), "image");
        assert_eq!(pick_of("_empty", Some("ext4"), &[], ro), "no");
    }

    /// A RAM disk's or a ZFS volume's partitions are never raw (load makes
    /// no table there), nor are those an older dump marked.
    #[test]
    fn no_raw_partition_on_a_zvol_or_ram_disk() {
        let t = Tree::new("rawpart-zvol");
        t.file("/dev/zd0p3", vec![7u8; 4096]);
        let uuid = "11111111-2222-4333-8444-555555555555";
        for (kind, link) in [("disk", "/dev/zvol/tank/vm"), ("ram", "/dev/disk/x")] {
            let disk = |p: &Value| {
                format!(
                    r#"{{"name": "zd0", "kind": "{kind}", "links": ["/dev/disk/by-id/y", "{link}"], "partition_table": {{"type": "gpt"}}, "partitions": [{}]}}"#,
                    p.compact()
                )
            };
            let mut p = part("zd0p3", USR, uuid, "u", 4096, Some("erofs"));
            let (d, src) = marked(&t, &disk(&p), "");
            assert!(src.is_empty(), "{kind}");
            assert!(d.at(&["partitions", "0", "raw_partition"]).is_none());
            p.put(
                "raw_partition",
                crate::json::parse(r#"{"image": "x", "empty": false}"#).unwrap(),
            );
            let l = crate::json::parse(&format!(r#"{{"storage": {{"disks": [{}]}}}}"#, disk(&p)))
                .unwrap();
            assert!(of_layout(&l).is_empty(), "{kind}");
        }
    }

    /// DIR named through a symbolic link with a trailing slash (or `/.`),
    /// which lstat would follow: refused too, and what it names unchanged.
    /// A SHA-256 that isn't 64 hex digits is refused before DIR is made.
    #[test]
    fn stage_refuses_a_trailing_slash_link_and_a_bad_sha256() {
        use std::os::unix::fs::PermissionsExt;
        let t = Tree::new("rawpart-slash");
        let img = vec![9u8; 4096];
        t.file("/dev/vda3", &img);
        let ua = "11111111-2222-4333-8444-555555555555";
        let (d, _) = marked(
            &t,
            &format!(
                r#"{{"name": "vda", "partition_table": {{"type": "gpt"}}, "partitions": [{}]}}"#,
                part("vda3", USR, ua, "u", 4096, Some("erofs")).compact()
            ),
            "",
        );
        let text = format!(r#"{{"storage": {{"disks": [{}]}}}}"#, d.compact());
        let layout = crate::json::parse(&text).unwrap();
        let devs = t.p("/by-partuuid");
        std::fs::create_dir_all(&devs).unwrap();
        std::fs::write(devs.join(ua), &img).unwrap();
        let real = t.p("/real");
        std::fs::create_dir_all(&real).unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(real.join("vm.img"), b"keep").unwrap();
        let link = t.p("/link");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        for end in ["/", "//", "/."] {
            let dir = std::path::PathBuf::from(format!("{}{end}", link.display()));
            let e = stage(&layout, &dir, &devs).unwrap_err();
            assert!(e.contains("symbolic link"), "{end}: {e}");
            assert_eq!(std::fs::read(real.join("vm.img")).unwrap(), b"keep");
            assert_eq!(std::fs::read_dir(&real).unwrap().count(), 1);
            assert_eq!(
                std::fs::metadata(&real).unwrap().permissions().mode() & 0o777,
                0o755
            );
        }
        // A directory with a trailing slash is fine.
        let dir = std::path::PathBuf::from(format!("{}/", t.p("/stage").display()));
        assert_eq!(stage(&layout, &dir, &devs).unwrap().len(), 1);
        let sha = crate::bytes::sha256_hex(&img);
        let fresh = t.p("/fresh");
        for bad in [&sha[..63], "zz", &format!("{sha}0")] {
            let l = crate::json::parse(&text.replace(&sha, bad)).unwrap();
            let e = stage(&l, &fresh, &devs).unwrap_err();
            assert!(e.contains("64 hex digits"), "{bad}: {e}");
            assert!(!fresh.exists(), "{bad}");
        }
    }
}
