//! format's read-back (layload.md, "Feature sets"): each filesystem and
//! swap area, once made, is read with bko-holt dump's own probe and held to
//! the source's content in the layout: its type, UUID, label, block size
//! and the features mkfs could have chosen.  A difference stops the stage.
//! It's the guard against a rescue image's mkfs that turns something on
//! by default which load didn't name (mkfs.f2fs can't even be asked to
//! leave a feature off).
//!
//! Also plan's check 4: a feature the probes can't name is one load can't
//! ask mkfs for, so the plan refuses it.

use super::commands::{
    BTRFS_FEATURES, EXT_SETTABLE, F2FS_SETTABLE, bcachefs_version, ext_orphan_blocks,
    ext_superseded, xfs_ascii_ci,
};
use crate::json::Value;
use crate::sys::Sys;
use std::collections::BTreeSet;

/// The types format makes and reads back.
pub fn reads_back(ty: &str) -> bool {
    // autoreviewed: original kept
    matches!(
        ty,
        "ext2"
            | "ext3"
            | "ext4"
            | "xfs"
            | "btrfs"
            | "f2fs"
            | "nilfs2"
            | "jfs"
            | "vfat"
            | "msdos"
            | "swap"
            | "bcachefs"
    )
}

/// A name a probe gives a feature bit it doesn't know: ext's `FEATURE_C13`
/// (e2fsprogs' own spelling), XFS's `incompat_bit15`, btrfs's `compat_ro_bit9`,
/// F2FS's `feature_bit20`, NILFS2's `compat_bit3`.
pub fn is_unnamed(f: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if let Some(r) = f.strip_prefix("FEATURE_") {
        return r.len() > 1 && matches!(r.as_bytes()[0], b'C' | b'I' | b'R') && digits(&r[1..]);
    }
    f.rsplit_once("_bit").is_some_and(|(_, n)| digits(n))
}

/// Every feature a content records: `features`, and btrfs's
/// `compat_ro_features`.
pub(super) fn features(c: &Value) -> Vec<String> {
    ["features", "compat_ro_features"]
        .iter()
        .flat_map(|k| c.get(k).and_then(Value::as_array).into_iter().flatten())
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

/// The source's features no probe can name (plan's check 4).
pub fn unnamed(c: &Value) -> Vec<String> {
    features(c).into_iter().filter(|f| is_unnamed(f)).collect()
}

/// Whether feature F of a TY filesystem is one the read-back holds to the
/// source's: one load asks mkfs for, or one mkfs could turn on by itself (a
/// bit the probe can't name).  Not one that records state (ext's
/// `needs_recovery` and `orphan_present`, XFS's needsrepair), nor one mkfs
/// can't set (btrfs's `compress_zstd`, F2FS's `atomic_write`).  ext's
/// `uninit_bg` is held to the source's unless its `metadata_csum`
/// supersedes it (`differences`, `ext_superseded`).
/// XFS's `meta_uuid` records that the UUID was changed after mkfs; the UUID
/// itself is compared.
fn comparable(ty: &str, f: &str) -> bool {
    // autoreviewed: original kept
    if is_unnamed(f) {
        return true;
    }
    match ty {
        "ext2" | "ext3" | "ext4" => EXT_SETTABLE.contains(&f),
        "xfs" => !matches!(f, "needsrepair" | "meta_uuid"),
        "btrfs" => f == "mixed_groups" || BTRFS_FEATURES.iter().any(|(sb, _)| *sb == f),
        "f2fs" => F2FS_SETTABLE.contains(&f),
        _ => true,
    }
}

/// The key that marks a WANT as the assemble stage's check of a new LUKS2
/// header's persistent flags (`luks2_flags_want`), not a content to read
/// back whole; no probe's content has it.
const FLAGS_CHECK: &str = "readback_of";

/// What the read-back after `cryptsetup open --persistent` (commands.rs,
/// `luks`) holds the new LUKS2 header to: the source's persistent flags
/// FLAGS (its `config_flags`), exactly.  cryptsetup's open exits 0 when it
/// can't write them ("Device activated but cannot make flags persistent.")
/// and writes only those the kernel reports active.
pub fn luks2_flags_want(flags: &Value) -> Value {
    crate::json::Obj::new()
        .set("type", "crypto_LUKS")
        .set("version", "2")
        .set("config_flags", flags.clone())
        .set(FLAGS_CHECK, "config_flags")
        .build()
}

fn is_flags_check(want: &Value) -> bool {
    want.get_str(FLAGS_CHECK) == Some("config_flags")
}

/// A content's LUKS2 persistent flags (`config_flags`, the header JSON's
/// names) as a set: their order and repeats don't count.
fn flag_set(c: &Value) -> BTreeSet<String> {
    c.get_arr("config_flags")
        .into_iter()
        .flatten()
        .map(|f| f.as_str().map_or_else(|| f.compact(), str::to_string))
        .collect()
}

fn listed(set: &BTreeSet<String>) -> String {
    if set.is_empty() {
        return "none".into();
    }
    set.iter().cloned().collect::<Vec<_>>().join(", ")
}

/// What differs between the persistent flags the source's LUKS2 header had
/// (WANT, `luks2_flags_want`) and those the header on DEV has now (GOT, as
/// the probe reads it): one sentence, naming both sets; nothing when they
/// are the same set.
pub fn luks2_flags(dev: &str, want: &Value, got: &Value) -> Vec<String> {
    // autorewritten
    let ty = got.get_str("type").unwrap_or_default();
    let version = got.get_str("version").unwrap_or_default();
    if (ty, version) != ("crypto_LUKS", "2") {
        let found = match ty {
            "" => "nothing bko-holt's probe knows".to_string(),
            "crypto_LUKS" => format!("LUKS{version}"),
            _ => ty.to_string(),
        };
        return vec![format!(
            "{dev}: reads back as {found}, not the LUKS2 container luksFormat just made"
        )];
    }
    if let Some(e) = got.get_str("json_error") {
        return vec![format!(
            "{dev}: its LUKS2 header's JSON area can't be read back ({e}), so its persistent flags can't be checked"
        )];
    }
    let (source, made) = (flag_set(want), flag_set(got));
    if source == made {
        return Vec::new();
    }
    let (missing, extra) = (&source - &made, &made - &source);
    let mut why = Vec::new();
    if !missing.is_empty() {
        why.push(format!("without {}", listed(&missing)));
    }
    if !extra.is_empty() {
        why.push(format!(
            "with {}, which the source's didn't have",
            listed(&extra)
        ));
    }
    vec![format!(
        "{dev}: its LUKS2 header's persistent flags (config.flags) read back as {}, not the source's {} ({}); cryptsetup open --persistent exits 0 even when it can't write them",
        listed(&made),
        listed(&source),
        why.join(", ")
    )]
}

/// The step's line in the plan.
pub fn line(dev: &str, content: &Value) -> String {
    // autorewritten
    if is_flags_check(content) {
        return format!(
            "# check: {dev}'s LUKS2 header has exactly the source's persistent flags ({}) (read back by bko-holt's own probe)\n",
            listed(&flag_set(content))
        );
    }
    let ty = content.get_str("type").unwrap_or("?");
    // The open stage's read-back of a container's member (load/open.rs).
    if super::open::is_container(ty) {
        let which = match (content.get_str("uuid"), content.get_str("label")) {
            (Some(uuid), _) => format!(" {uuid}"),
            (None, Some(label)) => format!(" named {label}"),
            (None, None) => String::new(),
        };
        return format!(
            "# check: {dev} is still the layout's {ty}{which} (read back by bko-holt's own probe), before it is opened\n"
        );
    }
    let held = match ty {
        "vfat" | "msdos" if content.get("mbr").is_some() => {
            "FAT size, sector count, sector and cluster size"
        }
        "vfat" | "msdos" => "FAT size, sector and cluster size",
        "swap" => "UUID, label and page size",
        "jfs" => "UUID, label and version",
        "bcachefs" => "UUID, label and on-disk version",
        // --reformat (reformat.rs): a new type, with the features it chose.
        _ if content.get("reformatted_from").is_some() => "UUID and the features --reformat chose",
        _ => "features",
    };
    format!("# check: {dev} is {ty} with the source's {held} (read back by bko-holt's own probe)\n")
}

/// The open stage's read-back (load/open.rs): DEV still holds the
/// layout's container WANT, as GOT reads.  Its type and identifier (an md
/// array's, a LUKS container's, an LVM physical volume's, a pool's GUID),
/// and where the open stage cleared the identifier (a pool that has a new
/// GUID here), the pool's name; nothing a run changes (md's event count,
/// a pool's txg).
pub fn identity(dev: &str, want: &Value, got: &Value) -> Vec<String> {
    // autoreviewed: original kept
    let ty = want.get("type").and_then(Value::as_str).unwrap_or_default();
    let got_ty = got.get("type").and_then(Value::as_str).unwrap_or_default();
    if ty != got_ty {
        return vec![format!(
            "{dev}: holds {}, not the layout's {ty}; left alone, nothing opened on it",
            if got_ty.is_empty() {
                "nothing bko-holt's probe knows"
            } else {
                got_ty
            }
        )];
    }
    let field = |v: &Value, k: &str| {
        v.get(k)
            .and_then(Value::as_str)
            .map(str::to_ascii_lowercase)
    };
    if let Some(w) = field(want, "uuid") {
        if field(got, "uuid").as_deref() != Some(w.as_str()) {
            return vec![format!(
                "{dev}: its {ty} is {}, not the layout's {w}; left alone, nothing opened on it",
                field(got, "uuid").unwrap_or_else(|| "without an identifier".into())
            )];
        }
    } else if ty == "zfs_member" {
        if let Some(w) = want.get("label").and_then(Value::as_str) {
            let g = got.get("label").and_then(Value::as_str);
            if g != Some(w) {
                return vec![format!(
                    "{dev}: a member of pool {}, not the layout's {w}; left alone, nothing opened on it",
                    g.unwrap_or("(no name)")
                )];
            }
        }
    }
    Vec::new()
}

/// The name the probe gives a filesystem of type TY: msdos is FAT too.
fn probed_type(ty: &str) -> &str {
    if ty == "msdos" { "vfat" } else { ty }
}

/// The fields that hold each type's block size (and FAT's FAT size, ext's
/// bigalloc cluster size).
fn geometry(want: &Value, ty: &str) -> &'static [&'static str] {
    // autorewritten
    match ty {
        "ext2" | "ext3" | "ext4" => &["block_size", "cluster_size"],
        "btrfs" => &["sector_size"],
        // A FAT on a whole disk is told its size (commands.rs, `fat_disk_kib`),
        // which mkfs.fat may take past the disk's end with only a warning.
        "vfat" | "msdos" if want.get("mbr").is_some() => &[
            "fat_bits",
            "bytes_per_sector",
            "sectors_per_cluster",
            "total_sectors",
        ],
        "vfat" | "msdos" => &["fat_bits", "bytes_per_sector", "sectors_per_cluster"],
        "swap" => &["page_size"],
        _ => &["block_size"],
    }
}

fn shown(v: Option<&Value>) -> String {
    match v {
        None => "none".into(),
        Some(Value::Str(s)) => format!("\"{s}\""),
        Some(other) => other.compact(),
    }
}

/// What differs between the source's content WANT and GOT, what the probe
/// reads from DEV now: one sentence each, naming DEV.
pub fn differences(dev: &str, want: &Value, got: &Value) -> Vec<String> {
    // autorewritten
    if is_flags_check(want) {
        return luks2_flags(dev, want, got);
    }
    let ty = want.get_str("type").unwrap_or_default();
    if super::open::is_container(ty) {
        return identity(dev, want, got);
    }
    let got_ty = got.get_str("type").unwrap_or_default();
    if probed_type(got_ty) != probed_type(ty) {
        return vec![format!(
            "{dev}: reads back as {got_ty}, not the source's {ty}"
        )];
    }
    let mut found = common_differences(ty, want, got);
    match ty {
        // load puts version 1 back after jfs_tune.
        "jfs" => found.extend(text_difference("superblock version", "version", want, got)),
        "bcachefs" => found.extend(bcachefs_difference(want, got)),
        "ext2" | "ext3" | "ext4" => {
            found.extend(errors_difference(want, got));
            found.extend(orphan_file_difference(want, got));
        }
        "xfs" => found.extend(asciici_difference(want, got)),
        _ => {}
    }
    found.extend(feature_differences(ty, want, got));
    found.iter().map(|d| [dev, ": ", d].concat()).collect()
}

fn not_the_sources(what: &str, got: &str, want: &str) -> String {
    format!("its {what} reads back as {got}, not the source's {want}")
}

/// WANT's text under KEY, called WHAT in the sentence, where GOT's is
/// another; nothing where WANT has none.
fn text_difference(what: &str, key: &str, want: &Value, got: &Value) -> Option<String> {
    let w = want.get_str(key)?;
    let g = got.get_str(key);
    (g != Some(w)).then(|| not_the_sources(what, g.unwrap_or("none"), w))
}

fn non_null<'a>(c: &'a Value, key: &str) -> Option<&'a Value> {
    c.get(key).filter(|v| !v.is_null())
}

/// What every type has: the UUID, the label and the geometry.
fn common_differences(ty: &str, want: &Value, got: &Value) -> Vec<String> {
    // autorewritten
    let mut found = Vec::new();
    if let Some(w) = want.get_str("uuid") {
        let g = got.get_str("uuid");
        if !g.is_some_and(|g| g.eq_ignore_ascii_case(w)) {
            found.push(not_the_sources("UUID", g.unwrap_or("none"), w));
        }
    }
    let (w, g) = (non_null(want, "label"), non_null(got, "label"));
    // A label the source hadn't is a difference too.
    if g != w {
        found.push(not_the_sources("label", &shown(g), &shown(w)));
    }
    for key in geometry(want, ty) {
        let (w, g) = (non_null(want, key), non_null(got, key));
        if w.is_some() && g != w {
            found.push(not_the_sources(key, &shown(g), &shown(w)));
        }
    }
    found
}

/// The version bcachefs format was asked for: the source's `version_min`,
/// or its version without one.  The version itself may be newer once a
/// newer kernel has mounted it.
fn bcachefs_difference(want: &Value, got: &Value) -> Option<String> {
    // autorewritten
    let asked = want
        .get("version_min")
        .or_else(|| want.get("version"))?
        .as_str()?;
    let version = bcachefs_version(asked)?;
    let made = got.get_str("version_min");
    (made.and_then(bcachefs_version) != Some(version)).then(|| {
        format!(
            "its version_min reads back as {}, not {asked}, the version format was asked for",
            made.unwrap_or("none")
        )
    })
}

/// The ext superblock's errors behaviour (tune2fs -e), one the probe named.
fn errors_difference(want: &Value, got: &Value) -> Option<String> {
    match want.get_str("errors_behavior")? {
        "continue" | "remount-ro" | "panic" => {
            text_difference("errors behaviour", "errors_behavior", want, got)
        }
        _ => None,
    }
}

/// The ext orphan file's size, where mke2fs was given one: the source's, and
/// not one that the kernel may refuse to mount.  What the probe can't read
/// is left to the mount.
fn orphan_file_difference(want: &Value, got: &Value) -> Option<String> {
    let asked = ext_orphan_blocks(want)?;
    let made = got.get_u64("orphan_file_blocks")?;
    (made != asked).then(|| {
        format!("its orphan file reads back as {made} blocks, not the {asked} mke2fs was asked for")
    })
}

/// XFS's ASCII case-insensitive names, a superblock version bit.
fn asciici_difference(want: &Value, got: &Value) -> Option<String> {
    const ASCIICI: &str = "asciici (case-insensitive names)";
    // A dump without the version's flags doesn't say.
    want.get("version_flags")?;
    match (xfs_ascii_ci(want), xfs_ascii_ci(got)) {
        (true, false) => Some(turned_off(ASCIICI, "xfs")),
        (false, true) => Some(turned_on(ASCIICI, "xfs")),
        _ => None,
    }
}

/// The features mkfs turned on, then those it turned off.
fn feature_differences(ty: &str, want: &Value, got: &Value) -> Vec<String> {
    // autorewritten
    let (had, made) = (features(want), features(got));
    let superseded = |f: &str| matches!(ty, "ext2" | "ext3" | "ext4") && ext_superseded(want, f);
    let on = made
        .iter()
        .filter(|f| comparable(ty, f) && !had.contains(f))
        .map(|f| turned_on(f, ty));
    let off = had
        .iter()
        .filter(|f| comparable(ty, f) && !made.contains(f) && !superseded(f))
        .map(|f| turned_off(f, ty));
    on.chain(off).collect()
}

fn turned_on(f: &str, ty: &str) -> String {
    format!(
        "made with {f}, which the source's {ty} didn't have: the rescue image's mkfs turned it on"
    )
}

fn turned_off(f: &str, ty: &str) -> String {
    format!("made without {f}, which the source's {ty} had: the rescue image's mkfs turned it off")
}

/// Reads DEV back and holds it to WANT, the source's content.
///
/// # Errors
/// Every difference, joined with "; ", or that DEV can't be read or has
/// nothing on it that the probe knows.
pub fn check(sys: &Sys, dev: &str, want: &Value) -> Result<(), String> {
    // autorewritten
    let src = sys
        .open_dev(&crate::other::node_path(sys, dev))
        .ok_or_else(|| format!("{dev}: can't be read back"))?;
    let found = crate::probe::probe_all(&src);
    let ty = probed_type(want.get_str("type").unwrap_or_default());
    // The signature of the source's type, ahead of any other the probe
    // finds there; without one, the first, which is the difference.
    let made = found
        .iter()
        .find(|c| c.kind == ty)
        .or(found.first())
        .ok_or_else(|| {
            let instead = if is_flags_check(want) {
                "the LUKS2 container luksFormat just made, so its persistent flags can't be checked"
                    .to_string()
            } else if super::open::is_container(ty) {
                format!("the layout's {ty}; left alone, nothing opened on it")
            } else {
                format!("the source's {ty}")
            };
            format!("{dev}: bko-holt's probe finds nothing on it, not {instead}")
        })?;
    let differences = differences(dev, want, &made.to_json());
    if differences.is_empty() {
        Ok(())
    } else {
        Err(differences.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytes::MemSource;
    use crate::json::parse;
    use crate::load::commands::Cmd;
    use crate::probe::{self, bcachefs, btrfs, ext, f2fs, fat, luks, misc, nilfs2, xfs};
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    const DEV: &str = "/dev/vdb2";

    /// What the probe reads from IMG, as the dump records it.
    fn content(img: Vec<u8>) -> Value {
        probe::probe_all(&MemSource(img))
            .first()
            .expect("a sample the probe knows")
            .to_json()
    }

    fn json(text: &str) -> Value {
        parse(text).unwrap()
    }

    /// SRC with KEY set to VALUE, as a dump of another filesystem could
    /// have it.
    fn with(src: &Value, key: &str, value: impl Into<Value>) -> Value {
        let mut v = src.clone();
        v.put(key, value);
        v
    }

    fn without(src: &Value, key: &str) -> Value {
        let mut kv = src.as_object().unwrap().clone();
        let before = kv.len();
        kv.retain(|(k, _)| k != key);
        assert!(kv.len() < before, "{key}: not in {src:?}");
        Value::Obj(kv)
    }

    /// GOT differs from WANT in what SAID says, one sentence each, and in
    /// nothing else.
    #[track_caller]
    fn assert_differs(want: &Value, got: &Value, said: &[&str]) {
        let said: Vec<String> = said.iter().map(|s| format!("{DEV}: {s}")).collect();
        assert_eq!(
            differences(DEV, want, got),
            said,
            "\nwant {want:?}\ngot {got:?}"
        );
    }

    #[track_caller]
    fn assert_same(want: &Value, got: &Value) {
        assert_differs(want, got, &[]);
    }

    fn turned_on(ty: &str, f: &str) -> String {
        format!(
            "made with {f}, which the source's {ty} didn't have: the rescue image's mkfs turned it on"
        )
    }

    fn turned_off(ty: &str, f: &str) -> String {
        format!(
            "made without {f}, which the source's {ty} had: the rescue image's mkfs turned it off"
        )
    }

    /// The system in T, whose commands answer as RUNNER does.
    fn system(t: &Tree, runner: FakeRunner) -> Sys {
        Sys::new(t.root(), Box::new(runner), true)
    }

    /// What `check` says of IMG on a device.
    fn checked(img: &[u8], want: &Value) -> Result<(), String> {
        let t = Tree::new("load-readback");
        t.file(DEV, img);
        check(&system(&t, FakeRunner::default()), DEV, want)
    }

    static BLANK: [u8; 65536] = [0; 65536];

    #[test]
    fn the_types_format_makes() {
        // autorewritten
        for ty in [
            "ext2", "ext3", "ext4", "xfs", "btrfs", "f2fs", "nilfs2", "jfs", "vfat", "msdos",
            "swap", "bcachefs",
        ] {
            assert!(reads_back(ty), "{ty}");
        }
        for ty in ["", "ext", "ntfs", "crypto_LUKS", "zfs_member"] {
            assert!(!reads_back(ty), "{ty}");
        }
    }

    #[test]
    fn unnamed_features() {
        // autorewritten
        for f in [
            "FEATURE_C13",
            "FEATURE_I5",
            "FEATURE_R20",
            "incompat_bit15",
            "compat_ro_bit9",
            "feature_bit20",
            "compat_bit3",
            "features2_bit0",
            "x_bitmap_bit3",
        ] {
            assert!(is_unnamed(f), "{f}");
        }
        for f in [
            "FEATURE_",
            "FEATURE_C",
            "FEATURE_X1",
            "FEATURE_é1",
            "FEATURE_X_bit5",
            "has_journal",
            "64bit",
            "orphan_file",
            "incompat_bit",
            "incompat_bit1x",
            "rabbit",
        ] {
            assert!(!is_unnamed(f), "{f}");
        }
        let mut img = btrfs::sample::image("", 0x1 | (1 << 40));
        img[0x10000 + 0xb4..][..8].copy_from_slice(&(3u64 | (1 << 9)).to_le_bytes());
        assert_eq!(unnamed(&content(img)), ["incompat_bit40", "compat_ro_bit9"]);
        assert!(unnamed(&content(xfs::sample::image("x"))).is_empty());
    }

    #[test]
    fn features_of_both_lists() {
        let c = json(r#"{"compat_ro_features":["c"],"features":["b",7,"a","b"]}"#);
        assert_eq!(features(&c), ["b", "a", "b", "c"]);
        assert!(features(&json(r#"{"features":"a"}"#)).is_empty());
    }

    // What Debian 13's mke2fs.conf gives ext4 (probe::ext's tests).
    const T_COMPAT: u32 = 0x0004 | 0x0008 | 0x0010 | 0x0020 | ORPHAN_FILE;
    const T_INCOMPAT: u32 = 0x0002 | 0x0040 | 0x0080 | 0x0200 | 0x2000;
    const T_RO: u32 = 0x0001 | 0x0002 | 0x0008 | 0x0020 | 0x0040 | METADATA_CSUM;
    const ORPHAN_FILE: u32 = 0x1000;
    const NEEDS_RECOVERY: u32 = 0x0004;
    const UNINIT_BG: u32 = 0x0010;
    const METADATA_CSUM: u32 = 0x0400;
    const ORPHAN_PRESENT: u32 = 0x10000;

    fn ext_content(compat: u32, incompat: u32, ro: u32) -> Value {
        content(ext::sample::image(compat, incompat, ro, "root"))
    }

    fn trixie_ext4() -> Value {
        ext_content(T_COMPAT, T_INCOMPAT, T_RO)
    }

    #[test]
    fn ext4() {
        // autorewritten
        let made = trixie_ext4();
        // The source was dumped while mounted (needs_recovery, orphan_present):
        // state, not design, on either side.
        let mounted = ext_content(T_COMPAT, T_INCOMPAT | NEEDS_RECOVERY, T_RO | ORPHAN_PRESENT);
        assert_same(&mounted, &made);
        assert_same(&made, &mounted);
        // Debian 12's ext4 has no orphan_file; a newer mke2fs gave it one.
        let bookworm = ext_content(T_COMPAT & !ORPHAN_FILE, T_INCOMPAT, T_RO);
        assert_differs(&bookworm, &made, &[&turned_on("ext4", "orphan_file")]);
        // ext3 made as ext4 is another type.
        assert_differs(
            &ext_content(0x0004, 0x0002, 0x0001),
            &ext_content(0x0004, 0x0002 | 0x0040, 0x0001),
            &["reads back as ext4, not the source's ext3"],
        );

        // The orphan file's size is held to what mke2fs was asked for: the
        // source's, up to 512 blocks, or 512 where the dump doesn't say and
        // mke2fs's own may be wrong.  Elsewhere it isn't asked.
        let sized = |blocks: u64, orphan: Option<u64>| {
            let mut c = with(&with(&made, "block_size", 1024u64), "blocks", blocks);
            if let Some(n) = orphan {
                c.put("orphan_file_blocks", n);
            }
            c
        };
        // The filesystem's blocks, the source's orphan file, the made one's,
        // and what mke2fs was asked for if that is another size.
        for (blocks, had, has, asked) in [
            (999_424, Some(244), Some(244), None),
            (999_424, Some(244), Some(976), Some(244)),
            (999_424, Some(244), Some(0), Some(244)),
            (999_424, Some(976), Some(512), None),
            (999_424, None, Some(512), None),
            (999_424, None, Some(976), Some(512)),
            // The probe couldn't read it: the mount says.
            (999_424, Some(244), None, None),
            (400_000, Some(97), Some(97), None),
            (400_000, Some(244), Some(97), Some(244)),
            (400_000, None, Some(97), None),
            // From 2^21 blocks on, where mke2fs 1.47.4 makes 2.
            (2_097_152, Some(512), Some(512), None),
            (2_097_152, Some(512), Some(2), Some(512)),
            (2_097_152, Some(2), Some(2), None),
            (2_097_152, Some(2), Some(512), Some(2)),
            (2_097_152, None, Some(2), Some(512)),
            (2_097_152, None, Some(512), None),
        ] {
            let said = asked.map(|asked| {
                let has = has.unwrap();
                format!("its orphan file reads back as {has} blocks, not the {asked} mke2fs was asked for")
            });
            let said: Vec<&str> = said.as_deref().into_iter().collect();
            assert_differs(&sized(blocks, had), &sized(blocks, has), &said);
        }
    }

    /// cmds-5: `uninit_bg` (e2fsprogs 1.42's default) is held to the
    /// source's, unless its `metadata_csum` supersedes it.
    #[test]
    fn ext_uninit_bg() {
        // autorewritten
        let neither = ext_content(T_COMPAT, T_INCOMPAT, T_RO & !METADATA_CSUM);
        let uninit = ext_content(T_COMPAT, T_INCOMPAT, T_RO & !METADATA_CSUM | UNINIT_BG);
        let both = ext_content(T_COMPAT, T_INCOMPAT, T_RO | UNINIT_BG);
        let csum = trixie_ext4();
        let off = turned_off("ext4", "uninit_bg");
        assert_differs(&uninit, &neither, &[&off]);
        assert_differs(&neither, &uninit, &[&turned_on("ext4", "uninit_bg")]);
        assert_same(&both, &csum);
        // The metadata_csum of the made one supersedes nothing.
        assert_differs(&uninit, &csum, &[&turned_on("ext4", "metadata_csum"), &off]);
        // Nor does the rule hold off ext.
        assert_differs(
            &json(r#"{"type":"nilfs2","features":["uninit_bg","metadata_csum"]}"#),
            &json(r#"{"type":"nilfs2","features":["metadata_csum"]}"#),
            &[&turned_off("nilfs2", "uninit_bg")],
        );
    }

    /// cmds-8: the superblock's errors behaviour is held to the source's.
    #[test]
    fn ext_errors_behaviour() {
        // autorewritten
        let made = trixie_ext4(); // continue
        for e in ["remount-ro", "panic"] {
            let src = with(&made, "errors_behavior", e);
            let said = format!("its errors behaviour reads back as continue, not the source's {e}");
            assert_differs(&src, &made, &[&said]);
            assert_same(&src, &src);
        }
        assert_differs(
            &made,
            &without(&made, "errors_behavior"),
            &["its errors behaviour reads back as none, not the source's continue"],
        );
        // One the probe couldn't name isn't held.
        assert_same(&with(&made, "errors_behavior", "unknown"), &made);
    }

    /// What only an ext has is held on an ext only.
    #[test]
    fn ext_fields_on_another_type() {
        assert_same(
            &json(
                r#"{"type":"nilfs2","features":["orphan_file"],"errors_behavior":"panic","orphan_file_blocks":244}"#,
            ),
            &json(
                r#"{"type":"nilfs2","features":["orphan_file"],"errors_behavior":"continue","orphan_file_blocks":97}"#,
            ),
        );
    }

    /// The XFS sample with the incompat features INCOMPAT; its own are 0x2b.
    fn xfs_image(incompat: u32) -> Vec<u8> {
        let mut img = xfs::sample::image("data");
        img[216..220].copy_from_slice(&incompat.to_be_bytes());
        img
    }

    #[test]
    fn xfs() {
        // autorewritten
        let src = content(xfs::sample::image("data"));
        assert_same(&src, &src);
        // Rocky 10's XFS has no exchange; xfsprogs 6.18 turns it on.
        let exchange = content(xfs_image(0x2b | 0x40));
        assert_differs(&src, &exchange, &[&turned_on("xfs", "exchange")]);
        // needsrepair and meta_uuid aren't mkfs's choices.
        assert_same(&content(xfs_image(0x2b | 0x10 | 0x04)), &src);
        // Another block size, and another label.
        let mut img = xfs::sample::image("other");
        img[4..8].copy_from_slice(&1024u32.to_be_bytes());
        assert_differs(
            &src,
            &content(img),
            &[
                r#"its label reads back as "other", not the source's "data""#,
                "its block_size reads back as 1024, not the source's 4096",
            ],
        );
    }

    /// ASCII case-insensitive names (a version bit, 0x4000) are held to the
    /// source's, both ways.
    #[test]
    fn xfs_asciici() {
        // autorewritten
        const ASCIICI: &str = "asciici (case-insensitive names)";
        let src = content(xfs::sample::image("data"));
        let mut img = xfs::sample::image("data");
        img[100..102].copy_from_slice(&(0xb4a5u16 | 0x4000).to_be_bytes());
        let ci = content(img);
        assert_same(&ci, &ci);
        assert_differs(&ci, &src, &[&turned_off("xfs", ASCIICI)]);
        assert_differs(&src, &ci, &[&turned_on("xfs", ASCIICI)]);
        // A source whose dump doesn't have the version bits doesn't say.
        assert_same(&without(&src, "version_flags"), &ci);
    }

    #[test]
    fn btrfs() {
        // autorewritten
        const MIXED_GROUPS: u64 = 0x4;
        const COMPRESS_ZSTD: u64 = 0x10;
        const NO_HOLES: u64 = 0x200;
        // mixed_backref, big_metadata, extended_iref, skinny_metadata
        const OTHERS: u64 = 0x1 | 0x20 | 0x40 | 0x100;
        let made = |incompat| content(btrfs::sample::image("fedora", incompat));
        // compress_zstd is the kernel's, once something is compressed;
        // mkfs.btrfs never sets it.
        let src = made(OTHERS | NO_HOLES | COMPRESS_ZSTD);
        assert_same(&src, &made(OTHERS | NO_HOLES));
        // block-group-tree (compat_ro) the source didn't have.
        let mut img = btrfs::sample::image("fedora", OTHERS | NO_HOLES);
        img[0x10000 + 0xb4..][..8].copy_from_slice(&0xbu64.to_le_bytes());
        assert_differs(
            &src,
            &content(img),
            &[&turned_on("btrfs", "block_group_tree")],
        );
        assert_differs(
            &src,
            &made(OTHERS | MIXED_GROUPS),
            &[
                &turned_on("btrfs", "mixed_groups"),
                &turned_off("btrfs", "no_holes"),
            ],
        );
    }

    #[test]
    fn f2fs() {
        // autorewritten
        const ATOMIC_WRITE: u32 = 0x0004;
        const SB_CHECKSUM: u32 = 0x0800;
        const MINT: u32 = 0x0008 | 0x0020;
        let made = |feature| content(f2fs::sample::image("mintroot", feature));
        // The superblock's version is the f2fs-tools release that made it.
        let src = with(&made(MINT), "version", "1.17");
        assert_same(&src, &made(MINT));
        // mkfs.f2fs can't be asked to leave sb_checksum off: only this sees it.
        assert_differs(
            &src,
            &made(MINT | SB_CHECKSUM),
            &[&turned_on("f2fs", "sb_checksum")],
        );
        // atomic_write isn't mkfs.f2fs's to set.
        assert_same(&made(ATOMIC_WRITE), &made(0));
    }

    /// A type with no list of what mkfs can set: every feature is held.
    #[test]
    fn nilfs2() {
        let made = |compat_ro| content(nilfs2::sample::image("zorinroot", compat_ro));
        assert_same(&made(1), &made(1));
        assert_differs(&made(1), &made(0), &[&turned_off("nilfs2", "block_count")]);
    }

    /// A bit the probe can't name is held even where a named feature mkfs
    /// can't set isn't.
    #[test]
    fn an_unnamed_feature_is_held() {
        assert_differs(
            &json(r#"{"type":"ext4","features":["needs_recovery"]}"#),
            &json(r#"{"type":"ext4","features":["FEATURE_C13"]}"#),
            &[&turned_on("ext4", "FEATURE_C13")],
        );
    }

    #[test]
    fn jfs() {
        // autorewritten
        let src = content(misc::sample::jfs(1, "root"));
        assert_same(&src, &src);
        // jfs_tune -U left version 2.
        assert_differs(
            &src,
            &content(misc::sample::jfs(2, "root")),
            &["its superblock version reads back as 2, not the source's 1"],
        );
        assert_differs(
            &src,
            &without(&src, "version"),
            &["its superblock version reads back as none, not the source's 1"],
        );
    }

    #[test]
    fn fat() {
        // autorewritten
        let src = content(fat::sample::fat32(1 << 20, 0x1234_abcd, "EFI"));
        assert_same(&src, &src);
        // The source's dump lowercased: the UUID is compared without case,
        // and told as it is.
        let lower = with(&src, "uuid", "1234-abcd");
        assert_same(&lower, &src);
        assert_differs(
            &lower,
            &content(fat::sample::fat32(1 << 20, 0x1234_abce, "EFI")),
            &["its UUID reads back as 1234-ABCE, not the source's 1234-abcd"],
        );
        assert_differs(
            &src,
            &content(fat::sample::fat16(32768, 0x1234_abcd, "EFI")),
            &[
                "its fat_bits reads back as 16, not the source's 32",
                "its sectors_per_cluster reads back as 4, not the source's 1",
            ],
        );
        // The probe calls every FAT vfat.
        let msdos = with(&src, "type", "msdos");
        assert_same(&msdos, &src);
        assert_same(&src, &msdos);
        assert_differs(
            &msdos,
            &json(r#"{"type":"swap"}"#),
            &["reads back as swap, not the source's msdos"],
        );
    }

    /// A FAT's sector count is held to the source's on a whole disk only,
    /// where mkfs.fat is told it (and may go past the disk's end).
    #[test]
    fn a_fat_on_a_whole_disk() {
        // autorewritten
        let src = content(fat::sample::fat32(1 << 20, 0x1234_abcd, "EFI"));
        let bigger = content(fat::sample::fat32((1 << 20) + 2, 0x1234_abcd, "EFI"));
        assert_same(&src, &bigger);
        for mbr in [json(r#"{"entries":[]}"#), Value::Null] {
            let whole = with(&src, "mbr", mbr);
            for ty in ["vfat", "msdos"] {
                assert_differs(
                    &with(&whole, "type", ty),
                    &bigger,
                    &["its total_sectors reads back as 1048578, not the source's 1048576"],
                );
            }
        }
        assert_same(
            &json(r#"{"type":"xfs","mbr":{},"total_sectors":8}"#),
            &json(r#"{"type":"xfs","mbr":{},"total_sectors":9}"#),
        );
    }

    #[test]
    fn swap() {
        let src = content(misc::sample::swap(256, "swap0"));
        // Its size is the partition's.
        assert_same(&src, &content(misc::sample::swap(512, "swap0")));
        assert_differs(
            &with(&src, "page_size", 65536u64),
            &src,
            &["its page_size reads back as 4096, not the source's 65536"],
        );
    }

    #[test]
    fn bcachefs() {
        // autorewritten
        let made = content(bcachefs::sample::image("nixroot", 0));
        // NixOS 26.05's: written at 1.39 by its kernel, version_min 1.13,
        // which format is asked for.  The superblock's size is noise.
        let src = with(&with(&made, "version", "1.39"), "u64s", 999u64);
        assert_same(&src, &made);
        let mut img = bcachefs::sample::image("nixroot", 0);
        img[4096 + 18..][..2].copy_from_slice(&((1u16 << 10) | 39).to_le_bytes());
        assert_differs(
            &src,
            &content(img),
            &["its version_min reads back as 1.39, not 1.13, the version format was asked for"],
        );
        assert_differs(
            &src,
            &without(&made, "version_min"),
            &["its version_min reads back as none, not 1.13, the version format was asked for"],
        );
        // Without a version_min, format is asked for the version.
        assert_differs(
            &without(&src, "version_min"),
            &made,
            &["its version_min reads back as 1.13, not 1.39, the version format was asked for"],
        );
        // One that isn't a version isn't asked for, nor is the version then.
        for min in ["x".into(), Value::Null] {
            assert_same(&with(&src, "version_min", min), &made);
        }
        // Compared as numbers.
        assert_same(&with(&src, "version_min", "1.013"), &made);
    }

    /// Every type's block size (FAT's FAT size, ext's cluster size) is held:
    /// one that differs, and one the made filesystem doesn't give.  One the
    /// source's dump doesn't give isn't.
    #[test]
    fn each_geometry_field_is_held() {
        // autorewritten
        let block: &[&str] = &["block_size"];
        let fat = content(fat::sample::fat32(1 << 20, 0x1234_abcd, "EFI"));
        let fat_fields: &[&str] = &["fat_bits", "bytes_per_sector", "sectors_per_cluster"];
        for (src, keys) in [
            (
                with(&trixie_ext4(), "cluster_size", 65536u64),
                &["block_size", "cluster_size"][..],
            ),
            (content(xfs::sample::image("")), block),
            (content(btrfs::sample::image("", 1)), &["sector_size"]),
            (content(f2fs::sample::image("", 0)), block),
            (content(nilfs2::sample::image("", 0)), block),
            (content(misc::sample::jfs(1, "")), block),
            (content(bcachefs::sample::image("", 0)), block),
            (content(misc::sample::swap(64, "")), &["page_size"]),
            (with(&fat, "type", "msdos"), fat_fields),
            (fat, fat_fields),
        ] {
            for key in keys {
                let n = src.get_u64(key).unwrap();
                let said = |g: &str| format!("its {key} reads back as {g}, not the source's {n}");
                assert_differs(&src, &with(&src, key, 64u64), &[&said("64")]);
                assert_differs(&src, &with(&src, key, "64"), &[&said("\"64\"")]);
                assert_differs(&src, &with(&src, key, Value::Null), &[&said("none")]);
                assert_differs(&src, &without(&src, key), &[&said("none")]);
                assert_same(&with(&src, key, Value::Null), &src);
                assert_same(&without(&src, key), &src);
            }
        }
    }

    /// A label is held both ways: one mkfs left out, and one it gave where
    /// the source had none.  A null one is none, an empty one isn't.
    #[test]
    fn labels() {
        // autorewritten
        let none = content(misc::sample::swap(256, ""));
        let swap0 = content(misc::sample::swap(256, "swap0"));
        let null = with(&none, "label", Value::Null);
        for unlabelled in [&null, &without(&null, "label")] {
            assert_same(&none, unlabelled);
            assert_same(unlabelled, &none);
            assert_differs(
                &swap0,
                unlabelled,
                &[r#"its label reads back as none, not the source's "swap0""#],
            );
            assert_differs(
                unlabelled,
                &swap0,
                &[r#"its label reads back as "swap0", not the source's none"#],
            );
        }
        assert_differs(
            &none,
            &with(&none, "label", ""),
            &[r#"its label reads back as "", not the source's none"#],
        );
    }

    /// A filesystem or container made without the source's UUID is a
    /// difference, not a match: fstab, crypttab and the loader name it.
    #[test]
    fn a_missing_uuid_is_a_difference() {
        // autorewritten
        assert_differs(
            &json(r#"{"type":"xfs","uuid":"Ab-1"}"#),
            &json(r#"{"type":"xfs"}"#),
            &["its UUID reads back as none, not the source's Ab-1"],
        );
        assert_differs(
            &json(r#"{"type":"linux_raid_member","uuid":"Ab-1"}"#),
            &json(r#"{"type":"linux_raid_member"}"#),
            &[
                "its linux_raid_member is without an identifier, not the layout's ab-1; left alone, nothing opened on it",
            ],
        );
    }

    /// Another type is the only difference told.
    #[test]
    fn another_type_or_nothing() {
        let src = content(xfs::sample::image("data"));
        assert_differs(
            &src,
            &content(misc::sample::swap(64, "")),
            &["reads back as swap, not the source's xfs"],
        );
        assert_differs(&src, &json("{}"), &["reads back as , not the source's xfs"]);
    }

    #[test]
    fn every_difference_is_told_in_order() {
        // autorewritten
        assert_differs(
            &json(
                r#"{"type":"ext4","uuid":"a","label":"a","block_size":1024,"cluster_size":1024,
                    "errors_behavior":"panic","orphan_file_blocks":9,
                    "features":["orphan_file","quota","mmp"]}"#,
            ),
            &json(
                r#"{"type":"ext4","uuid":"b","label":"b","block_size":2048,"cluster_size":2048,
                    "errors_behavior":"continue","orphan_file_blocks":8,
                    "features":["orphan_file","extent","casefold"]}"#,
            ),
            &[
                "its UUID reads back as b, not the source's a",
                r#"its label reads back as "b", not the source's "a""#,
                "its block_size reads back as 2048, not the source's 1024",
                "its cluster_size reads back as 2048, not the source's 1024",
                "its errors behaviour reads back as continue, not the source's panic",
                "its orphan file reads back as 8 blocks, not the 9 mke2fs was asked for",
                &turned_on("ext4", "extent"),
                &turned_on("ext4", "casefold"),
                &turned_off("ext4", "quota"),
                &turned_off("ext4", "mmp"),
            ],
        );
    }

    /// The open stage's read-back of a container's member (J14): its type
    /// and identifier, or a pool member's pool name where the layout keeps
    /// no GUID; nothing a run changes.
    #[test]
    fn a_containers_identity() {
        // autorewritten
        #[track_caller]
        fn assert_other(want: &Value, got: &Value, what: &str) {
            let said = format!("{what}; left alone, nothing opened on it");
            assert_differs(want, got, &[&said]);
            assert_eq!(identity(DEV, want, got), [format!("{DEV}: {said}")]);
        }
        let md = json(
            r#"{"type":"linux_raid_member","uuid":"0a0b0c0d-1111-2222-3333-444455556666","events":7}"#,
        );
        assert!(identity(DEV, &md, &with(&md, "events", 90u64)).is_empty());
        let upper = with(&md, "uuid", "0A0B0C0D-1111-2222-3333-444455556666");
        assert_same(&md, &upper);
        // Both are told in lower case.
        assert_other(
            &upper,
            &with(&md, "uuid", "FFFFFFFF-1111-2222-3333-444455556666"),
            "its linux_raid_member is ffffffff-1111-2222-3333-444455556666, not the layout's 0a0b0c0d-1111-2222-3333-444455556666",
        );
        assert_other(
            &md,
            &with(&md, "type", "ext4"),
            "holds ext4, not the layout's linux_raid_member",
        );
        assert_other(
            &md,
            &json("{}"),
            "holds nothing bko-holt's probe knows, not the layout's linux_raid_member",
        );

        let pool = json(r#"{"type":"zfs_member","label":"rpool","txg":5}"#);
        assert_same(
            &pool,
            &json(r#"{"type":"zfs_member","label":"rpool","uuid":"123","txg":99}"#),
        );
        assert_other(
            &pool,
            &with(&pool, "label", "bpool"),
            "a member of pool bpool, not the layout's rpool",
        );
        assert_other(
            &pool,
            &without(&pool, "label"),
            "a member of pool (no name), not the layout's rpool",
        );
        // With a GUID in the layout, that alone decides.
        let guid = with(&pool, "uuid", "123");
        assert_same(&guid, &with(&guid, "label", "renamed"));
        // Only a pool goes by its name.
        assert_same(
            &json(r#"{"type":"crypto_LUKS","label":"a"}"#),
            &json(r#"{"type":"crypto_LUKS","label":"b"}"#),
        );

        // Read from the device itself: a LUKS header, then nothing.
        let uuid = "a3a3a3a3-0000-4000-8000-000000000003";
        let header = luks::sample::luks2(uuid, "");
        let luks = with(
            &json(r#"{"type":"crypto_LUKS","version":"2"}"#),
            "uuid",
            uuid,
        );
        assert_eq!(checked(&header, &luks), Ok(()));
        assert_eq!(
            checked(
                &header,
                &with(&luks, "uuid", "b4b4b4b4-0000-4000-8000-000000000003")
            ),
            Err(format!(
                "{DEV}: its crypto_LUKS is {uuid}, not the layout's b4b4b4b4-0000-4000-8000-000000000003; left alone, nothing opened on it"
            ))
        );
        assert_eq!(
            checked(&BLANK, &luks),
            Err(format!(
                "{DEV}: bko-holt's probe finds nothing on it, not the layout's crypto_LUKS; left alone, nothing opened on it"
            ))
        );
    }

    /// The read-back after `cryptsetup open --persistent`: the header's
    /// persistent flags are exactly the source's, as a set (order and
    /// repeats don't count); one missing, one more, or both is a
    /// difference naming both sets; not LUKS2, or a JSON area that doesn't
    /// read, too.
    #[test]
    fn luks2_persistent_flags_read_back() {
        // autorewritten
        #[track_caller]
        fn assert_said(want: &Value, got: &Value, said: &str) {
            assert_differs(want, got, &[said]);
            assert_eq!(luks2_flags(DEV, want, got), [format!("{DEV}: {said}")]);
        }
        /// The one sentence about two sets: READ on the device, the source's
        /// HAD, and HOW they differ.
        fn sets(read: &str, had: &str, how: &str) -> String {
            format!(
                "its LUKS2 header's persistent flags (config.flags) read back as {read}, not the source's {had} ({how}); cryptsetup open --persistent exits 0 even when it can't write them"
            )
        }
        let want = |flags: &str| luks2_flags_want(&json(flags));
        let header = json(r#"{"type":"crypto_LUKS","version":"2","uuid":"u"}"#);
        let got = |flags: &str| with(&header, "config_flags", json(flags));

        let one = want(r#"["allow-discards"]"#);
        assert_eq!(
            one,
            json(
                r#"{"type":"crypto_LUKS","version":"2","config_flags":["allow-discards"],"readback_of":"config_flags"}"#
            )
        );
        assert_same(&one, &got(r#"["allow-discards"]"#));
        // Order and repeats.
        let two = want(r#"["same-cpu-crypt","allow-discards","same-cpu-crypt"]"#);
        for flags in [
            r#"["allow-discards","same-cpu-crypt"]"#,
            r#"["same-cpu-crypt","allow-discards"]"#,
        ] {
            assert!(luks2_flags(DEV, &two, &got(flags)).is_empty(), "{flags}");
        }
        // Missing (cryptsetup's "cannot make flags persistent", or one the
        // kernel didn't report active).
        let none = sets("none", "allow-discards", "without allow-discards");
        assert_said(&one, &got("[]"), &none);
        assert_said(&one, &header, &none);
        assert_said(
            &two,
            &got(r#"["allow-discards"]"#),
            &sets(
                "allow-discards",
                "allow-discards, same-cpu-crypt",
                "without same-cpu-crypt",
            ),
        );
        // One more.
        assert_said(
            &one,
            &got(r#"["no-read-workqueue","allow-discards"]"#),
            &sets(
                "allow-discards, no-read-workqueue",
                "allow-discards",
                "with no-read-workqueue, which the source's didn't have",
            ),
        );
        // Both, and a flag that isn't a string.
        assert_said(
            &two,
            &got(r#"["allow-discards",7]"#),
            &sets(
                "7, allow-discards",
                "allow-discards, same-cpu-crypt",
                "without same-cpu-crypt, with 7, which the source's didn't have",
            ),
        );

        // Not the LUKS2 container luksFormat made.
        let same_flags = got(r#"["allow-discards"]"#);
        for (other, found) in [
            (with(&same_flags, "version", "1"), "LUKS1"),
            (without(&same_flags, "version"), "LUKS"),
            (with(&same_flags, "type", "ext4"), "ext4"),
            (
                without(&same_flags, "type"),
                "nothing bko-holt's probe knows",
            ),
        ] {
            assert_said(
                &one,
                &other,
                &format!("reads back as {found}, not the LUKS2 container luksFormat just made"),
            );
        }
        assert_said(
            &one,
            &with(&same_flags, "json_error", "bad at 3"),
            "its LUKS2 header's JSON area can't be read back (bad at 3), so its persistent flags can't be checked",
        );

        // Read from the device itself: the sample header has allow-discards.
        let img = luks::sample::luks2("a3a3a3a3-0000-4000-8000-000000000003", "");
        assert_eq!(checked(&img, &one), Ok(()));
        assert_eq!(
            checked(&img, &two),
            Err(format!(
                "{DEV}: {}",
                sets(
                    "allow-discards",
                    "allow-discards, same-cpu-crypt",
                    "without same-cpu-crypt",
                )
            ))
        );
        assert_eq!(
            checked(&BLANK, &one),
            Err(format!(
                "{DEV}: bko-holt's probe finds nothing on it, not the LUKS2 container luksFormat just made, so its persistent flags can't be checked"
            ))
        );
    }

    #[test]
    fn plan_line() {
        // autorewritten
        for (c, said) in [
            (r#"{"type":"xfs"}"#, "is xfs with the source's features"),
            ("{}", "is ? with the source's features"),
            (
                r#"{"type":"swap"}"#,
                "is swap with the source's UUID, label and page size",
            ),
            (
                r#"{"type":"jfs"}"#,
                "is jfs with the source's UUID, label and version",
            ),
            (
                r#"{"type":"bcachefs"}"#,
                "is bcachefs with the source's UUID, label and on-disk version",
            ),
            (
                r#"{"type":"vfat"}"#,
                "is vfat with the source's FAT size, sector and cluster size",
            ),
            (
                r#"{"type":"msdos"}"#,
                "is msdos with the source's FAT size, sector and cluster size",
            ),
            (
                r#"{"type":"vfat","mbr":{"entries":[]}}"#,
                "is vfat with the source's FAT size, sector count, sector and cluster size",
            ),
            (
                r#"{"type":"msdos","mbr":null}"#,
                "is msdos with the source's FAT size, sector count, sector and cluster size",
            ),
            (
                r#"{"type":"btrfs","reformatted_from":"ext4"}"#,
                "is btrfs with the source's UUID and the features --reformat chose",
            ),
            (
                r#"{"type":"swap","reformatted_from":"ext4"}"#,
                "is swap with the source's UUID, label and page size",
            ),
        ] {
            assert_eq!(
                line(DEV, &json(c)),
                format!("# check: {DEV} {said} (read back by bko-holt's own probe)\n")
            );
        }
        // A container: its UUID, else its label.
        for (c, which) in [
            (
                r#"{"type":"zfs_member","uuid":"12","label":"rpool"}"#,
                " 12",
            ),
            (
                r#"{"type":"zfs_member","uuid":null,"label":"rpool"}"#,
                " named rpool",
            ),
            (r#"{"type":"zfs_member"}"#, ""),
        ] {
            assert_eq!(
                line(DEV, &json(c)),
                format!(
                    "# check: {DEV} is still the layout's zfs_member{which} (read back by bko-holt's own probe), before it is opened\n"
                )
            );
        }
        for (flags, listed) in [(r#"["b","a","b"]"#, "a, b"), ("[]", "none")] {
            assert_eq!(
                line(DEV, &luks2_flags_want(&json(flags))),
                format!(
                    "# check: {DEV}'s LUKS2 header has exactly the source's persistent flags ({listed}) (read back by bko-holt's own probe)\n"
                )
            );
        }
        // The step's line is this one, and the step is a read-back, not a note.
        for c in [
            content(xfs::sample::image("data")),
            luks2_flags_want(&json(r#"["allow-discards"]"#)),
        ] {
            let cmd = Cmd::read_back(DEV, &c);
            assert_eq!(cmd.shell(), line(DEV, &c));
            assert!(!cmd.is_note());
        }
    }

    /// check reads the device itself, through the Sys.
    #[test]
    fn check_reads_the_device() {
        // autorewritten
        let img = xfs::sample::image("data");
        let src = content(img.clone());
        assert_eq!(checked(&img, &src), Ok(()));
        // Every difference, in one line.
        assert_eq!(
            checked(&xfs_image(0x2b | 0x40 | 0x80), &src),
            Err(format!(
                "{DEV}: {}; {DEV}: {}",
                turned_on("xfs", "exchange"),
                turned_on("xfs", "parent")
            ))
        );
        // Another type there is told, not taken for nothing.
        assert_eq!(
            checked(&misc::sample::swap(64, ""), &src),
            Err(format!("{DEV}: reads back as swap, not the source's xfs"))
        );
        assert_eq!(
            checked(&BLANK, &src),
            Err(format!(
                "{DEV}: bko-holt's probe finds nothing on it, not the source's xfs"
            ))
        );
    }

    #[test]
    fn check_reads_a_fat() {
        // autorewritten
        let img = fat::sample::fat32(1 << 20, 0x1234_abcd, "EFI");
        let msdos = with(&content(img.clone()), "type", "msdos");
        assert_eq!(checked(&img, &msdos), Ok(()));
        assert_eq!(
            checked(&BLANK, &msdos),
            Err(format!(
                "{DEV}: bko-holt's probe finds nothing on it, not the source's vfat"
            ))
        );
    }

    #[test]
    fn check_of_a_device_that_cant_be_read() {
        // autorewritten
        let src = json(r#"{"type":"xfs"}"#);
        let t = Tree::new("load-readback-unread");
        t.file("/dev/there", BLANK);
        let unprivileged = Sys::new(t.root(), Box::new(FakeRunner::default()), false);
        for (sys, dev) in [
            (system(&t, FakeRunner::default()), "/dev/gone"),
            (unprivileged, "/dev/there"),
        ] {
            assert_eq!(
                check(&sys, dev, &src),
                Err(format!("{dev}: can't be read back"))
            );
        }
    }

    /// NetBSD's wedge, named as load names it, is read at its /dev/dkN, and
    /// told by its name.
    #[test]
    fn check_finds_a_wedge_by_name() {
        // autorewritten
        let t = Tree::new("load-readback-wedge");
        let img = xfs::sample::image("data");
        t.file("/dev/dk1", &img);
        let sys = system(
            &t,
            FakeRunner::default()
                .with("sysctl -n hw.disknames", "ld0")
                .with(
                    "dkctl ld0 listwedges",
                    "dk1: root, 131072 blocks at 2048, type: ffs\n",
                ),
        );
        let src = content(img);
        assert_eq!(check(&sys, "NAME=root", &src), Ok(()));
        assert_eq!(
            check(&sys, "NAME=root", &without(&src, "label")),
            Err(r#"NAME=root: its label reads back as "data", not the source's none"#.to_string())
        );
    }

    /// A stale signature of another type that the probe ranks first doesn't
    /// stand for the filesystem just made.
    #[test]
    fn check_reads_the_sources_type_beside_a_stale_signature() {
        let mut img = ext::sample::image(T_COMPAT, T_INCOMPAT, T_RO, "root");
        img[..512].copy_from_slice(&xfs::sample::image("old")[..512]);
        let found = probe::probe_all(&MemSource(img.clone()));
        let kinds: Vec<&str> = found.iter().map(|c| c.kind.as_str()).collect();
        assert_eq!(kinds.first(), Some(&"xfs"), "{kinds:?}");
        assert!(kinds.contains(&"ext4"), "{kinds:?}");
        assert_eq!(checked(&img, &trixie_ext4()), Ok(()));
    }
}
