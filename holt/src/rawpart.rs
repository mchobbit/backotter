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
//!   `DIR/<PARTUUID>.img`, checking its size and SHA-256 against the dump's.
//!   DIR is its own: another `*.img` in it is refused before anything is
//!   touched, and an earlier layout's images go last.  The caller
//!   bind-mounts DIR at `RAWPART_DIR` of the tree it backs up (ht1.sh in
//!   GN7, bs1-backup in GN10).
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

/// DIR made if it isn't there, and 0700, by a chmod of the directory
/// `open_dir` opened.
fn private_dir(dir: &std::path::Path) -> Result<(), String> {
    // autorewritten
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dir).map_err(error_at(dir))?;
    open_dir(dir)?
        .set_permissions(std::fs::Permissions::from_mode(0o700))
        .map_err(error_at(dir))
}

/// DIR open: a directory, not a symbolic link to one (DIR has no trailing
/// `/` or `/.`, which would follow it: `stage` takes them off), its device
/// and inode seen to be the lstat's.
fn open_dir(dir: &std::path::Path) -> Result<std::fs::File, String> {
    use std::os::unix::fs::MetadataExt;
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
    Ok(open)
}

/// The images earlier runs left in DIR (none if DIR isn't there), which is
/// only looked at.  Refused if it is no directory, or has a `*.img` that
/// `stage` can't have made: DIR may be somebody's folder of disk images,
/// given by mistake.
fn earlier_images(dir: &std::path::Path) -> Result<Vec<std::path::PathBuf>, String> {
    if std::fs::symlink_metadata(dir).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        return Ok(Vec::new());
    }
    open_dir(dir)?;
    let mut images = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(error_at(dir))? {
        let entry = entry.map_err(error_at(dir))?;
        let (name, path) = (entry.file_name(), entry.path());
        if !name.as_encoded_bytes().ends_with(b".img") {
            continue;
        }
        // A link's own type, not its target's.
        let is_file = entry.file_type().map_err(error_at(&path))?.is_file();
        if !is_file || !name.to_str().is_some_and(is_image_name) {
            return Err(format!(
                "{}: {name:?} in it isn't an image rawpart-stage made (an ordinary file, PARTUUID.img), so nothing there was touched: give rawpart-stage a directory of its own",
                dir.display()
            ));
        }
        images.push(path);
    }
    Ok(images)
}

/// Whether NAME is PARTUUID.img as `of_layout` has the PARTUUID, in lower
/// case: a GPT partition's (8-4-4-4-12 hex digits), which is all dump marks
/// raw, or an MBR one's (8-2), which `stage` would take from a layout too.
fn is_image_name(name: &str) -> bool {
    let Some(uuid) = name.strip_suffix(".img") else {
        return false;
    };
    let groups: Vec<usize> = uuid.split('-').map(str::len).collect();
    matches!(groups[..], [8, 4, 4, 4, 12] | [8, 2])
        && uuid
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f' | b'-'))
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
/// `DIR/<PARTUUID>.img` (0600).  Then the images of an earlier layout are
/// removed, so a reused DIR holds this layout's only.
///
/// # Errors
///
/// Before anything is touched: a PARTUUID that isn't one file-name word
/// (ASCII letters, digits and `-`), a partition without the dump's SHA-256
/// (64 hex digits), a DIR that is a symbolic link or has a `*.img` this
/// can't have made (`earlier_images`), and a device that can't be opened.
/// Then an image that can't be made, or whose size or SHA-256 isn't the
/// dump's (the partition changed since: dump again); that image is removed,
/// and those of an earlier layout stay.  Last, an earlier image that can't
/// be removed.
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
    let earlier = earlier_images(&dir)?;
    for w in &wanted {
        // Only to see that it opens: `copy_sparse` opens it again.
        let dev = dev_dir.join(&w.uuid);
        std::fs::File::open(&dev).map_err(|e| format!("{}: {}", w.name, error_at(&dev)(e)))?;
    }
    private_dir(&dir)?;
    let staged = wanted
        .iter()
        .map(|w| w.stage(&dir, dev_dir))
        .collect::<Result<Vec<_>, _>>()?;
    // Last, so that a run that fails keeps them.
    for image in earlier {
        if !staged.iter().any(|s| s.file == image) {
            std::fs::remove_file(&image).map_err(error_at(&image))?;
        }
    }
    Ok(staged)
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

/// `bko-holt rawpart-stage [--dev-dir DIR] LAYOUT DIR`: the dump LAYOUT's
/// raw partitions copied sparse into DIR, a line each on standard output
/// ("PARTUUID BYTES SHA256"); the caller bind-mounts DIR at
/// TREE/.bko-holt/rawpart for the backup.  Exit 0, 1 on a failure (a layout
/// that can't be read, a DIR with other `.img` files, a size or SHA-256 not
/// the dump's), 2 on bad arguments.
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
                "{USAGE}\n\nCopies the raw partitions a bko-holt dump lists (storage.disks[].partitions[].raw_partition, not the empty slots) sparse into DIR as PARTUUID.img, each checked against the dump's size and SHA-256, and then removes the images an earlier layout left there.  Give it a DIR of its own: one with any other .img file is refused.  Bind-mount DIR at TREE{RAWPART_DIR} while backing up TREE."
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
    use crate::bytes::sha256_hex;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;
    use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
    use std::path::{Path, PathBuf};
    use std::{fs, io};

    const USR: &str = "8484680c-9521-48c6-9c11-b0720656f69e";
    const LINUX: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
    const A: &str = "aaaaaaaa-2222-4333-8444-555555555555";
    const B: &str = "bbbbbbbb-2222-4333-8444-555555555555";
    const C: &str = "cccccccc-2222-4333-8444-555555555555";
    /// A PARTUUID of an MBR disk's partition.
    const MBR: &str = "0a1b2c3d-05";
    const MIB: usize = 1 << 20;

    // ---- builders ----

    fn json(text: &str) -> Value {
        crate::json::parse(text).unwrap()
    }

    /// A partition of type TY, GPT name LABEL, that holds CONTENT.
    fn holding(ty: &str, label: &str, content: Option<&str>) -> Obj {
        Obj::new()
            .set("type", ty)
            .set("partlabel", label)
            .set("content", content.map(|t| Obj::new().set("type", t)))
    }

    /// A /usr partition the generic rule takes raw.
    fn usr(name: &str, uuid: &str, size: usize) -> Obj {
        holding(USR, "os_usr_1", Some("erofs"))
            .set("name", name)
            .set("uuid", uuid)
            .set("size_bytes", size)
    }

    fn disk(table: &str, parts: Vec<Obj>) -> Obj {
        Obj::new()
            .set("name", "vda")
            .set("partition_table", Obj::new().set("type", table))
            .set("partitions", parts)
    }

    fn layout(disks: Vec<Obj>) -> Value {
        let storage = Obj::new().set("disks", disks);
        Obj::new().set("storage", storage).build()
    }

    /// Partition NAME as a dump has it once it is marked raw, its bytes IMG.
    fn marked(name: &str, uuid: &str, img: &[u8]) -> Obj {
        let raw = Obj::new()
            .set("empty", false)
            .set("size_bytes", img.len())
            .set("sha256", sha256_hex(img));
        Obj::new()
            .set("name", name)
            .set("uuid", uuid)
            .set("raw_partition", raw)
    }

    fn sys(t: &Tree, root: bool) -> Sys {
        Sys::new(t.root(), Box::new(FakeRunner::default()), root)
    }

    /// LEN bytes, none of them zero.
    fn data(len: usize) -> Vec<u8> {
        (1..=251).cycle().take(len).collect()
    }

    fn mode(p: &Path) -> u32 {
        fs::symlink_metadata(p).unwrap().permissions().mode() & 0o7777
    }

    fn chmod(p: &Path, mode: u32) {
        fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
    }

    /// The names in directory P, sorted.
    fn names(p: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(p)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// The text of P's I/O error E, as every message here has it.
    fn failed(p: &Path, e: &io::Error) -> String {
        format!("{}: {e}", p.display())
    }

    fn no_such_file() -> io::Error {
        fs::File::open("/nonexistent/file").unwrap_err()
    }

    // ---- the rules ----

    const IDLE: Use = Use {
        mounted: false,
        rw: false,
        verity: false,
        held: false,
    };
    const MOUNTED_RO: Use = Use {
        mounted: true,
        ..IDLE
    };
    const VERITY: Use = Use {
        verity: true,
        ..IDLE
    };
    const UNMADE: Rule = Rule {
        unmade: true,
        ..Rule::GENERIC
    };

    /// "image", "empty" or "no" (not raw).
    fn verdict(rule: &Rule, p: Obj, u: Use) -> &'static str {
        match rule.decide(&p.build(), u) {
            Some(Pick::Image(_)) => "image",
            Some(Pick::Empty(_)) => "empty",
            None => "no",
        }
    }

    #[test]
    fn each_pick_says_why() {
        // autorewritten
        let image = |why: &str| Some(Pick::Image(why.to_string()));
        let usr = holding(&USR.to_ascii_uppercase(), "x", Some("erofs"));
        assert_eq!(
            Rule::GENERIC.decide(&usr.clone().build(), IDLE),
            image(
                "its type is 8484680c-9521-48c6-9c11-b0720656f69e, a Discoverable Partitions /usr type: its bytes, not its files"
            )
        );
        for name in ["Linux /usr (x86-64)", ""] {
            let named = usr.clone().set("type_name", name).build();
            let why = format!(
                "its type is {name}, a Discoverable Partitions /usr type: its bytes, not its files"
            );
            assert_eq!(UNMADE.decide(&named, IDLE), image(&why));
        }
        assert_eq!(
            UNMADE.decide(&holding(LINUX, "x", Some("erofs")).build(), IDLE),
            image("it holds erofs, which bko-holt load can't make as it is")
        );
        assert_eq!(
            UNMADE.decide(&holding(LINUX, "x", None).build(), IDLE),
            image("nothing bko-holt recognises is on it")
        );
        assert_eq!(
            UNMADE.decide(&holding(LINUX, "_empty", None).build(), IDLE),
            Some(Pick::Empty(
                "an empty slot (GPT name \"_empty\"): its entry is kept, and zeros written, not its old bytes; nothing bko-holt recognises is on it"
                    .to_string()
            ))
        );
    }

    /// A read-only mount and dm-verity leave a partition's bytes as they are.
    #[test]
    fn a_partition_whose_bytes_change_is_not_raw() {
        for ty in [USR, LINUX] {
            let on = |u| verdict(&UNMADE, holding(ty, "x", Some("erofs")), u);
            for u in [IDLE, MOUNTED_RO, VERITY] {
                assert_eq!(on(u), "image", "{ty} {u:?}");
                assert_eq!(on(Use { rw: true, ..u }), "no", "{ty} {u:?}");
                assert_eq!(on(Use { held: true, ..u }), "no", "{ty} {u:?}");
            }
        }
    }

    #[test]
    fn an_extended_partition_is_not_raw() {
        for (extended, want) in [
            (Value::from(true), "no"),
            (Value::from(false), "image"),
            (Value::from("true"), "image"),
        ] {
            let p = holding(USR, "x", None).set("extended", extended.clone());
            assert_eq!(verdict(&UNMADE, p, IDLE), want, "{extended:?}");
        }
    }

    #[test]
    fn a_rule_covers_only_what_it_names() {
        // autorewritten
        const NEITHER: Rule = Rule {
            dps_usr: false,
            ..Rule::GENERIC
        };
        const ONLY_UNMADE: Rule = Rule {
            dps_usr: false,
            ..UNMADE
        };
        for (rule, on_usr, on_linux) in [
            (Rule::GENERIC, "image", "no"),
            (UNMADE, "image", "image"),
            (ONLY_UNMADE, "image", "image"),
            (NEITHER, "no", "no"),
        ] {
            for content in [Some("erofs"), None] {
                let on = |ty| verdict(&rule, holding(ty, "x", content), IDLE);
                assert_eq!((on(USR), on(LINUX)), (on_usr, on_linux), "{rule:?}");
            }
        }
        // Without a type, or with spaces round it, it is none of /usr's.
        assert_eq!(verdict(&Rule::GENERIC, Obj::new(), IDLE), "no");
        let spaced = holding(&format!(" {USR} "), "x", None);
        assert_eq!(verdict(&Rule::GENERIC, spaced, IDLE), "no");
        assert_eq!(verdict(&UNMADE, Obj::new(), IDLE), "image");
    }

    /// What load makes comes back as files, unless dm-verity needs its bytes.
    #[test]
    fn content_load_makes_is_raw_only_under_verity() {
        // autorewritten
        // Written out, so that no entry of `MADE` changes unnoticed.
        let made = "ext2 ext3 ext4 xfs btrfs f2fs vfat msdos swap bcachefs nilfs2 jfs \
                    crypto_LUKS LVM2_member linux_raid_member zfs_member xfs_external_log";
        for content in made.split(' ') {
            for ty in [USR, LINUX] {
                let on = |u| verdict(&UNMADE, holding(ty, "x", Some(content)), u);
                assert_eq!(on(IDLE), "no", "{ty} {content}");
                assert_eq!(on(MOUNTED_RO), "no", "{ty} {content}");
                assert_eq!(on(VERITY), "image", "{ty} {content}");
            }
        }
        // Only so written, and as the content's type.
        for content in ["EXT4", "crypto_luks"] {
            let p = holding(LINUX, "x", Some(content));
            assert_eq!(verdict(&UNMADE, p, IDLE), "image", "{content}");
        }
        let text = holding(LINUX, "x", None).set("content", "ext4");
        assert_eq!(verdict(&UNMADE, text, IDLE), "image");
    }

    /// The types are those of `systemd-id128 show --uuid`, by their hash.
    #[test]
    fn every_dps_usr_type_is_raw() {
        assert_eq!(
            sha256_hex(DPS_USR_TYPES.concat().as_bytes()),
            "70a5061f09eb82e3bf8a86b632f4f6646ca6fff1515272f8aef06d66aade6691"
        );
        for ty in DPS_USR_TYPES {
            let p = holding(ty, "x", None);
            assert_eq!(verdict(&Rule::GENERIC, p, IDLE), "image", "{ty}");
        }
    }

    #[test]
    fn an_empty_slot_goes_by_its_gpt_name() {
        // autorewritten
        const RULE: Rule = Rule {
            empty_labels: &["_empty", "free"],
            empty_prefixes: &["none", "os_empty"],
            ..Rule::GENERIC
        };
        for (label, want) in [
            ("_empty", "empty"),
            ("free", "empty"),
            ("os_empty", "empty"),
            ("os_empty_v", "empty"),
            ("none1", "empty"),
            ("_empty1", "image"),
            ("a_empty", "image"),
            ("_EMPTY", "image"),
            ("my_os_empty", "image"),
            ("os_emp", "image"),
            ("", "image"),
        ] {
            let p = holding(USR, label, None);
            assert_eq!(verdict(&RULE, p, IDLE), want, "{label:?}");
        }
        let unnamed = Obj::new().set("type", USR);
        assert_eq!(verdict(&RULE, unnamed, IDLE), "image");
        // The name alone makes nothing raw that the rule doesn't cover.
        assert_eq!(verdict(&RULE, holding(LINUX, "_empty", None), IDLE), "no");
    }

    /// Stale data in an empty slot is nothing, unless assemble would make
    /// something of it; a slot in use isn't empty.
    #[test]
    fn an_empty_slot_may_hold_stale_data_but_not_be_in_use() {
        // autorewritten
        for (content, idle, mounted, verity) in [
            (None, "empty", "image", "image"),
            (Some("erofs"), "empty", "image", "image"),
            (Some("ext4"), "empty", "no", "image"),
            (Some("crypto_LUKS"), "empty", "no", "image"),
            (Some("LVM2_member"), "no", "no", "image"),
            (Some("linux_raid_member"), "no", "no", "image"),
            (Some("zfs_member"), "no", "no", "image"),
            (Some("xfs_external_log"), "no", "no", "image"),
            // Assemble's, but not among `MADE`.
            (Some("geli"), "image", "image", "image"),
        ] {
            let on = |u| verdict(&Rule::GENERIC, holding(USR, "_empty", content), u);
            assert_eq!(
                (on(IDLE), on(MOUNTED_RO), on(VERITY)),
                (idle, mounted, verity),
                "{content:?}"
            );
        }
        // By `unmade` alone, content load makes isn't covered at all.
        let stale = holding(LINUX, "_empty", Some("ext4"));
        assert_eq!(verdict(&UNMADE, stale, IDLE), "no");
    }

    #[test]
    fn assemble_makes_a_luks_only_where_it_is_open() {
        // autorewritten
        for (content, want) in [
            ("linux_raid_member", true),
            ("LVM2_member", true),
            ("zfs_member", true),
            ("xfs_external_log", true),
            ("geli", true),
            ("crypto_LUKS", false),
            ("ext4", false),
            ("", false),
        ] {
            assert_eq!(assembled_if_empty(content), want, "{content:?}");
        }
    }

    #[test]
    fn only_gnome_os_has_a_rule_of_its_own() {
        // autorewritten
        let generic = Rule {
            dps_usr: true,
            unmade: false,
            empty_labels: &["_empty"],
            empty_prefixes: &[],
        };
        assert_eq!(Rule::GENERIC, generic);
        for id in [None, Some(""), Some("debian"), Some("org.gnome.os2")] {
            assert_eq!(rule_for(id), generic, "{id:?}");
        }
        assert_eq!(
            rule_for(Some("org.gnome.os")),
            Rule {
                unmade: true,
                empty_labels: &["_empty", "gnomeos_usr_empty", "gnomeos_usr_v_empty"],
                ..generic
            }
        );
    }

    // ---- how a partition is in use ----

    fn mount(devno: &str, source: &str, options: &str) -> Mount {
        Mount {
            devno: devno.to_string(),
            source: source.to_string(),
            options: options.to_string(),
            ..Mount::default()
        }
    }

    #[test]
    fn a_mount_is_of_the_partition_by_devno_or_by_its_source() {
        // autorewritten
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let t = Tree::new("rawpart-mount");
        t.file("/dev/vda3", "")
            .file("/dev/vda4", "")
            .file("/dev/xvda3", "")
            .symlink("/dev/mapper/three", "../vda3")
            .symlink("/dev/mapper/four", "../vda4")
            .file("/srv/vda3", "");
        let not_utf8 = OsStr::from_bytes(b"vda\xff");
        fs::write(t.p("/dev").join(not_utf8), "").unwrap();
        symlink(not_utf8, t.p("/dev/odd")).unwrap();
        let p = json(
            r#"{"name": "vda3", "path": "/dev/node3", "devno": "253:3", "links": ["/dev/disk/a", "/dev/disk/b"]}"#,
        );
        for (devno, source, want) in [
            ("253:3", "none", true),
            ("253:3", "/dev/vda4", true),
            ("0:37", "/dev/node3", true),
            ("0:37", "/dev/disk/a", true),
            ("0:37", "/dev/disk/b", true),
            ("0:37", "/dev/vda3", true),
            ("0:37", "/dev/mapper/three", true),
            ("0:37", "/dev/mapper/four", false),
            ("0:37", "/dev/vda4", false),
            ("0:37", "/dev/xvda3", false),
            ("0:37", "/dev/gone", false),
            ("253:33", "none", false),
            ("", "", false),
            // Not a device's name, though a file has the partition's.
            ("0:37", "vda3", false),
            ("0:37", "/srv/vda3", false),
        ] {
            let u = Use::of(&sys(&t, true), &p, &[mount(devno, source, "ro")]);
            assert_eq!(u.mounted, want, "{devno} {source}");
        }
        // What the dump doesn't know of P is no match, nor is a path or a
        // link outside /dev.
        for (p, source) in [
            (r#"{"devno": ""}"#, ""),
            (r#"{"path": "/srv/x"}"#, "/srv/x"),
            (r#"{"links": ["/srv/x"]}"#, "/srv/x"),
            (r#"{"path": "/devx/a"}"#, "/devx/a"),
            (r#"{"name": "vda\ufffd"}"#, "/dev/odd"),
            ("{}", "/dev/vda3"),
            (r#"{"name": ""}"#, "/dev/.."),
            ("{}", "/dev/.."),
        ] {
            let u = Use::of(&sys(&t, true), &json(p), &[mount("", source, "rw")]);
            assert_eq!(u, IDLE, "{p} {source}");
        }
    }

    #[test]
    fn one_read_write_mount_of_several_is_enough() {
        // autorewritten
        let t = Tree::new("rawpart-rw");
        let p = json(r#"{"name": "vda3", "devno": "253:3"}"#);
        for (mounts, mounted, rw) in [
            (&[][..], false, false),
            (&[("253:3", "ro,relatime")], true, false),
            (&[("253:3", "rw,relatime")], true, true),
            (&[("253:3", "rw")], true, true),
            // The first option is the one that says so.
            (&[("253:3", "ro,rw")], true, false),
            (&[("253:3", "rwx")], true, false),
            (&[("253:3", "rw"), ("253:3", "ro")], true, true),
            (&[("253:3", "ro"), ("253:3", "rw")], true, true),
            // Another partition's.
            (&[("253:4", "rw")], false, false),
            (&[("253:3", "ro"), ("253:4", "rw")], true, false),
        ] {
            let list: Vec<_> = mounts.iter().map(|(d, o)| mount(d, "none", o)).collect();
            let want = Use {
                mounted,
                rw,
                ..IDLE
            };
            assert_eq!(Use::of(&sys(&t, true), &p, &list), want, "{mounts:?}");
        }
    }

    #[test]
    fn a_holder_is_verity_only_by_its_dm_uuid() {
        // autorewritten
        let t = Tree::new("rawpart-holders");
        t.file("/sys/block/dm-0/dm/uuid", "CRYPT-VERITY-0123-usr\n")
            .file("/sys/block/dm-1/dm/uuid", "CRYPT-LUKS2-0123-usr\n")
            .file("/sys/block/dm-2/dm/uuid", "X-CRYPT-VERITY-0123\n")
            .file("/sys/block/dm-3/dm/uuid", "\n")
            .file("/sys/block/dm-4/dm/uuid", " \tCRYPT-VERITY-0123 \n")
            .file("/sys/block/dm-5/dm/uuid", "CRYPT-VERITY0123\n")
            .file("/sys/block/dm-6/dm/uuid", "crypt-verity-0123\n")
            .file("/sys/block/md0/md/level", "raid1\n");
        for (holders, verity, held) in [
            (&[][..], false, false),
            (&["dm-0"], true, false),
            (&["dm-0", "dm-0"], true, false),
            (&["dm-1"], false, true),
            (&["dm-2"], false, true),
            (&["dm-3"], false, true),
            (&["dm-4"], true, false),
            (&["dm-5"], false, true),
            (&["dm-6"], false, true),
            (&["md0"], false, true),
            (&["dm-0", "md0"], true, true),
            (&["md0", "dm-0"], true, true),
        ] {
            let list: Vec<_> = holders.iter().map(ToString::to_string).collect();
            let p = Obj::new().set("holders", list).build();
            let want = Use {
                verity,
                held,
                ..IDLE
            };
            assert_eq!(Use::of(&sys(&t, true), &p, &[]), want, "{holders:?}");
        }
    }

    #[test]
    fn strs_gives_the_strings_of_an_array_only() {
        let v = json(r#"{"a": ["x", 1, null, "", "y", ["z"]], "s": "x"}"#);
        for (key, want) in [("a", &["x", "", "y"][..]), ("s", &[]), ("none", &[])] {
            assert_eq!(strs(&v, key).collect::<Vec<_>>(), want, "{key}");
        }
    }

    // ---- the dump's marks ----

    /// `mark` by the generic rule: the backup sources.
    fn mark_all(sys: &Sys, disks: &mut [Value]) -> Vec<Value> {
        mark(sys, disks, &[], &Rule::GENERIC)
    }

    /// The `raw_partition` of partition I of disk D.
    fn raw_of(d: &Value, i: usize) -> Option<&Value> {
        d.at(&["partitions", &i.to_string(), "raw_partition"])
    }

    fn sha_of(d: &Value, i: usize) -> Option<&str> {
        raw_of(d, i)?.get_str("sha256")
    }

    /// Every key of the marks and of the source, in order; the empty slot
    /// has no device here, so it isn't read either.
    #[test]
    fn mark_writes_the_marks_and_gives_the_sources() {
        // autorewritten
        let t = Tree::new("rawpart-mark");
        let img = data(5000);
        t.file("/dev/vda3", &img);
        let sys = sys(&t, true);
        let empty = usr("vda4", B, 8192).set("partlabel", "_empty");
        let other = usr("vda5", C, 8192).set("type", LINUX);
        let mut disks = [disk(
            "gpt",
            vec![usr("vda3", &A.to_ascii_uppercase(), 5000), empty, other],
        )
        .build()];
        let sources = mark_all(&sys, &mut disks);

        let why = format!(
            "its type is {USR}, a Discoverable Partitions /usr type: its bytes, not its files"
        );
        let image = format!("/.bko-holt/rawpart/{A}.img");
        assert_eq!(
            raw_of(&disks[0], 0).unwrap().compact(),
            format!(
                r#"{{"image":"{image}","why":"{why}","empty":false,"size_bytes":5000,"sha256":"{}"}}"#,
                sha256_hex(&img)
            )
        );
        assert_eq!(
            raw_of(&disks[0], 1).unwrap().compact(),
            format!(
                r#"{{"image":null,"why":"an empty slot (GPT name \"_empty\"): its entry is kept, and zeros written, not its old bytes; {why}","empty":true,"size_bytes":8192,"sha256":null}}"#
            )
        );
        assert_eq!(raw_of(&disks[0], 2), None);
        assert_eq!(
            Value::from(sources).compact(),
            format!(
                r#"[{{"path":"{image}","from":null,"device":"vda3","fstype":"raw","source":"/dev/disk/by-partuuid/{A}","subvol":null,"note":"a raw partition ({why}): its 5000 bytes as a sparse image file at this path of the backup's tree, not a mount (`bko-holt rawpart-stage LAYOUT DIR`, DIR bind-mounted at TREE/.bko-holt/rawpart); load writes it back to the partition, exact"}}]"#
            )
        );
        assert_eq!(sys.warnings(), Vec::<String>::new());
    }

    /// Load makes no table on a RAM disk or a ZFS volume, and only a GPT has
    /// raw partitions; the disks after one that is left out are marked.
    #[test]
    fn mark_takes_only_gpt_disks_load_makes_a_table_on() {
        // autorewritten
        let t = Tree::new("rawpart-disks");
        t.file("/dev/vda3", data(512));
        let one = |table| disk(table, vec![usr("vda3", A, 512)]);
        let mut disks = [
            one("dos").build(),
            one("gpt").set("kind", "ram").build(),
            one("gpt")
                .set("links", vec!["/dev/disk/x", "/dev/zvol/tank/vm"])
                .build(),
            one("gpt").set("partition_table", Value::Null).build(),
            one("gpt").set("partitions", Value::Null).build(),
            one("gpt").set("kind", "disk").build(),
            disk("gpt", vec![usr("vda3", B, 512)]).build(),
        ];
        let before = disks.clone();
        let sources = mark_all(&sys(&t, true), &mut disks);
        assert_eq!(disks[..5], before[..5]);
        let devices: Vec<_> = sources.iter().map(|s| s.get_str("source")).collect();
        assert_eq!(
            devices,
            [A, B]
                .map(|u| format!("/dev/disk/by-partuuid/{u}"))
                .each_ref()
                .map(|s| Some(s.as_str()))
        );
        assert!(raw_of(&disks[5], 0).is_some() && raw_of(&disks[6], 0).is_some());
    }

    /// DECIDE is asked of each partition in turn, with how it is in use, once
    /// those before it have been read.
    #[test]
    fn mark_with_asks_decide_in_order() {
        // autorewritten
        let t = Tree::new("rawpart-decide");
        t.file("/dev/vda1", data(10))
            .file("/dev/vda2", data(10))
            .file("/dev/vda3", data(10));
        let sys = sys(&t, true);
        // Each device is larger than its entry, which is worth a warning.
        let parts = [("vda1", A), ("vda2", B), ("vda3", C)].map(|(n, u)| usr(n, u, 9));
        let mut disks = [disk("gpt", parts.to_vec()).build()];
        let asked = std::cell::RefCell::new(Vec::new());
        let sources = mark_with(
            &sys,
            &mut disks,
            &[mount("0:37", "/dev/vda2", "rw")],
            &|p, u| {
                let name = p.get_str("name").unwrap().to_string();
                let pick = (name != "vda2").then(|| Pick::Image(format!("because {name}")));
                asked.borrow_mut().push((name, u.rw, sys.warnings().len()));
                pick
            },
        );
        let want = [("vda1", false, 0), ("vda2", true, 1), ("vda3", false, 1)];
        assert_eq!(
            asked.into_inner(),
            want.map(|(n, rw, warned)| (n.to_string(), rw, warned))
        );
        assert_eq!(sources.len(), 2);
        let why = |i| raw_of(&disks[0], i).and_then(|r| r.get_str("why"));
        assert_eq!(
            [why(0), why(1), why(2)],
            [Some("because vda1"), None, Some("because vda3")]
        );
    }

    #[test]
    fn mark_hashes_all_of_the_entry_and_no_more() {
        // autorewritten
        for size in [0, 1, MIB - 1, MIB, MIB + 1, 2 * MIB + 5] {
            let t = Tree::new("rawpart-hash");
            let img = data(size + 1);
            t.file("/dev/vda3", &img);
            let sys = sys(&t, true);
            let mut disks = [disk("gpt", vec![usr("vda3", A, size)]).build()];
            mark_all(&sys, &mut disks);
            let want = sha256_hex(&img[..size]);
            assert_eq!(sha_of(&disks[0], 0), Some(want.as_str()), "{size}");
            assert_eq!(
                sys.warnings(),
                [format!(
                    "vda3: the device is {} bytes, its GPT entry {size}: the raw partition's image is the entry's",
                    size + 1
                )]
            );
            assert_eq!(sys.restore_refused(), None);
        }
    }

    /// The device is the dump's `path`, else the one of its name.
    #[test]
    fn mark_reads_the_partitions_path() {
        let t = Tree::new("rawpart-path");
        t.file("/dev/vda3", [1; 8]).file("/dev/other", [2; 8]);
        let named = usr("vda3", A, 8);
        let at_path = named.clone().set("path", "/dev/other");
        let mut disks = [disk("gpt", vec![named, at_path]).build()];
        mark_all(&sys(&t, true), &mut disks);
        assert_eq!(sha_of(&disks[0], 0), Some(sha256_hex(&[1; 8]).as_str()));
        assert_eq!(sha_of(&disks[0], 1), Some(sha256_hex(&[2; 8]).as_str()));
    }

    /// Marks a partition of 4096 bytes whose device holds HAS bytes (None: it
    /// isn't there), as root or not: it is marked and a source, but without a
    /// SHA-256, which is a refusal (REFUSED) after the warnings BEFORE it.
    fn check_unhashed(has: Option<usize>, root: bool, before: &[&str], refused: &str) {
        // autorewritten
        let t = Tree::new("rawpart-unread");
        if let Some(len) = has {
            t.file("/dev/vda3", data(len));
        }
        let sys = sys(&t, root);
        let mut disks = [disk("gpt", vec![usr("vda3", A, 4096)]).build()];
        assert_eq!(mark_all(&sys, &mut disks).len(), 1);
        let raw = raw_of(&disks[0], 0).unwrap();
        assert_eq!(raw.get("sha256"), Some(&Value::Null));
        assert_eq!(sys.warnings(), [before, &[refused]].concat());
        let refusal = Obj::new().set("text", refused).set("accept", Value::Null);
        assert_eq!(sys.restore_refused(), Some(vec![refusal.build()]));
    }

    #[test]
    fn a_partition_mark_cannot_read_has_no_sha256_and_is_a_refusal() {
        // autorewritten
        let unopened = "vda3: a raw partition, but dump couldn't open /dev/vda3 for its SHA-256 (not root?): load refuses a plan without it";
        check_unhashed(Some(4096), false, &[], unopened);
        let gone = format!("/dev/vda3: {}", no_such_file());
        check_unhashed(None, true, &[&gone], unopened);
        check_unhashed(
            Some(4095),
            true,
            &[
                "vda3: the device is 4095 bytes, its GPT entry 4096: the raw partition's image is the entry's",
            ],
            "vda3: a raw partition, but its 4096 bytes couldn't all be read for its SHA-256: load refuses a plan without it",
        );
    }

    #[test]
    fn a_partition_without_a_partuuid_is_left_as_it_is() {
        // autorewritten
        let t = Tree::new("rawpart-nouuid");
        t.file("/dev/vda4", data(8));
        let sys = sys(&t, true);
        let parts = vec![
            usr("vda3", A, 8).set("uuid", Value::Null),
            Obj::new().set("type", USR),
            // An empty one is one.
            usr("vda4", "", 8),
        ];
        let mut disks = [disk("gpt", parts).build()];
        assert_eq!(mark_all(&sys, &mut disks).len(), 1);
        assert_eq!((raw_of(&disks[0], 0), raw_of(&disks[0], 1)), (None, None));
        let image = raw_of(&disks[0], 2).and_then(|r| r.get_str("image"));
        assert_eq!(image, Some("/.bko-holt/rawpart/.img"));
        assert_eq!(
            sys.warnings(),
            ["vda3", ""].map(|name| format!(
                "{name} would be a raw partition, but its GPT entry has no PARTUUID: left as it is"
            ))
        );
        assert_eq!(sys.restore_refused(), None);
    }

    #[test]
    fn a_partition_without_a_size_is_marked_as_of_no_bytes() {
        // autorewritten
        let t = Tree::new("rawpart-nosize");
        t.file("/dev/vda3", "");
        // A text is no size.
        let parts = [Value::Null, Value::from("8")].map(|v| usr("vda3", A, 0).set("size_bytes", v));
        let mut disks = [disk("gpt", parts.to_vec()).build()];
        mark_all(&sys(&t, true), &mut disks);
        for i in [0, 1] {
            assert_eq!(raw_of(&disks[0], i).unwrap().get_u64("size_bytes"), Some(0));
            assert_eq!(sha_of(&disks[0], i), Some(sha256_hex(b"").as_str()));
        }
    }

    /// A mark that is there is replaced where it stands, or left alone.
    #[test]
    fn mark_replaces_the_marks_of_what_it_picks_only() {
        // autorewritten
        let t = Tree::new("rawpart-again");
        t.file("/dev/vda3", data(8));
        let old = usr("vda3", A, 8).set("raw_partition", "old").set("z", 1u8);
        let parts = vec![old.clone(), old.set("type", LINUX)];
        let mut disks = [disk("gpt", parts).build()];
        assert_eq!(mark_all(&sys(&t, true), &mut disks).len(), 1);
        assert_eq!(sha_of(&disks[0], 0), Some(sha256_hex(&data(8)).as_str()));
        let part = disks[0].at(&["partitions", "0"]).unwrap();
        let (last, _) = part.as_object().unwrap().last().unwrap();
        assert_eq!(last, "z");
        assert_eq!(raw_of(&disks[0], 1), Some(&Value::from("old")));
    }

    #[test]
    fn of_layout_lists_the_raw_partitions_of_mapped_disks() {
        // autorewritten
        let raw = |name: &str, uuid: &str| marked(name, uuid, b"x");
        let zvol = disk("gpt", vec![raw("zd0p1", A)]).set("links", vec!["/dev/zvol/tank/vm"]);
        let v = layout(vec![
            disk(
                "gpt",
                vec![
                    raw("vda1", &A.to_ascii_uppercase()),
                    usr("vda2", B, 1),
                    raw("vda3", B).set("raw_partition", Value::Null),
                    Obj::new().set("raw_partition", "any"),
                ],
            ),
            disk("gpt", vec![raw("ram0p1", A)]).set("kind", "ram"),
            zvol,
            Obj::new(),
            disk("gpt", vec![raw("vdb1", C)]),
        ]);
        let mark = marked("", "", b"x").build().get("raw_partition").cloned();
        let mark = mark.unwrap();
        let want = [
            ("vda1", A, mark.clone()),
            ("", "", Value::from("any")),
            ("vdb1", C, mark),
        ];
        assert_eq!(
            of_layout(&v),
            want.map(|(name, uuid, r)| (name.to_string(), uuid.to_string(), r))
        );
        assert_eq!(of_layout(&json("{}")), []);
    }

    #[test]
    fn ram_disks_and_zfs_volumes_are_unmapped() {
        // autorewritten
        for (d, want) in [
            (r#"{"kind": "ram"}"#, true),
            (r#"{"kind": "RAM"}"#, false),
            (r#"{"kind": "disk", "links": ["/dev/zvol/tank/vm"]}"#, true),
            (r#"{"links": ["/dev/disk/x", "/dev/zvol/t"]}"#, true),
            (r#"{"kind": "disk", "links": ["/dev/disk/zvol/x"]}"#, false),
            (r#"{"links": ["/x/dev/zvol/t", "/dev/zvolx"]}"#, false),
            ("{}", false),
        ] {
            assert_eq!(unmapped_kind(&json(d)), want, "{d}");
        }
    }

    #[test]
    fn an_images_path_is_its_partuuid_in_lower_case() {
        assert_eq!(RAWPART_DIR, "/.bko-holt/rawpart");
        // Only ASCII letters have a case here.
        assert_eq!(
            image_path("AB-C\u{c9}"),
            "/.bko-holt/rawpart/ab-c\u{c9}.img"
        );
    }

    #[test]
    fn a_sha256_is_64_hex_digits() {
        // autorewritten
        for (h, want) in [
            ("0123456789abcdef".repeat(4), true),
            ("0123456789ABCDEF".repeat(4), true),
            ("a".repeat(63), false),
            ("a".repeat(65), false),
            (format!("{}g", "a".repeat(63)), false),
            (format!("{} ", "a".repeat(63)), false),
            (String::new(), false),
        ] {
            assert_eq!(is_sha256(&h), want, "{h:?}");
        }
    }

    // ---- staging: one image, and its directory ----

    /// Copies a device that holds DEV, all of it, and checks the image.
    /// Returns the bytes that the image and the device's file take on the disk.
    fn check_copy(dev: &[u8], case: &str) -> (u64, u64) {
        // autorewritten
        let t = Tree::new("rawpart-copy");
        t.file("/dev/x", dev);
        let out = t.p("/x.img");
        let sha256 = copy_sparse(&t.p("/dev/x"), &out, dev.len() as u64);
        assert_eq!(sha256, Ok(sha256_hex(dev)), "{case}");
        assert!(fs::read(&out).unwrap() == dev, "{case}: other bytes");
        assert_eq!(mode(&out), 0o600, "{case}");
        let used = |p: &Path| fs::metadata(p).unwrap().blocks() * 512;
        (used(&out), used(&t.p("/dev/x")))
    }

    #[test]
    fn copy_sparse_copies_every_size() {
        for size in [0, 1, 4095, 4096, 4097, MIB - 1, MIB, MIB + 1, 2 * MIB + 5] {
            check_copy(&data(size), &format!("{size} bytes of data"));
            check_copy(&vec![0; size], &format!("{size} zeros"));
        }
    }

    #[test]
    fn copy_sparse_writes_a_block_for_a_single_byte() {
        let size = MIB + 3 * 4096 + 10;
        for at in [0, 1, 4095, 4096, MIB - 1, MIB, MIB + 4096, size - 1] {
            let mut dev = vec![0; size];
            dev[at] = 1;
            check_copy(&dev, &format!("a byte at {at}"));
        }
    }

    /// `Tree` leaves the same holes in the device's file, so that one shows
    /// what this file system takes for the data.
    #[test]
    fn copy_sparse_leaves_each_4_kib_block_of_zeros_a_hole() {
        // autorewritten
        // Room for what the file system itself needs.
        const SPARE: u64 = 64 << 10;
        let mut every_second = data(2 * MIB);
        for block in every_second.chunks_mut(4096).step_by(2) {
            block.fill(0);
        }
        for (dev, bytes) in [(vec![0; 2 * MIB], 0), (every_second, MIB as u64)] {
            let (image, device) = check_copy(&dev, "holes");
            assert!(
                image <= device.max(bytes) + SPARE,
                "{image} {device} {bytes}"
            );
        }
    }

    /// A pipe gives at most 64 KiB at a read.
    #[test]
    fn copy_sparse_goes_on_after_a_short_read() {
        // autorewritten
        use std::io::Write;
        use std::os::fd::AsRawFd;
        let t = Tree::new("rawpart-pipe");
        let out = t.p("/x.img");
        let img = &data(2 * MIB + 5000);
        let (reader, mut writer) = io::pipe().unwrap();
        let dev = PathBuf::from(format!("/dev/fd/{}", reader.as_raw_fd()));
        let sha256 = std::thread::scope(|s| {
            // (It fails if the copy ends first: no reader is left then.)
            s.spawn(move || writer.write_all(img));
            let sha256 = copy_sparse(&dev, &out, img.len() as u64);
            drop(reader);
            sha256
        });
        assert_eq!(sha256, Ok(sha256_hex(img)));
        assert!(fs::read(&out).unwrap() == *img, "other bytes");
    }

    #[test]
    fn copy_sparse_says_where_the_device_ended() {
        // autorewritten
        let t = Tree::new("rawpart-short");
        let dev = t.p("/dev/x");
        for (has, size) in [(0, 1), (1000, 4096), (MIB, MIB + 1), (MIB + 7, 3 * MIB)] {
            t.file("/dev/x", data(has));
            assert_eq!(
                copy_sparse(&dev, &t.p("/x.img"), size as u64),
                Err(format!(
                    "{}: ended after {has} bytes, not {size}",
                    dev.display()
                ))
            );
        }
    }

    #[test]
    fn copy_sparse_takes_only_the_first_bytes_of_a_larger_device() {
        let t = Tree::new("rawpart-larger");
        let img = data(9000);
        t.file("/dev/x", &img);
        let out = t.p("/x.img");
        let sha256 = copy_sparse(&t.p("/dev/x"), &out, 5000);
        assert_eq!(sha256, Ok(sha256_hex(&img[..5000])));
        assert_eq!(fs::read(&out).unwrap(), img[..5000]);
    }

    /// Nothing is written through what was at OUT, a symbolic or a hard link.
    #[test]
    fn copy_sparse_makes_its_file_anew() {
        // autorewritten
        let t = Tree::new("rawpart-anew");
        t.file("/dev/x", b"new").file("/outside", b"keep it");
        let (out, outside) = (t.p("/x.img"), t.p("/outside"));
        chmod(&outside, 0o644);
        for kind in ["symbolic", "hard"] {
            let _ = fs::remove_file(&out);
            if kind == "symbolic" {
                symlink(&outside, &out).unwrap();
            } else {
                fs::hard_link(&outside, &out).unwrap();
            }
            copy_sparse(&t.p("/dev/x"), &out, 3).unwrap();
            assert!(fs::symlink_metadata(&out).unwrap().is_file(), "{kind}");
            assert_eq!(fs::read(&out).unwrap(), b"new", "{kind}");
            assert_eq!(mode(&out), 0o600, "{kind}");
            assert_eq!(fs::read(&outside).unwrap(), b"keep it", "{kind}");
            assert_eq!(mode(&outside), 0o644, "{kind}");
        }
    }

    #[test]
    fn copy_sparse_names_the_file_that_failed() {
        // autorewritten
        let t = Tree::new("rawpart-ioerr");
        t.file("/dev/x", b"new").file("/old.img", b"old").dir("/d");
        let (dev, dir) = (t.p("/dev/x"), t.p("/d"));
        // DEV is opened first: without it OUT stays.
        let (gone, old) = (t.p("/dev/gone"), t.p("/old.img"));
        assert_eq!(
            copy_sparse(&gone, &old, 3),
            Err(failed(&gone, &no_such_file()))
        );
        assert_eq!(fs::read(&old).unwrap(), b"old");
        // A directory opens, but doesn't read.
        let e = fs::read(&dir).unwrap_err();
        assert_eq!(
            copy_sparse(&dir, &old, 3),
            Err(format!("{}: reading at 0: {e}", dir.display()))
        );
        // OUT can't be unlinked, or not be made.
        let e = fs::remove_file(&dir).unwrap_err();
        assert_eq!(copy_sparse(&dev, &dir, 3), Err(failed(&dir, &e)));
        let nowhere = t.p("/nowhere/x.img");
        assert_eq!(
            copy_sparse(&dev, &nowhere, 3),
            Err(failed(&nowhere, &no_such_file()))
        );
    }

    #[test]
    fn private_dir_is_made_or_made_private() {
        // autorewritten
        let t = Tree::new("rawpart-dir");
        let new = t.p("/a/b/c");
        assert_eq!(private_dir(&new), Ok(()));
        assert_eq!(mode(&new), 0o700);
        t.file("/there/file", b"keep");
        let there = t.p("/there");
        for m in [0o755, 0o1777, 0o500, 0o700] {
            chmod(&there, m);
            assert_eq!(private_dir(&there), Ok(()));
            assert_eq!(mode(&there), 0o700, "{m:o}");
        }
        assert_eq!(names(&there), ["file"]);
    }

    #[test]
    fn private_dir_refuses_what_is_no_directory() {
        // autorewritten
        let t = Tree::new("rawpart-nodir");
        t.dir("/real")
            .symlink("/link", "real")
            .symlink("/dangling", "gone")
            .file("/file", b"keep");
        chmod(&t.p("/real"), 0o755);
        let link = t.p("/link");
        assert_eq!(
            private_dir(&link),
            Err(format!(
                "{}: not a directory (a symbolic link is refused)",
                link.display()
            ))
        );
        assert_eq!(mode(&t.p("/real")), 0o755);
        for no in ["/file", "/dangling", "/file/sub"] {
            let p = t.p(no);
            let e = fs::create_dir_all(&p).unwrap_err();
            assert_eq!(private_dir(&p), Err(failed(&p, &e)), "{no}");
        }
        assert_eq!(names(t.root()), ["dangling", "file", "link", "real"]);
    }

    // ---- staging: a layout ----

    /// A tree with the partitions' devices in /by-partuuid, to stage in
    /// /stage.
    struct Stage(Tree);

    impl Stage {
        fn new(tag: &str, devices: &[(&str, &[u8])]) -> Self {
            let t = Tree::new(tag);
            t.dir("/by-partuuid");
            for (uuid, img) in devices {
                t.file(&format!("/by-partuuid/{uuid}"), img);
            }
            Self(t)
        }
        fn dir(&self) -> PathBuf {
            self.0.p("/stage")
        }
        fn run_in(&self, dir: &Path, parts: Vec<Obj>) -> Result<Vec<Staged>, String> {
            let v = layout(vec![disk("gpt", parts)]);
            stage(&v, dir, &self.0.p("/by-partuuid"))
        }
        fn run(&self, parts: Vec<Obj>) -> Result<Vec<Staged>, String> {
            self.run_in(&self.dir(), parts)
        }
    }

    /// PART with KEY of its `raw_partition` set to V.
    fn with_raw(part: Obj, key: &str, v: impl Into<Value>) -> Obj {
        let mut part = part.build();
        part.get_mut("raw_partition").unwrap().put(key, v);
        let Value::Obj(fields) = part else {
            unreachable!()
        };
        Obj(fields)
    }

    #[test]
    fn stage_copies_each_image_and_reports_it() {
        // autorewritten
        let (a, b) = (data(5000), data(MIB + 1));
        let s = Stage::new("rawpart-stage", &[(A, &a), (B, &b)]);
        // The PARTUUID and the SHA-256 count in either case; an empty slot
        // needs neither, nor a device.
        let upper = |uuid: &str, img: &[u8]| {
            let p = marked("vda3", &uuid.to_ascii_uppercase(), img);
            with_raw(p, "sha256", sha256_hex(img).to_ascii_uppercase())
        };
        let empty = with_raw(marked("vda4", "", b""), "empty", true);
        let staged = |uuid: &str, img: &[u8]| Staged {
            partuuid: uuid.to_string(),
            file: s.dir().join(format!("{uuid}.img")),
            bytes: img.len() as u64,
            sha256: sha256_hex(img),
        };
        assert_eq!(
            s.run(vec![
                marked("vda5", B, &b),
                with_raw(empty, "sha256", Value::Null),
                upper(A, &a)
            ]),
            Ok(vec![staged(B, &b), staged(A, &a)])
        );
        assert_eq!(names(&s.dir()), [A, B].map(|u| format!("{u}.img")));
        assert_eq!(mode(&s.dir()), 0o700);
        for (uuid, img) in [(A, &a), (B, &b)] {
            let file = s.dir().join(format!("{uuid}.img"));
            assert!(fs::read(&file).unwrap() == *img, "{uuid}");
            assert_eq!(mode(&file), 0o600, "{uuid}");
        }
    }

    #[test]
    fn only_true_makes_an_empty_slot() {
        // autorewritten
        let s = Stage::new("rawpart-empty", &[(A, b"abc")]);
        for (empty, images) in [
            (Value::from(true), 0),
            (Value::from(false), 1),
            (Value::from("true"), 1),
            (Value::Null, 1),
        ] {
            let part = with_raw(marked("vda3", A, b"abc"), "empty", empty.clone());
            assert_eq!(s.run(vec![part]).unwrap().len(), images, "{empty:?}");
        }
    }

    #[test]
    fn stage_makes_an_empty_image_of_no_bytes() {
        // autorewritten
        let s = Stage::new("rawpart-nobytes", &[(A, b"abc")]);
        let zero = marked("vda3", A, b"");
        for part in [
            zero.clone(),
            with_raw(zero.clone(), "size_bytes", Value::Null),
            with_raw(zero.clone(), "size_bytes", "3"),
        ] {
            assert_eq!(s.run(vec![part]).unwrap()[0].bytes, 0);
            let image = s.dir().join(format!("{A}.img"));
            assert_eq!(fs::read(image).unwrap(), b"");
        }
    }

    #[test]
    fn stage_removes_only_its_own_other_images_from_dir() {
        // autorewritten
        let s = Stage::new("rawpart-stale", &[(A, b"abc")]);
        let others = ["notes", "x.IMG", "x.img.bak", "ximg"];
        let own = [A, B, MBR].map(|u| format!("{u}.img"));
        for name in others.iter().copied().chain(own.iter().map(String::as_str)) {
            s.0.file(&format!("/stage/{name}"), b"stale");
        }
        chmod(&s.dir(), 0o755);
        s.run(vec![marked("vda3", A, b"abc")]).unwrap();
        let image = format!("{A}.img");
        assert_eq!(names(&s.dir()), [&[image.as_str()], &others[..]].concat());
        assert_eq!(fs::read(s.dir().join(&image)).unwrap(), b"abc");
        assert_eq!(mode(&s.dir()), 0o700);
        // A layout without raw partitions leaves no image.
        assert_eq!(s.run(vec![]), Ok(vec![]));
        assert_eq!(names(&s.dir()), others);
    }

    /// A folder of somebody's disk images, given by mistake, stays as it is.
    #[test]
    fn stage_refuses_a_dir_with_an_image_it_cannot_have_made() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let s = Stage::new("rawpart-foreign", &[(A, b"abc")]);
        s.0.file("/kept", b"kept");
        let check = |case: &str, name: &OsStr, make: &dyn Fn(&Path)| {
            let dir = s.0.p(&format!("/{case}"));
            fs::create_dir(&dir).unwrap();
            fs::write(dir.join(format!("{B}.img")), b"old").unwrap();
            make(&dir.join(name));
            chmod(&dir, 0o755);
            let before = fs::read_dir(&dir).unwrap().count();
            // With a raw partition to stage, and with none.
            for parts in [vec![marked("vda3", A, b"abc")], vec![]] {
                assert_eq!(
                    s.run_in(&dir, parts),
                    Err(format!(
                        "{}: {name:?} in it isn't an image rawpart-stage made (an ordinary file, PARTUUID.img), so nothing there was touched: give rawpart-stage a directory of its own",
                        dir.display()
                    ))
                );
                assert_eq!(fs::read_dir(&dir).unwrap().count(), before, "{name:?}");
                assert!(fs::symlink_metadata(dir.join(name)).is_ok(), "{name:?}");
                assert_eq!(mode(&dir), 0o755, "{name:?}");
            }
        };
        let foreign = [
            "vm.img".to_string(),
            ".img".to_string(),
            // An image's name is in lower case.
            format!("{}.img", A.to_ascii_uppercase()),
            format!("{A}-1.img"),
            format!("{}.img", A.replace('-', "")),
            format!("{}.img", A.replace('a', "g")),
            "0a1b2c3d.img".to_string(),
            "0a1b2c3d-001.img".to_string(),
        ];
        for (i, name) in foreign.iter().enumerate() {
            check(&format!("name{i}"), OsStr::new(name), &|p| {
                fs::write(p, b"vm").unwrap();
            });
        }
        check("bytes", OsStr::from_bytes(b"\xff.img"), &|p| {
            fs::write(p, b"vm").unwrap();
        });
        // Not ordinary files, whether this layout has such an image or not.
        for (i, uuid) in [A, C].into_iter().enumerate() {
            let name = format!("{uuid}.img");
            let name = OsStr::new(&name);
            check(&format!("link{i}"), name, &|p| {
                symlink("../kept", p).unwrap();
            });
            check(&format!("dir{i}"), name, &|p| fs::create_dir(p).unwrap());
        }
        assert_eq!(fs::read(s.0.p("/kept")).unwrap(), b"kept");
    }

    #[test]
    fn stage_opens_every_device_before_it_touches_dir() {
        let s = Stage::new("rawpart-missing", &[(A, b"aaa")]);
        let old = [A, B, C].map(|u| format!("{u}.img"));
        for name in &old {
            s.0.file(&format!("/used/{name}"), b"old");
        }
        let used = s.0.p("/used");
        chmod(&used, 0o755);
        let dev = s.0.p(&format!("/by-partuuid/{B}"));
        for dir in [&used, &s.0.p("/new/stage")] {
            let parts = vec![marked("vda1", A, b"aaa"), marked("vda2", B, b"bbb")];
            assert_eq!(
                s.run_in(dir, parts),
                Err(format!("vda2: {}", failed(&dev, &no_such_file())))
            );
        }
        assert!(!s.0.p("/new").exists());
        assert_eq!(names(&used), old);
        for name in &old {
            assert_eq!(fs::read(used.join(name)).unwrap(), b"old", "{name}");
        }
        assert_eq!(mode(&used), 0o755);
    }

    /// Each refusal comes before DIR is made or touched, for a later
    /// partition as for the first (ext-audit 002).
    #[test]
    fn stage_refuses_a_bad_layout_before_it_writes() {
        // autorewritten
        let s = Stage::new("rawpart-refused", &[(A, b"abc")]);
        s.0.file("/used/old.img", b"stale");
        chmod(&s.0.p("/used"), 0o755);
        let good = marked("vda3", A, b"abc");
        let check = |bad: Obj, want: &str| {
            for dir in [s.dir(), s.0.p("/used")] {
                let got = s.run_in(&dir, vec![good.clone(), bad.clone()]);
                assert_eq!(got, Err(want.to_string()));
            }
            assert!(!s.dir().exists(), "{want}");
            assert_eq!(names(&s.0.p("/used")), ["old.img"], "{want}");
            assert_eq!(mode(&s.0.p("/used")), 0o755, "{want}");
        };
        let sha256 = |v: Value| with_raw(marked("vda4", B, b"x"), "sha256", v);
        let uuid = |u: &str| marked("vda4", u, b"x");

        for none in [uuid(""), uuid("").set("uuid", Value::Null)] {
            // It is the first of several faults that counts.
            check(
                with_raw(none, "sha256", Value::Null),
                "vda4: a raw partition without a PARTUUID",
            );
        }
        for bad in ["../x", "a/b", "..", "a b", "a.b", "a_b", "\u{e9}"] {
            check(
                with_raw(uuid(bad), "sha256", Value::Null),
                &format!("vda4: its PARTUUID {bad:?} isn't one (ASCII letters, digits and -)"),
            );
        }
        for none in [Value::Null, Value::from(""), Value::from(1u8)] {
            check(
                sha256(none),
                &format!("vda4 ({B}): the dump has no SHA-256 for it (dump as root)"),
            );
        }
        for bad in ["zz".to_string(), "a".repeat(63), "a".repeat(65)] {
            check(
                sha256(Value::from(bad.as_str())),
                &format!(
                    "vda4 ({B}): the dump's SHA-256 for it, {bad:?}, isn't one (64 hex digits)"
                ),
            );
        }
    }

    /// Stages A, B and C, of three bytes each, where B's device holds DEV:
    /// the error, and which images are left of those earlier runs made
    /// (ext-audit 009).
    fn check_failed_image(dev: &[u8], want: impl Fn(&Path) -> String) {
        // autorewritten
        let device = format!("/by-partuuid/{B}");
        let s = Stage::new("rawpart-failed", &[(A, b"aaa"), (B, dev), (C, b"ccc")]);
        for uuid in [A, B, C, MBR] {
            s.0.file(&format!("/stage/{uuid}.img"), b"old");
        }
        assert_eq!(
            s.run(vec![
                marked("vda1", A, b"aaa"),
                marked("vda2", B, b"bbb"),
                marked("vda3", C, b"ccc"),
            ]),
            Err(want(&s.0.p(&device)))
        );
        // A's is new, B's is gone, C's turn never came, and the one of an
        // earlier layout goes only after them all.
        assert_eq!(names(&s.dir()), [MBR, A, C].map(|u| format!("{u}.img")));
        let image = |uuid: &str| fs::read(s.dir().join(format!("{uuid}.img"))).unwrap();
        assert_eq!([A, C, MBR].map(image), [&b"aaa"[..], b"old", b"old"]);
    }

    #[test]
    fn stage_leaves_no_image_that_is_not_the_dumps() {
        // autorewritten
        check_failed_image(b"bxb", |_| {
            format!(
                "vda2 ({B}): its SHA-256 is {} now, {} in the dump: it changed since, so dump again",
                sha256_hex(b"bxb"),
                sha256_hex(b"bbb")
            )
        });
        check_failed_image(b"bb", |dev| {
            format!("vda2: {}: ended after 2 bytes, not 3", dev.display())
        });
    }

    /// A trailing slash, or `/.`, would have lstat follow the link.
    #[test]
    fn stage_refuses_a_link_for_dir_however_it_is_written() {
        // autorewritten
        let s = Stage::new("rawpart-link", &[(A, b"abc")]);
        s.0.file("/real/vm.img", b"keep").symlink("/link", "real");
        let real = s.0.p("/real");
        chmod(&real, 0o755);
        let link = s.0.p("/link").display().to_string();
        for end in ["", "/", "//", "/.", "/./"] {
            let dir = PathBuf::from(format!("{link}{end}"));
            assert_eq!(
                s.run_in(&dir, vec![marked("vda3", A, b"abc")]),
                Err(format!(
                    "{link}: not a directory (a symbolic link is refused)"
                )),
                "{end}"
            );
            assert_eq!(names(&real), ["vm.img"], "{end}");
            assert_eq!(mode(&real), 0o755, "{end}");
        }
        // A directory may be written so.
        let dir = PathBuf::from(format!("{}/", s.dir().display()));
        let staged = s.run_in(&dir, vec![marked("vda3", A, b"abc")]).unwrap();
        assert_eq!(staged[0].file, s.dir().join(format!("{A}.img")));
    }

    // ---- the command ----

    const CHILD_ARGS: &str = "BKO_HOLT_TEST_RAWPART_STAGE";
    const CHILD_START: &str = "\n-- rawpart-stage --\n";
    const USAGE: &str = "usage: bko-holt rawpart-stage [--dev-dir DIR] LAYOUT DIR";

    /// Not a test by itself: in the process `run_main` starts, this is `main`
    /// with the arguments it was given.
    #[test]
    fn child_runs_main() {
        if let Ok(args) = std::env::var(CHILD_ARGS) {
            let args: Vec<_> = args.lines().map(str::to_string).collect();
            print!("{CHILD_START}");
            std::process::exit(main(&args).into());
        }
    }

    /// `main` with ARGS in a process of its own: its exit code, standard
    /// output and standard error.
    fn run_main(args: &[&str]) -> (i32, String, String) {
        // autorewritten
        let (_, module) = module_path!().split_once("::").unwrap();
        let o = std::process::Command::new(std::env::current_exe().unwrap())
            .args([&format!("{module}::child_runs_main"), "--exact"])
            .args(["--nocapture", "--test-threads=1"])
            .env(CHILD_ARGS, args.join("\n"))
            .output()
            .unwrap();
        let out = String::from_utf8(o.stdout).unwrap();
        let (_, out) = out.split_once(CHILD_START).unwrap();
        let err = String::from_utf8(o.stderr).unwrap();
        (o.status.code().unwrap(), out.to_string(), err)
    }

    #[test]
    fn bad_arguments_are_answered_with_the_usage() {
        // autorewritten
        for args in [
            &[][..],
            &["l"],
            &["l", "d", "more"],
            &["--dev-dir"],
            &["l", "d", "--dev-dir"],
            &["--dev-dir", "x", "l"],
            // The word after --dev-dir is its directory, whatever it is.
            &["--dev-dir", "--help"],
            &["--dev-dir=x", "l", "d"],
            &["-x", "l", "d"],
            &["l", "-"],
            &["-x", "--help"],
        ] {
            let want = (2, String::new(), format!("{USAGE}\n"));
            assert_eq!(run_main(args), want, "{args:?}");
        }
    }

    #[test]
    fn help_goes_to_standard_output() {
        let help = format!(
            "{USAGE}\n\nCopies the raw partitions a bko-holt dump lists (storage.disks[].partitions[].raw_partition, not the empty slots) sparse into DIR as PARTUUID.img, each checked against the dump's size and SHA-256, and then removes the images an earlier layout left there.  Give it a DIR of its own: one with any other .img file is refused.  Bind-mount DIR at TREE/.bko-holt/rawpart while backing up TREE.\n"
        );
        for args in [&["-h"][..], &["--help"], &["l", "-h", "-x"]] {
            let want = (0, help.clone(), String::new());
            assert_eq!(run_main(args), want, "{args:?}");
        }
    }

    #[test]
    fn main_stages_the_layout_in_the_file() {
        // autorewritten
        let s = Stage::new("rawpart-main", &[(A, b"aaaa"), (B, b"bb")]);
        let parts = vec![marked("vda1", A, b"aaaa"), marked("vda2", B, b"bb")];
        let text = layout(vec![disk("gpt", parts)]).pretty();
        s.0.file("/layout.json", text);
        let at = |abs: &str| s.0.p(abs).display().to_string();
        let (file, dir, devs) = (at("/layout.json"), at("/stage"), at("/by-partuuid"));
        let want = (
            0,
            format!(
                "{A} 4 {}\n{B} 2 {}\n",
                sha256_hex(b"aaaa"),
                sha256_hex(b"bb")
            ),
            format!("bko-holt rawpart-stage: 2 raw partition images in {dir}\n"),
        );
        for args in [
            &["--dev-dir", &devs, &file, &dir][..],
            // The last of two counts.
            &[&file, "--dev-dir", "/gone", &dir, "--dev-dir", &devs],
        ] {
            assert_eq!(run_main(args), want, "{args:?}");
        }
        assert_eq!(names(&s.dir()), [A, B].map(|u| format!("{u}.img")));
    }

    #[test]
    fn main_says_what_failed() {
        // autorewritten
        let s = Stage::new("rawpart-mainfail", &[]);
        let t = &s.0;
        t.file("/bad.json", "{")
            .file("/latin1.json", b"\"\xe9\"")
            .file(
                "/layout.json",
                layout(vec![disk("gpt", vec![marked("vda3", A, b"abc")])]).compact(),
            );
        let dir = s.dir().display().to_string();
        let check = |name: &str, want: &str| {
            let file = t.p(name).display().to_string();
            assert_eq!(
                run_main(&[&file, &dir]),
                (
                    1,
                    String::new(),
                    format!("bko-holt rawpart-stage: {}\n", want.replace("FILE", &file))
                )
            );
        };
        check("/gone.json", &format!("FILE: {}", no_such_file()));
        let e = crate::json::parse("{").unwrap_err();
        check("/bad.json", &format!("FILE: {e}"));
        // A layout may be larger than what `Sys` reads: all of it is parsed.
        let big = fs::File::create(t.p("/big.json")).unwrap();
        big.set_len(crate::sys::READ_MAX + 1).unwrap();
        let e = crate::json::parse("\0").unwrap_err();
        check("/big.json", &format!("FILE: {e}"));
        let e = String::from_utf8(b"\"\xe9\"".to_vec()).unwrap_err();
        check("/latin1.json", &format!("FILE: {e}"));
        // Without --dev-dir the devices are the running system's.
        let dev = format!("/dev/disk/by-partuuid/{A}");
        check("/layout.json", &format!("vda3: {dev}: {}", no_such_file()));
        assert!(!s.dir().exists());
    }
}
