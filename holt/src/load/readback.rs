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
    use crate::probe::{self, bcachefs, btrfs, ext, f2fs, fat, misc, nilfs2, xfs};

    /// What the probe reads from IMG, as the dump records it.
    fn content(img: Vec<u8>) -> Value {
        probe::probe_all(&MemSource(img))
            .first()
            .expect("a sample the probe knows")
            .to_json()
    }

    /// The source's content SRC with KEY set to VALUE, as a dump of another
    /// filesystem could have it.
    fn with(src: &Value, key: &str, value: Value) -> Value {
        let mut v = src.clone();
        if let Value::Obj(o) = &mut v {
            match o.iter_mut().find(|(k, _)| k == key) {
                Some((_, x)) => *x = value,
                None => o.push((key.to_string(), value)),
            }
        }
        v
    }

    fn one(d: Vec<String>) -> String {
        assert_eq!(d.len(), 1, "{d:?}");
        d.into_iter().next().unwrap()
    }

    // What Debian 13's mke2fs.conf gives ext4 (probe::ext's tests).
    const T_COMPAT: u32 = 0x0004 | 0x0008 | 0x0010 | 0x0020 | 0x1000;
    const T_INCOMPAT: u32 = 0x0002 | 0x0040 | 0x0080 | 0x0200 | 0x2000;
    const T_RO: u32 = 0x0001 | 0x0002 | 0x0008 | 0x0020 | 0x0040 | 0x0400;

    #[test]
    fn ext4() {
        // The source was dumped while mounted (needs_recovery, orphan_present):
        // state, not design.
        let src = content(ext::sample::image(
            T_COMPAT,
            T_INCOMPAT | 0x0004,
            T_RO | 0x10000,
            "root",
        ));
        assert!(
            differences(
                "/dev/vdb2",
                &src,
                &content(ext::sample::image(T_COMPAT, T_INCOMPAT, T_RO, "root"))
            )
            .is_empty()
        );
        // Debian 12's ext4 has no orphan_file; a newer mke2fs gave it one.
        let src = content(ext::sample::image(
            T_COMPAT & !0x1000,
            T_INCOMPAT,
            T_RO,
            "root",
        ));
        let e = one(differences(
            "/dev/vdb2",
            &src,
            &content(ext::sample::image(T_COMPAT, T_INCOMPAT, T_RO, "root")),
        ));
        assert_eq!(
            e,
            "/dev/vdb2: made with orphan_file, which the source's ext4 didn't have: the rescue image's mkfs turned it on"
        );
        // cmds-5: uninit_bg (e2fsprogs 1.42's default) is held to the
        // source's, unless its metadata_csum supersedes it.
        let src = content(ext::sample::image(
            T_COMPAT,
            T_INCOMPAT,
            (T_RO & !0x0400) | 0x0010,
            "root",
        ));
        let e = one(differences(
            "/dev/vdb2",
            &src,
            &content(ext::sample::image(
                T_COMPAT,
                T_INCOMPAT,
                T_RO & !0x0400,
                "root",
            )),
        ));
        assert_eq!(
            e,
            "/dev/vdb2: made without uninit_bg, which the source's ext4 had: the rescue image's mkfs turned it off"
        );
        let e = one(differences(
            "/dev/vdb2",
            &content(ext::sample::image(
                T_COMPAT,
                T_INCOMPAT,
                T_RO & !0x0400,
                "root",
            )),
            &src,
        ));
        assert_eq!(
            e,
            "/dev/vdb2: made with uninit_bg, which the source's ext4 didn't have: the rescue image's mkfs turned it on"
        );
        let both = content(ext::sample::image(
            T_COMPAT,
            T_INCOMPAT,
            T_RO | 0x0400 | 0x0010,
            "root",
        ));
        assert!(
            differences(
                "/dev/vdb2",
                &both,
                &content(ext::sample::image(
                    T_COMPAT,
                    T_INCOMPAT,
                    T_RO | 0x0400,
                    "root"
                ))
            )
            .is_empty()
        );
        // The orphan file's size is held to what mke2fs was asked for: the
        // source's, up to 512 blocks, or 512 where the dump doesn't say and
        // mke2fs's own may be wrong.  Elsewhere it isn't asked.
        let new = content(ext::sample::image(T_COMPAT, T_INCOMPAT, T_RO, "root"));
        let sized = |c: &Value, blocks: u64, orphan: Option<u64>| {
            let c = with(
                &with(c, "block_size", 1024u64.into()),
                "blocks",
                blocks.into(),
            );
            orphan.map_or(c.clone(), |n| with(&c, "orphan_file_blocks", n.into()))
        };
        for (n, had, made, asked) in [
            (999_424, Some(244), Some(244), None),
            (999_424, Some(244), Some(976), Some(244)),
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
            let d = differences("/dev/vdb2", &sized(&new, n, had), &sized(&new, n, made));
            let want: Vec<String> = asked
                .map(|a| format!("/dev/vdb2: its orphan file reads back as {} blocks, not the {a} mke2fs was asked for", made.unwrap()))
                .into_iter()
                .collect();
            assert_eq!(d, want, "{n} {had:?} {made:?}");
        }
        // cmds-8: the superblock's errors behaviour is held to the source's.
        let src = content(ext::sample::image(T_COMPAT, T_INCOMPAT, T_RO, "root"));
        for e in ["remount-ro", "panic"] {
            let want = with(&src, "errors_behavior", e.into());
            assert_eq!(
                one(differences("/dev/vdb2", &want, &src)),
                format!(
                    "/dev/vdb2: its errors behaviour reads back as continue, not the source's {e}"
                ),
            );
            assert!(differences("/dev/vdb2", &want, &want).is_empty());
        }
        // One the probe couldn't name isn't held.
        assert!(
            differences(
                "/dev/vdb2",
                &with(&src, "errors_behavior", "unknown".into()),
                &src
            )
            .is_empty()
        );
        // ext3 made as ext4 is another type.
        let src = content(ext::sample::image(0x0004, 0x0002, 0x0001, ""));
        let e = one(differences(
            "/dev/vdb2",
            &src,
            &content(ext::sample::image(0x0004, 0x0002 | 0x0040, 0x0001, "")),
        ));
        assert_eq!(e, "/dev/vdb2: reads back as ext4, not the source's ext3");
    }

    #[test]
    fn xfs() {
        let src = content(xfs::sample::image("data"));
        assert!(differences("/dev/sdq3", &src, &content(xfs::sample::image("data"))).is_empty());
        // Rocky 10's XFS has no exchange; xfsprogs 6.18 turns it on.
        let mut img = xfs::sample::image("data");
        img[216..220].copy_from_slice(&(0x2bu32 | 0x40).to_be_bytes());
        let e = one(differences("/dev/sdq3", &src, &content(img)));
        assert_eq!(
            e,
            "/dev/sdq3: made with exchange, which the source's xfs didn't have: the rescue image's mkfs turned it on"
        );
        // needsrepair and meta_uuid aren't mkfs's choices.
        let mut img = xfs::sample::image("data");
        img[216..220].copy_from_slice(&(0x2bu32 | 0x10 | 0x04).to_be_bytes());
        assert!(
            differences(
                "/dev/sdq3",
                &content(img),
                &content(xfs::sample::image("data"))
            )
            .is_empty()
        );
        // ASCII case-insensitive names (a version bit, 0x4000) are held to
        // the source's, both ways.
        let mut img = xfs::sample::image("data");
        img[100..102].copy_from_slice(&(0xb4a5u16 | 0x4000).to_be_bytes());
        let ci = content(img);
        assert!(differences("/dev/sdq3", &ci, &ci).is_empty());
        let e = one(differences("/dev/sdq3", &ci, &src));
        assert_eq!(
            e,
            "/dev/sdq3: made without asciici (case-insensitive names), which the source's xfs had: the rescue image's mkfs turned it off"
        );
        let e = one(differences("/dev/sdq3", &src, &ci));
        assert_eq!(
            e,
            "/dev/sdq3: made with asciici (case-insensitive names), which the source's xfs didn't have: the rescue image's mkfs turned it on"
        );
        // Another block size, and another label.
        let mut img = xfs::sample::image("other");
        img[4..8].copy_from_slice(&1024u32.to_be_bytes());
        let d = differences("/dev/sdq3", &src, &content(img));
        assert_eq!(
            d,
            vec![
                "/dev/sdq3: its label reads back as \"other\", not the source's \"data\"",
                "/dev/sdq3: its block_size reads back as 1024, not the source's 4096"
            ]
        );
    }

    #[test]
    fn btrfs() {
        // compress_zstd is the kernel's, once something is compressed;
        // mkfs.btrfs never sets it.
        let src = content(btrfs::sample::image(
            "fedora",
            0x1 | 0x10 | 0x20 | 0x40 | 0x100 | 0x200,
        ));
        let made = content(btrfs::sample::image(
            "fedora",
            0x1 | 0x20 | 0x40 | 0x100 | 0x200,
        ));
        assert!(differences("/dev/vda3", &src, &made).is_empty());
        // block-group-tree (compat_ro) the source didn't have.
        let mut img = btrfs::sample::image("fedora", 0x1 | 0x20 | 0x40 | 0x100 | 0x200);
        img[0x10000 + 0xb4..0x10000 + 0xbc].copy_from_slice(&0xbu64.to_le_bytes());
        let e = one(differences("/dev/vda3", &src, &content(img)));
        assert_eq!(
            e,
            "/dev/vda3: made with block_group_tree, which the source's btrfs didn't have: the rescue image's mkfs turned it on"
        );
        // no-holes off, mixed block groups on.
        let e = differences(
            "/dev/vda3",
            &src,
            &content(btrfs::sample::image(
                "fedora",
                0x1 | 0x4 | 0x20 | 0x40 | 0x100,
            )),
        );
        assert_eq!(
            e,
            vec![
                "/dev/vda3: made with mixed_groups, which the source's btrfs didn't have: the rescue image's mkfs turned it on",
                "/dev/vda3: made without no_holes, which the source's btrfs had: the rescue image's mkfs turned it off"
            ]
        );
    }

    #[test]
    fn f2fs() {
        // The superblock's version is the f2fs-tools release that made it.
        let src = with(
            &content(f2fs::sample::image("mintroot", 0x0008 | 0x0020)),
            "version",
            "1.17".into(),
        );
        assert!(
            differences(
                "/dev/vda2",
                &src,
                &content(f2fs::sample::image("mintroot", 0x0008 | 0x0020))
            )
            .is_empty()
        );
        // mkfs.f2fs can't be asked to leave sb_checksum off: only this sees it.
        let e = one(differences(
            "/dev/vda2",
            &src,
            &content(f2fs::sample::image("mintroot", 0x0008 | 0x0020 | 0x0800)),
        ));
        assert_eq!(
            e,
            "/dev/vda2: made with sb_checksum, which the source's f2fs didn't have: the rescue image's mkfs turned it on"
        );
        // atomic_write isn't mkfs.f2fs's to set.
        let src = content(f2fs::sample::image("mintroot", 0x0004));
        assert!(
            differences(
                "/dev/vda2",
                &src,
                &content(f2fs::sample::image("mintroot", 0))
            )
            .is_empty()
        );
    }

    #[test]
    fn nilfs2() {
        let src = content(nilfs2::sample::image("zorinroot", 1));
        assert!(
            differences(
                "/dev/vda2",
                &src,
                &content(nilfs2::sample::image("zorinroot", 1))
            )
            .is_empty()
        );
        let e = one(differences(
            "/dev/vda2",
            &src,
            &content(nilfs2::sample::image("zorinroot", 0)),
        ));
        assert_eq!(
            e,
            "/dev/vda2: made without block_count, which the source's nilfs2 had: the rescue image's mkfs turned it off"
        );
    }

    #[test]
    fn jfs() {
        let src = content(misc::sample::jfs(1, "root"));
        assert!(differences("/dev/vda2", &src, &content(misc::sample::jfs(1, "root"))).is_empty());
        // jfs_tune -U left version 2.
        let e = one(differences(
            "/dev/vda2",
            &src,
            &content(misc::sample::jfs(2, "root")),
        ));
        assert_eq!(
            e,
            "/dev/vda2: its superblock version reads back as 2, not the source's 1"
        );
    }

    #[test]
    fn fat() {
        let src = content(fat::sample::fat32(1 << 20, 0x1234_abcd, "EFI"));
        assert!(
            differences(
                "/dev/vda1",
                &src,
                &content(fat::sample::fat32(1 << 20, 0x1234_abcd, "EFI"))
            )
            .is_empty()
        );
        // The source's dump lowercased: the UUID is compared without case.
        let lower = with(&src, "uuid", "1234-abcd".into());
        assert!(
            differences(
                "/dev/vda1",
                &lower,
                &content(fat::sample::fat32(1 << 20, 0x1234_abcd, "EFI"))
            )
            .is_empty()
        );
        let d = differences(
            "/dev/vda1",
            &src,
            &content(fat::sample::fat16(32768, 0x1234_abcd, "EFI")),
        );
        assert!(
            d.contains(
                &"/dev/vda1: its fat_bits reads back as 16, not the source's 32".to_string()
            ),
            "{d:?}"
        );
        let e = one(differences(
            "/dev/vda1",
            &src,
            &content(fat::sample::fat32(1 << 20, 0x1234_abce, "EFI")),
        ));
        assert_eq!(
            e,
            "/dev/vda1: its UUID reads back as 1234-ABCE, not the source's 1234-ABCD"
        );
        // Its sector count: held to the source's on a whole disk only, where
        // mkfs.fat is told it (and may go past the disk's end).
        let bigger = content(fat::sample::fat32((1 << 20) + 2, 0x1234_abcd, "EFI"));
        assert!(differences("/dev/vda1", &src, &bigger).is_empty());
        let whole = with(
            &src,
            "mbr",
            crate::json::parse(r#"{"entries":[]}"#).unwrap(),
        );
        let e = one(differences("/dev/sdr", &whole, &bigger));
        assert_eq!(
            e,
            "/dev/sdr: its total_sectors reads back as 1048578, not the source's 1048576"
        );
        assert!(line("/dev/sdr", &whole).contains("sector count"));
    }

    #[test]
    fn swap() {
        let src = content(misc::sample::swap(256, "swap0"));
        assert!(
            differences(
                "/dev/vda3",
                &src,
                &content(misc::sample::swap(512, "swap0"))
            )
            .is_empty()
        );
        let e = one(differences(
            "/dev/vda3",
            &src,
            &content(misc::sample::swap(256, "")),
        ));
        assert_eq!(
            e,
            "/dev/vda3: its label reads back as none, not the source's \"swap0\""
        );
        let e = one(differences(
            "/dev/vda3",
            &with(&src, "page_size", 65536u64.into()),
            &content(misc::sample::swap(256, "swap0")),
        ));
        assert_eq!(
            e,
            "/dev/vda3: its page_size reads back as 4096, not the source's 65536"
        );
    }

    #[test]
    fn bcachefs() {
        // NixOS 26.05's: written at 1.39 by its kernel, version_min 1.13,
        // which format is asked for.  The superblock's size is noise.
        let src = with(
            &with(
                &content(bcachefs::sample::image("nixroot", 0)),
                "version",
                "1.39".into(),
            ),
            "u64s",
            999u64.into(),
        );
        assert!(
            differences(
                "/dev/vda2",
                &src,
                &content(bcachefs::sample::image("nixroot", 0))
            )
            .is_empty()
        );
        let mut img = bcachefs::sample::image("nixroot", 0);
        img[4096 + 18..4096 + 20].copy_from_slice(&((1u16 << 10) | 39).to_le_bytes());
        let e = one(differences("/dev/vda2", &src, &content(img)));
        assert_eq!(
            e,
            "/dev/vda2: its version_min reads back as 1.39, not 1.13, the version format was asked for"
        );
    }

    #[test]
    fn another_type_or_nothing() {
        let src = content(xfs::sample::image("data"));
        let e = one(differences(
            "/dev/vdb1",
            &src,
            &content(misc::sample::swap(64, "")),
        ));
        assert_eq!(e, "/dev/vdb1: reads back as swap, not the source's xfs");
    }

    /// check reads the device itself, through the Sys.
    #[test]
    fn check_reads_the_device() {
        use crate::sys::FakeRunner;
        let t = crate::testutil::Tree::new("load-readback");
        let mut img = xfs::sample::image("data");
        t.file("/dev/sdq3", &img);
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let src = content(img.clone());
        assert_eq!(check(&s, "/dev/sdq3", &src), Ok(()));
        img[216..220].copy_from_slice(&(0x2bu32 | 0x40 | 0x80).to_be_bytes());
        t.file("/dev/sdq3", &img);
        let e = check(&s, "/dev/sdq3", &src).unwrap_err();
        assert_eq!(
            e,
            "/dev/sdq3: made with exchange, which the source's xfs didn't have: the rescue image's mkfs turned it on; /dev/sdq3: made with parent, which the source's xfs didn't have: the rescue image's mkfs turned it on"
        );
        t.file("/dev/sdq3", vec![0u8; 65536]);
        assert_eq!(
            check(&s, "/dev/sdq3", &src).unwrap_err(),
            "/dev/sdq3: bko-holt's probe finds nothing on it, not the source's xfs"
        );
        assert_eq!(
            check(&s, "/dev/sdq9", &src).unwrap_err(),
            "/dev/sdq9: can't be read back"
        );
    }

    /// The open stage's read-back of a container's member (J14): its type
    /// and identifier, or a pool member's pool name where the layout keeps
    /// no GUID; nothing a run changes.
    #[test]
    fn a_containers_identity() {
        let v = |t: &str| crate::json::parse(t).unwrap();
        let md = v(
            r#"{"type":"linux_raid_member","uuid":"0a0b0c0d-1111-2222-3333-444455556666","events":7}"#,
        );
        assert!(identity("/dev/sdq1", &md, &with(&md, "events", Value::from(90u64))).is_empty());
        let upper = with(
            &md,
            "uuid",
            Value::from("0A0B0C0D-1111-2222-3333-444455556666"),
        );
        assert!(identity("/dev/sdq1", &md, &upper).is_empty());
        assert_eq!(
            one(identity(
                "/dev/sdq1",
                &md,
                &with(
                    &md,
                    "uuid",
                    Value::from("ffffffff-1111-2222-3333-444455556666")
                )
            )),
            "/dev/sdq1: its linux_raid_member is ffffffff-1111-2222-3333-444455556666, not the layout's 0a0b0c0d-1111-2222-3333-444455556666; left alone, nothing opened on it"
        );
        assert_eq!(
            one(differences(
                "/dev/sdq1",
                &md,
                &v(r#"{"type":"ext4","uuid":"0a0b0c0d-1111-2222-3333-444455556666"}"#)
            )),
            "/dev/sdq1: holds ext4, not the layout's linux_raid_member; left alone, nothing opened on it"
        );
        let pool = v(r#"{"type":"zfs_member","label":"rpool","txg":5}"#);
        assert!(
            identity(
                "/dev/sdq2",
                &pool,
                &v(r#"{"type":"zfs_member","label":"rpool","uuid":"123","txg":99}"#)
            )
            .is_empty()
        );
        assert_eq!(
            one(identity(
                "/dev/sdq2",
                &pool,
                &v(r#"{"type":"zfs_member","label":"bpool"}"#)
            )),
            "/dev/sdq2: a member of pool bpool, not the layout's rpool; left alone, nothing opened on it"
        );
        assert_eq!(
            line("/dev/sdq2", &pool),
            "# check: /dev/sdq2 is still the layout's zfs_member named rpool (read back by bko-holt's own probe), before it is opened\n"
        );
        // Read from the device itself: a LUKS header, then nothing.
        use crate::sys::FakeRunner;
        let t = crate::testutil::Tree::new("load-readback-open");
        let u = "a3a3a3a3-0000-4000-8000-000000000003";
        t.file("/dev/sdq3", probe::luks::sample::luks2(u, ""));
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        let luks = v(&format!(
            r#"{{"type":"crypto_LUKS","uuid":"{u}","version":"2"}}"#
        ));
        assert_eq!(check(&s, "/dev/sdq3", &luks), Ok(()));
        let other = with(
            &luks,
            "uuid",
            Value::from("b4b4b4b4-0000-4000-8000-000000000003"),
        );
        assert!(
            check(&s, "/dev/sdq3", &other)
                .unwrap_err()
                .contains("not the layout's b4b4b4b4")
        );
        t.file("/dev/sdq3", vec![0u8; 65536]);
        assert_eq!(
            check(&s, "/dev/sdq3", &luks).unwrap_err(),
            "/dev/sdq3: bko-holt's probe finds nothing on it, not the layout's crypto_LUKS; left alone, nothing opened on it"
        );
    }

    /// The read-back after `cryptsetup open --persistent`: the header's
    /// persistent flags are exactly the source's, as a set (order and
    /// repeats don't count); one missing, one more, or both is a
    /// difference naming both sets; not LUKS2, or a JSON area that doesn't
    /// read, too.
    #[test]
    fn luks2_persistent_flags_read_back() {
        let v = |t: &str| crate::json::parse(t).unwrap();
        let want = |f: &str| luks2_flags_want(&v(f));
        let got = |f: &str| {
            v(&format!(
                r#"{{"type":"crypto_LUKS","version":"2","uuid":"u","config_flags":{f}}}"#
            ))
        };
        let ad = want(r#"["allow-discards"]"#);
        assert_eq!(
            ad,
            v(
                r#"{"type":"crypto_LUKS","version":"2","config_flags":["allow-discards"],"readback_of":"config_flags"}"#
            )
        );
        assert!(differences("/dev/vdb3", &ad, &got(r#"["allow-discards"]"#)).is_empty());
        // Order and repeats.
        let two = want(r#"["same-cpu-crypt","allow-discards","same-cpu-crypt"]"#);
        assert!(
            luks2_flags(
                "/dev/vdb3",
                &two,
                &got(r#"["allow-discards","same-cpu-crypt"]"#)
            )
            .is_empty()
        );
        assert!(
            luks2_flags(
                "/dev/vdb3",
                &two,
                &got(r#"["same-cpu-crypt","allow-discards"]"#)
            )
            .is_empty()
        );
        // Missing (cryptsetup's "cannot make flags persistent", or one the
        // kernel didn't report active).
        assert_eq!(
            one(differences("/dev/vdb3", &ad, &got("[]"))),
            "/dev/vdb3: its LUKS2 header's persistent flags (config.flags) read back as none, not the source's allow-discards (without allow-discards); cryptsetup open --persistent exits 0 even when it can't write them"
        );
        assert_eq!(
            one(luks2_flags(
                "/dev/vdb3",
                &ad,
                &v(r#"{"type":"crypto_LUKS","version":"2"}"#)
            )),
            one(luks2_flags("/dev/vdb3", &ad, &got("[]")))
        );
        assert_eq!(
            one(luks2_flags(
                "/dev/vdb3",
                &two,
                &got(r#"["allow-discards"]"#)
            )),
            "/dev/vdb3: its LUKS2 header's persistent flags (config.flags) read back as allow-discards, not the source's allow-discards, same-cpu-crypt (without same-cpu-crypt); cryptsetup open --persistent exits 0 even when it can't write them"
        );
        // One more.
        assert_eq!(
            one(luks2_flags(
                "/dev/vdb3",
                &ad,
                &got(r#"["no-read-workqueue","allow-discards"]"#)
            )),
            "/dev/vdb3: its LUKS2 header's persistent flags (config.flags) read back as allow-discards, no-read-workqueue, not the source's allow-discards (with no-read-workqueue, which the source's didn't have); cryptsetup open --persistent exits 0 even when it can't write them"
        );
        // Both, and a flag that isn't a string.
        assert_eq!(
            one(luks2_flags(
                "/dev/vdb3",
                &two,
                &got(r#"["allow-discards",7]"#)
            )),
            "/dev/vdb3: its LUKS2 header's persistent flags (config.flags) read back as 7, allow-discards, not the source's allow-discards, same-cpu-crypt (without same-cpu-crypt, with 7, which the source's didn't have); cryptsetup open --persistent exits 0 even when it can't write them"
        );
        // Not the LUKS2 container luksFormat made.
        assert_eq!(
            one(luks2_flags(
                "/dev/vdb3",
                &ad,
                &v(r#"{"type":"crypto_LUKS","version":"1","config_flags":["allow-discards"]}"#)
            )),
            "/dev/vdb3: reads back as LUKS1, not the LUKS2 container luksFormat just made"
        );
        assert_eq!(
            one(differences("/dev/vdb3", &ad, &v(r#"{"type":"ext4"}"#))),
            "/dev/vdb3: reads back as ext4, not the LUKS2 container luksFormat just made"
        );
        assert_eq!(
            one(luks2_flags(
                "/dev/vdb3",
                &ad,
                &v(
                    r#"{"type":"crypto_LUKS","version":"2","json_error":"bad at 3","config_flags":["allow-discards"]}"#
                )
            )),
            "/dev/vdb3: its LUKS2 header's JSON area can't be read back (bad at 3), so its persistent flags can't be checked"
        );
        // The plan's line, and the step is a read-back, not a note.
        let c = crate::load::commands::Cmd::read_back("/dev/vdb3", &two);
        assert_eq!(
            c.shell(),
            "# check: /dev/vdb3's LUKS2 header has exactly the source's persistent flags (allow-discards, same-cpu-crypt) (read back by bko-holt's own probe)\n"
        );
        assert!(!c.is_note());
        // Read from the device itself: the sample header has allow-discards.
        use crate::sys::FakeRunner;
        let t = crate::testutil::Tree::new("load-readback-luks2-flags");
        t.file(
            "/dev/sdq3",
            probe::luks::sample::luks2("a3a3a3a3-0000-4000-8000-000000000003", ""),
        );
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        assert_eq!(check(&s, "/dev/sdq3", &ad), Ok(()));
        assert!(
            check(&s, "/dev/sdq3", &two)
                .unwrap_err()
                .starts_with("/dev/sdq3: its LUKS2 header's persistent flags (config.flags) read back as allow-discards, not the source's allow-discards, same-cpu-crypt (without same-cpu-crypt)")
        );
        t.file("/dev/sdq3", vec![0u8; 65536]);
        assert_eq!(
            check(&s, "/dev/sdq3", &ad).unwrap_err(),
            "/dev/sdq3: bko-holt's probe finds nothing on it, not the LUKS2 container luksFormat just made, so its persistent flags can't be checked"
        );
    }

    #[test]
    fn unnamed_features() {
        for f in [
            "FEATURE_C13",
            "FEATURE_I5",
            "FEATURE_R20",
            "incompat_bit15",
            "compat_ro_bit9",
            "feature_bit20",
            "compat_bit3",
            "features2_bit0",
        ] {
            assert!(is_unnamed(f), "{f}");
        }
        for f in [
            "FEATURE_",
            "FEATURE_X1",
            "has_journal",
            "64bit",
            "orphan_file",
            "incompat_bit",
            "rabbit",
        ] {
            assert!(!is_unnamed(f), "{f}");
        }
        let mut img = btrfs::sample::image("", 0x1 | (1 << 40));
        img[0x10000 + 0xb4..0x10000 + 0xbc].copy_from_slice(&(3u64 | 1 << 9).to_le_bytes());
        assert_eq!(
            unnamed(&content(img)),
            vec!["incompat_bit40", "compat_ro_bit9"]
        );
        assert!(unnamed(&content(xfs::sample::image("x"))).is_empty());
    }

    #[test]
    fn plan_line() {
        let c = crate::load::commands::Cmd::read_back(
            "/dev/sdq3",
            &content(xfs::sample::image("data")),
        );
        assert_eq!(
            c.shell(),
            "# check: /dev/sdq3 is xfs with the source's features (read back by bko-holt's own probe)\n"
        );
        assert!(!c.is_note());
        assert_eq!(
            line("/dev/vda3", &content(misc::sample::swap(64, ""))),
            "# check: /dev/vda3 is swap with the source's UUID, label and page size (read back by bko-holt's own probe)\n"
        );
    }

    fn without(src: &Value, key: &str) -> Value {
        let mut v = src.clone();
        if let Value::Obj(o) = &mut v {
            assert!(o.iter().any(|(k, _)| k == key), "{key}: not in {src:?}");
            o.retain(|(k, _)| k != key);
        }
        v
    }

    /// A filesystem or container made without the source's UUID is a
    /// difference, not a match: fstab, crypttab and the loader name it.
    #[test]
    fn mutation_a_missing_uuid_is_a_difference() {
        let src = content(xfs::sample::image("data"));
        let e = one(differences("/dev/vda2", &src, &without(&src, "uuid")));
        assert!(e.contains("its UUID reads back as none"), "{e}");
        let md = crate::json::parse(
            r#"{"type":"linux_raid_member","uuid":"0a0b0c0d-1111-2222-3333-444455556666"}"#,
        )
        .unwrap();
        let e = one(identity("/dev/sdq1", &md, &without(&md, "uuid")));
        assert!(e.contains("without an identifier"), "{e}");
    }

    /// The source had no label; one mkfs gave is a difference.
    #[test]
    fn mutation_a_label_the_source_hadnt_is_a_difference() {
        let e = one(differences(
            "/dev/vda3",
            &content(misc::sample::swap(256, "")),
            &content(misc::sample::swap(256, "added")),
        ));
        assert_eq!(
            e,
            "/dev/vda3: its label reads back as \"added\", not the source's none"
        );
    }

    /// Every geometry field is held: one that differs, and one the made
    /// filesystem doesn't give; bcachefs's version_min likewise.
    #[test]
    fn mutation_each_geometry_field_is_held() {
        let fat = content(fat::sample::fat32(1 << 20, 0x1234_abcd, "EFI"));
        for k in ["fat_bits", "bytes_per_sector", "sectors_per_cluster"] {
            let e = one(differences("/dev/vda1", &fat, &with(&fat, k, 64u64.into())));
            assert!(e.contains(&format!("its {k} reads back as 64")), "{e}");
            let e = one(differences("/dev/vda1", &fat, &without(&fat, k)));
            assert!(e.contains(&format!("its {k} reads back as none")), "{e}");
        }
        let src = content(bcachefs::sample::image("nixroot", 0));
        let e = one(differences(
            "/dev/vda2",
            &src,
            &without(&src, "version_min"),
        ));
        assert!(e.contains("its version_min reads back as none"), "{e}");
    }

    /// A stale signature of another type that the probe ranks first doesn't
    /// stand for the filesystem just made.
    #[test]
    fn mutation_check_reads_the_sources_type_beside_a_stale_signature() {
        use crate::sys::FakeRunner;
        let t = crate::testutil::Tree::new("load-readback-stale");
        let made = ext::sample::image(T_COMPAT, T_INCOMPAT, T_RO, "root");
        let mut img = made.clone();
        img[..512].copy_from_slice(&xfs::sample::image("old")[..512]);
        let found = probe::probe_all(&MemSource(img.clone()));
        let kinds: Vec<&str> = found.iter().map(|c| c.kind.as_str()).collect();
        assert_eq!(kinds.first(), Some(&"xfs"), "{kinds:?}");
        assert!(kinds.contains(&"ext4"), "{kinds:?}");
        t.file("/dev/sdq3", &img);
        let s = Sys::new(t.root(), Box::new(FakeRunner::default()), true);
        assert_eq!(check(&s, "/dev/sdq3", &content(made)), Ok(()));
    }
}
