//! OpenBSD's softraid volumes (docs/design/openbsd-crypto.md).  `dump`
//! reports each volume `bioctl softraid0` lists as a virtual disk on its
//! chunks (`storage.softraid_volumes`), with its level, its chunks, what
//! unlocks a CRYPTO one and its KDF rounds (read off the chunk's softraid
//! metadata), and the volume's own MBR, disklabel and partitions as a
//! plain disk's.  No key material is read or kept.
//!
//! `load` makes a CRYPTO volume again on its chunk's new partition with
//! `bioctl -c C`, gives it its own MBR (`fdisk -iy`) and the source's
//! disklabel with its DUID, and names its partitions by that DUID
//! (739d98841b65e745.a), which newfs and mount take as they take a device:
//! the volume's own device (sdN) is known only once bioctl has made it, so
//! the few commands that need it (fdisk, disklabel, installboot) find it as
//! install.sub does, from `bioctl softraid0`'s Device column, when they run.
//! close leaves the volume attached (bioctl -d would clear its bootable
//! flag).  Other levels and key-disk volumes are dumped but refused.

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use super::Family;
use super::labelled::disk_names;
use crate::json::{Obj, Value};
use crate::load::RUN_DIR;
use crate::load::commands::{Builder, Cmd, OnMark};
use crate::load::layout::Layout;
use crate::sys::Sys;

// ---- dump -------------------------------------------------------------

/// A volume as `bioctl softraid0` lists it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Volume {
    pub controller: Option<String>,
    pub id: Option<u32>,
    pub status: String,
    /// In bytes (bioctl without -h).
    pub size: Option<u64>,
    /// Its disk (sd1).
    pub device: String,
    /// CRYPTO, RAID0, RAID1, RAID5, CONCAT, RAID1C.
    pub level: String,
    /// The data chunks (sd0a).
    pub chunks: Vec<String>,
    /// A CRYPTO volume's key disk, which bioctl lists as a chunk whose size
    /// is "key disk".
    pub key_disk: Option<String>,
}

/// `bioctl softraid0`: a volume line ("softraid0 0 Online 17179566080 sd1
/// CRYPTO"), then a line per chunk ("0 Online 17179566080 0:0.0 noencl
/// <sd0a>").
pub fn parse_bioctl(text: &str) -> Vec<Volume> {
    // autorewritten
    let mut volumes: Vec<Volume> = Vec::new();
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        if let Some(chunk) = words.iter().rev().find_map(|w| in_brackets(w)) {
            let Some(volume) = volumes.last_mut() else {
                continue;
            };
            if line.contains("key disk") {
                volume.key_disk = Some(chunk.to_string());
            } else {
                volume.chunks.push(chunk.to_string());
            }
        } else {
            volumes.extend(volume_line(&words));
        }
    }
    volumes
}

/// The chunk that a word like `<sd0a>` names.
fn in_brackets(word: &str) -> Option<&str> {
    word.strip_prefix('<')?
        .strip_suffix('>')
        .filter(|chunk| !chunk.is_empty())
}

/// The volume whose line these words are.  They are told by where they stand
/// from its device, the first sdN: size and status, which must be there,
/// then id and controller to its left, the level to its right.
fn volume_line(words: &[&str]) -> Option<Volume> {
    // autorewritten
    let (left, right) = words.split_at(words.iter().position(|w| is_sd(w))?);
    let (mut left, mut right) = (left.iter().copied().rev(), right.iter().copied());
    Some(Volume {
        size: left.next()?.parse().ok(),
        status: left.next()?.to_string(),
        id: left.next().and_then(|id| id.parse().ok()),
        controller: left.next().map(str::to_string),
        device: right.next()?.to_string(),
        level: right.next().unwrap_or_default().to_string(),
        ..Volume::default()
    })
}

/// Whether a word is a disk's name: sd and its number.
fn is_sd(word: &str) -> bool {
    word.strip_prefix("sd")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
}

/// Where a chunk's softraid metadata starts: `SR_META_OFFSET`, 16 blocks of
/// 512 bytes; and how much of it dump reads (`SR_META_SIZE`, 64 blocks).
pub const META_OFFSET: u64 = 16 * 512;
pub const META_LEN: usize = 64 * 512;

/// The KDF hint types (`SR_CRYPTOKDFT_*`).
pub const KDF_PBKDF2: u32 = 1;
pub const KDF_KEYDISK: u32 = 2;
pub const KDF_BCRYPT_PBKDF: u32 = 3;

/// A CRYPTO volume's KDF hint, from its chunk's metadata: the type, and the
/// rounds of a passphrase's (PBKDF2 or `bcrypt_pbkdf`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KdfHint {
    pub kind: u32,
    pub rounds: Option<u32>,
}

impl KdfHint {
    pub fn name(&self) -> Option<&'static str> {
        match self.kind {
            KDF_PBKDF2 => Some("pbkdf2"),
            KDF_KEYDISK => Some("keydisk"),
            KDF_BCRYPT_PBKDF => Some("bcrypt_pbkdf"),
            _ => None,
        }
    }
}

/// The KDF hint in a chunk's softraid metadata (`meta`, from `META_OFFSET`):
/// a struct `sr_metadata` (magic "marcCRAM", version 6), a struct
/// `sr_meta_chunk` per chunk, then the optional metadata, each a header
/// (type, length) and its body.  The CRYPTO one's (type 1) holds the hint 2152
/// bytes in: len, type, rounds, salt.  None for anything else.
pub fn kdf_hint(meta: &[u8]) -> Option<KdfHint> {
    // autorewritten
    use crate::bytes::le32;
    const SR_META_VERSION: u32 = 6;
    const SR_METADATA_LEN: usize = 168;
    const SR_META_CHUNK_LEN: usize = 92;
    const SR_OPT_CRYPTO: u32 = 1;
    const HINT_AT: usize = 24 + 4 * 4 + 64 + 32 * 64;
    // The hint up to its salt.
    const HINT_END: usize = HINT_AT + 12;
    // struct sr_crypto_pbkdf: 4 + 4 + 4 + 128 of salt.
    const PBKDF_LEN: u32 = 140;

    if !meta.starts_with(b"marcCRAM") || le32(meta, 8) != SR_META_VERSION {
        return None;
    }
    let chunks = le32(meta, 32) as usize;
    let optional = le32(meta, 40) as usize;
    let mut rest = meta.get(SR_METADATA_LEN + SR_META_CHUNK_LEN * chunks..)?;
    // The count is the disk's word: no more than 16 are looked at.
    for _ in 0..optional.min(16) {
        let header = rest.get(..8)?;
        let (kind, len) = (le32(header, 0), le32(header, 4) as usize);
        if kind == SR_OPT_CRYPTO {
            if len < HINT_END {
                return None;
            }
            let hint = rest.get(HINT_AT..HINT_END)?;
            let (hint_len, kind) = (le32(hint, 0), le32(hint, 4));
            let has_rounds = matches!(kind, KDF_PBKDF2 | KDF_BCRYPT_PBKDF) && hint_len == PBKDF_LEN;
            return Some(KdfHint {
                kind,
                rounds: has_rounds.then(|| le32(hint, 8)),
            });
        }
        // Its length counts its header: a shorter one is damage.
        if len < 8 {
            return None;
        }
        rest = rest.get(len..)?;
    }
    None
}

/// The volume's `softraid` record: what bioctl says of it, what unlocks a
/// CRYPTO one, and its KDF.
pub fn volume_json(v: &Volume, hint: Option<KdfHint>) -> Value {
    // autorewritten
    let encrypted = matches!(v.level.as_str(), "CRYPTO" | "RAID1C");
    let by_key_disk = v.key_disk.is_some() || hint.is_some_and(|h| h.kind == KDF_KEYDISK);
    let key = if by_key_disk { "keydisk" } else { "passphrase" };
    Obj::new()
        .set("controller", v.controller.clone())
        .set("volume_id", v.id.map(u64::from))
        .set("level", v.level.as_str())
        .set("status", v.status.as_str())
        .set("size_bytes", v.size)
        .set("chunks", v.chunks.clone())
        .set("key", encrypted.then_some(key))
        .set_some("key_disk", v.key_disk.clone())
        .set_some("kdf", hint.and_then(|h| h.name()))
        .set_some("kdf_rounds", hint.and_then(|h| h.rounds).map(u64::from))
        .build()
}

/// A node load names by DUID (OpenBSD: 739d98841b65e745.a, a softraid
/// volume's partition) as the device that has that DUID now (/dev/sd3a),
/// from hw.disknames.  None for any other node, or a DUID no disk has.
pub fn duid_path(sys: &Sys, node: &str) -> Option<String> {
    let (duid, letter) = duid_node(node)?;
    let listed = sys.run("sysctl", &["-n", "hw.disknames"])?;
    disk_names(Family::OpenBsd, &listed)
        .into_iter()
        .find(|(_, its_duid)| its_duid.as_deref() == Some(duid))
        .map(|(disk, _)| format!("/dev/{disk}{letter}"))
}

/// A node named by DUID (739d98841b65e745.a): its DUID and letter.  load
/// names a softraid volume's partitions so, and nothing else.
pub(crate) fn duid_node(node: &str) -> Option<(&str, &str)> {
    let (duid, letter) = node.split_once('.')?;
    let is_duid = duid.len() == 16 && duid.bytes().all(|c| c.is_ascii_hexdigit());
    let is_letter = matches!(letter.as_bytes(), [b'a'..=b'z']);
    (is_duid && is_letter).then_some((duid, letter))
}

/// Whether a node load made is a softraid volume's partition, which close
/// leaves attached (status's close row doesn't count it as open).
pub fn is_volume_node(node: &str) -> bool {
    duid_node(node).is_some()
}

// ---- load -------------------------------------------------------------

/// A softraid volume of a layout.
#[derive(Debug)]
struct Vol {
    name: String,
    /// All the dump has of it: a disk's record.
    rec: Value,
    /// Its `softraid` record (`volume_json`).
    sr: Value,
    duid: Option<String>,
    /// Its disklabel's partitions: (name, letter).
    parts: Vec<(String, String)>,
}

impl Vol {
    /// A text of its `softraid` record, "" where it has none.
    fn str(&self, k: &str) -> String {
        s(&self.sr, k).unwrap_or_default()
    }

    fn chunks(&self) -> Vec<String> {
        self.sr
            .arr_at(&["chunks"])
            .iter()
            .filter_map(|c| c.as_str().map(str::to_string))
            .collect()
    }
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get_str(k).map(str::to_string)
}

fn volumes(layout: &Layout) -> Vec<Vol> {
    // autorewritten
    layout
        .arr(&["storage", "softraid_volumes"])
        .iter()
        .filter_map(|v| {
            Some(Vol {
                name: s(v, "name")?,
                rec: v.clone(),
                sr: v.get("softraid").cloned().unwrap_or(Value::Null),
                duid: s(v, "duid"),
                parts: v
                    .arr_at(&["label_partitions"])
                    .iter()
                    .filter_map(|p| Some((s(p, "name")?, s(p, "letter")?)))
                    .collect(),
            })
        })
        .collect()
}

/// What's in the volumes' disklabel partitions, for format.
pub(crate) fn leaves(layout: &Layout) -> Vec<(String, Value)> {
    // autorewritten
    let mut out = Vec::new();
    for v in layout.arr(&["storage", "softraid_volumes"]) {
        for p in v.arr_at(&["label_partitions"]) {
            let content = p.get("content").filter(|c| !c.is_null());
            if let (Some(name), Some(content)) = (s(p, "name"), content) {
                out.push((name, content.clone()));
            }
        }
    }
    out
}

/// Whether a volume's own MBR is the one `fdisk -iy` makes: a single
/// OpenBSD partition from sector 64 to the end.
fn default_mbr(rec: &Value) -> bool {
    let [part] = rec.arr_at(&["partitions"]) else {
        return false;
    };
    let sector = rec.get_u64("logical_sector_size").unwrap_or(0).max(512);
    let total = rec.get_u64("size_bytes").unwrap_or(0) / sector;
    part.get_str("type") == Some("0xa6")
        && part.get_u64("start_lba") == Some(64)
        && part.get_u64("sectors") == total.checked_sub(64)
}

/// close's unmount of $m where the tree is on a softraid volume: umount,
/// and if that fails while fstat lists no file open on $m (a reference the
/// kernel holds, not a process's), umount -f, saying so; else stop, as
/// when fstat itself fails.  A file is on $m when fstat's MOUNT column (the
/// fifth field, or a later one should a command name have a space) is $m.
/// Not `fstat -f $m`, which matches by device number: in the rescue image
/// (OpenBSD 8.0), with $m on sd4 (device 0x10400 and up; the volume is sd4
/// there), it listed the program files of processes running from the
/// image's root, sd0a, so close stopped on a tree with nothing open, and
/// it missed a process whose working directory was $m, which a forced
/// unmount would have pulled from under it.
pub const UMOUNT_BUSY: &str = concat!(
    r#"umount "$m" || { o=$(fstat) && "#,
    r#"! printf '%s\n' "$o" | awk -v m="$m" '{ for (i = 5; i <= NF; i++) if ($i == m) f = 1 } END { exit !f }' && "#,
    r#"echo "bko-holt: $m is busy with no file open on it: umount -f" >&2 && "#,
    r#"umount -f "$m"; } || exit"#,
);

/// A shell prefix that sets $v to the softraid volume whose chunk is
/// `chunk` (sd2a), from `bioctl softraid0`'s Device column, or stops.
fn find_volume(chunk: &str) -> String {
    // autorewritten
    let quoted = crate::load::shell_quote(chunk);
    // A plain name stands in awk's program as it is; one the shell needs
    // quoted could end a string there, so awk gets it as $C.
    let (env, tag) = if quoted == chunk {
        (String::new(), format!(r#""<{chunk}>""#))
    } else {
        let tag = r#""<" ENVIRON["C"] ">""#;
        (format!("C={quoted} "), tag.to_string())
    };
    let none = crate::load::shell_quote(&format!("no softraid volume on {chunk}"));
    format!(
        r#"v=$(bioctl softraid0 2>/dev/null | {env}awk '{{ for (i = 1; i <= NF; i++) if ($i ~ /^sd[0-9]+$/) d = $i }} index($0, {tag}) {{ print d; exit }}'); [ -n "$v" ] || {{ echo {none} >&2; exit 1; }}; "#
    )
}

/// The longest softraid passphrase both bioctl -p and the restored system's
/// boot prompt take: the boot loader's `sr_crypto_passphrase_decrypt` reads
/// up to 1023 characters (`PASSPHRASE_LENGTH` 1024, with its NUL), but
/// bioctl's `derive_key` reads the file's first line with fgets into 1024
/// bytes and wants its newline among them, so 1022 and the newline
/// (OpenBSD's sys/lib/libsa/softraid.c and sbin/bioctl/bioctl.c, checked
/// 2026-11-24 for holt-json.md's `RT10c` Check).
const SOFTRAID_PASS_MAX: u64 = 1022;

/// The passphrase file bioctl -p reads: a copy of --key-file's, owned by
/// root and mode 600, as bioctl wants it.
fn pass_file(name: &str) -> String {
    format!("{RUN_DIR}/keys/{}.pass", super::safe_run_token(name, "vol"))
}

/// The shell command that copies --key-file's FILE to `to` for bioctl -p:
/// made new (so root's, load's user), mode 600 exactly (bioctl refuses any
/// other mode, 400 too), and ending in a newline.  bioctl reads the
/// passphrase as the file's first line and refuses one with no newline
/// ("invalid passphrase length", OpenBSD 8.0), where cryptsetup and geli
/// take a file without one: so one is added when the file has none, and the
/// passphrase is the same either way.
pub(crate) fn pass_copy(from: &str, to: &str) -> String {
    let from = crate::load::shell_quote(from);
    let to = crate::load::shell_quote(to);
    format!(
        r#"rm -f {to} && umask 077 && {{ cat {from} && if [ -n "$(tail -c 1 {from})" ]; then echo; fi; }} > {to} && chmod 600 {to}"#
    )
}

/// A volume nothing speaks against making, and what its steps need.
struct NewVolume<'a> {
    vol: &'a Vol,
    /// Its one chunk's name on the source (sd0a), and that chunk's node
    /// here (/dev/sd2a).
    chunk: String,
    node: String,
    duid: &'a str,
    disklabel: &'a str,
    /// Whether the source's had an MBR of its own.
    has_mbr: bool,
}

impl NewVolume<'_> {
    /// Its chunk as bioctl lists it (sd2a).
    fn at(&self) -> &str {
        self.node.trim_start_matches("/dev/")
    }

    /// What messages call it, as only bioctl decides which sdN it is.
    fn shown(&self) -> String {
        format!("<volume of {}>", self.at())
    }
}

impl Builder<'_> {
    /// Each softraid CRYPTO volume, once its chunk's disk is partitioned:
    /// bioctl makes it on the chunk, then its own MBR and the source's
    /// disklabel go on it, its DUID with it; what's in it is named by that
    /// DUID from here on.
    pub(crate) fn softraid_assemble(&mut self) -> Vec<Cmd> {
        // autorewritten
        let mut out = Vec::new();
        let mut on = OnMark::at(0);
        for v in volumes(self.layout) {
            let mut disks: Vec<String> = Vec::new();
            for d in v.chunks().iter().flat_map(|c| self.disks_under(c)) {
                if !disks.contains(&d) {
                    disks.push(d);
                }
            }
            on.next(&mut out, disks.clone());
            match self.softraid_checked(&v, &disks) {
                Ok(new) => {
                    let key_file = self.softraid_key(&new);
                    self.softraid_create(&new, key_file.as_deref(), &mut out);
                    self.softraid_label(&new, &mut out);
                }
                Err(why) => self.problems.push(format!("{}: {why}", v.name)),
            }
        }
        on.done(&mut out);
        out
    }

    /// V, which sits on DISKS, as load can make it, or why it can't.
    fn softraid_checked<'v>(
        &mut self,
        v: &'v Vol,
        disks: &[String],
    ) -> Result<NewVolume<'v>, String> {
        // autorewritten
        let level = v.str("level");
        let chunks = v.chunks();
        let nodes: Vec<Option<String>> = chunks.iter().map(|c| self.names.dev(c)).collect();
        let missing: Vec<&str> = chunks
            .iter()
            .zip(&nodes)
            .filter(|(_, node)| node.is_none())
            .map(|(chunk, _)| chunk.as_str())
            .collect();
        let nothing_makes = |on: &str| {
            format!(
                "the softraid {level} volume sits on {on}, which nothing in this layout makes (an unmapped disk?)"
            )
        };
        if chunks.is_empty() {
            return Err(nothing_makes("chunks the dump doesn't name"));
        }
        if !missing.is_empty() {
            return Err(nothing_makes(&missing.join(", ")));
        }
        if self.fam != Some(Family::OpenBsd) {
            return Err("softraid is OpenBSD's; bko-holt load makes it only on OpenBSD".into());
        }
        let Some(duid) = v.duid.as_deref() else {
            return Err(
                "the softraid volume's disklabel has no DUID, which load names its partitions by"
                    .into(),
            );
        };
        // What's in it is planned either way: a refusal from here on is the
        // volume's own problem.
        for (part, letter) in &v.parts {
            let node = format!("{duid}.{letter}");
            self.names.made.insert(part.clone(), node);
            self.under.insert(part.clone(), disks.to_vec());
        }
        let on = chunks.join(", ");
        if level != "CRYPTO" {
            return Err(format!(
                "a softraid {level} volume (on {on}); bko-holt load makes softraid CRYPTO volumes only"
            ));
        }
        if v.str("key") == "keydisk" {
            let disk = v.sr.get_str("key_disk");
            let disk = disk.map(|d| format!(" ({d})")).unwrap_or_default();
            return Err(format!(
                "a softraid CRYPTO volume a key disk{disk} unlocks; bko-holt load makes passphrase ones only"
            ));
        }
        let ([chunk], [Some(node)]) = (chunks.as_slice(), nodes.as_slice()) else {
            return Err(format!(
                "a softraid CRYPTO volume on {} chunks ({on}); CRYPTO has one",
                chunks.len()
            ));
        };
        let Some(disklabel) = v.rec.get_str("disklabel") else {
            return Err("the dump has no disklabel for the softraid volume".into());
        };
        let table = v.rec.str_at(&["partition_table", "type"]);
        if let Some(other) = table.filter(|t| *t != "dos") {
            return Err(format!(
                "the softraid volume holds a {other} table; load makes the MBR fdisk -i makes"
            ));
        }
        Ok(NewVolume {
            vol: v,
            chunk: chunk.clone(),
            node: node.clone(),
            duid,
            disklabel,
            has_mbr: table.is_some(),
        })
    }

    /// Asks for NEW's passphrase (holt-json.md, the plan's keys), and gives
    /// --key-file's FILE for it, if there is one.
    fn softraid_key(&mut self, new: &NewVolume<'_>) -> Option<String> {
        // autorewritten
        use crate::load::codes::{Problem, ProblemCode};
        let (name, duid, chunk) = (&new.vol.name, new.duid, &new.chunk);
        let shown = new.shown();
        self.notes.push(format!(
            "softraid CRYPTO volume {name} (on {chunk}): --key-file takes {name}, {duid}; it is {shown} until bioctl makes it"
        ));
        let given = self
            .opts
            .key_file(name)
            .or_else(|| self.opts.key_file(duid))
            .map(str::to_string);
        self.key_asks.push(crate::load::commands::KeyAsk {
            kind: "softraid",
            group: name.clone(),
            names: vec![name.clone(), duid.to_string()],
            devices: vec![chunk.clone()],
            provides: vec![name.clone()],
            unlock: "passphrase",
            given: given.is_some(),
            min_bytes: 1,
            max_bytes: SOFTRAID_PASS_MAX,
        });
        // Under --json nothing prompts: a problem when nobody gave it.
        if self.opts.json && given.is_none() {
            let text = format!(
                "{name}: give the softraid CRYPTO volume's new passphrase with --key-file {name}=FILE"
            );
            self.coded(
                Problem::new(ProblemCode::KeyNeeded, text)
                    .with("name", name.as_str())
                    .with("group", name.as_str())
                    .with("kind", "softraid"),
            );
        }
        given
    }

    /// bioctl makes NEW on its chunk, with --key-file's passphrase or one it
    /// asks for; the open stage's step attaches it again.
    fn softraid_create(&mut self, new: &NewVolume<'_>, key_file: Option<&str>, out: &mut Vec<Cmd>) {
        // autorewritten
        let (name, node, chunk) = (&new.vol.name, &new.node, &new.chunk);
        let mut bioctl = ["bioctl", "-C", "force", "-c", "C", "-l", node]
            .map(str::to_string)
            .to_vec();

        let rounds = new.vol.sr.get_u64("kdf_rounds");
        let kdf = match (new.vol.str("kdf").as_str(), rounds) {
            ("bcrypt_pbkdf", Some(r)) => {
                bioctl.extend(["-r".into(), r.to_string()]);
                format!("bcrypt_pbkdf, {r} rounds as the source's")
            }
            ("pbkdf2", _) => {
                self.notes.push(format!(
                    "{name}: the source's softraid KDF is PBKDF2; bioctl makes bcrypt_pbkdf, with its own rounds"
                ));
                "bcrypt_pbkdf, bioctl's rounds".to_string()
            }
            _ => "bcrypt_pbkdf, bioctl's rounds (the source's weren't read)".to_string(),
        };

        let copy = pass_file(name);
        let passphrase = if let Some(file) = key_file {
            out.push(Cmd::new(&[
                "mkdir",
                "-p",
                "-m",
                "700",
                &format!("{RUN_DIR}/keys"),
            ]));
            out.push(Cmd::new(&["sh", "-c", &pass_copy(file, &copy)]).why(format!(
                "bioctl -p takes a passphrase file owned by root, mode 600, its first line ending in a newline: {file}'s, copied, the newline added if it has none"
            )));
            bioctl.extend(["-p".into(), copy.clone()]);
            self.closers.push(Cmd::new(&["rm", "-f", &copy]));
            format!("the passphrase in {file}")
        } else {
            "bioctl asks for the new passphrase, twice".to_string()
        };

        bioctl.push("softraid0".into());
        out.push(Cmd::new(&bioctl).why(format!(
            "{name}: softraid CRYPTO on {node} ({chunk} on the source), {kdf}; {passphrase}"
        )));
        // open (load/open.rs): attached from its metadata, the same
        // passphrase file made the same way, never made.
        self.open_softraid(name, node, key_file.map(|file| (file, copy.as_str())));
        if key_file.is_some() {
            out.push(Cmd::new(&["rm", "-f", &copy]).why(format!(
                "{name}'s passphrase is in the volume's metadata now"
            )));
        }
    }

    /// NEW's own MBR, and the source's disklabel with its DUID.
    fn softraid_label(&mut self, new: &NewVolume<'_>, out: &mut Vec<Cmd>) {
        // autorewritten
        let (name, duid, at) = (&new.vol.name, new.duid, new.at());
        let shown = new.shown();
        let find = find_volume(at);
        let on_volume = |script: &str| Cmd::new(&["sh", "-c", &format!("{find}{script}")]);

        // Not detached at close: softraid's bioctl -d (deleteraid)
        // rewrites the volume's flags to NOAUTOASSEMBLE alone, clearing
        // BIOC_SCBOOTABLE that installboot set (OpenBSD 8.0: 0x0c ->
        // 0x04), and /boot then won't boot it (sr0 isn't the boot
        // volume: it tries hd0a:/bsd).  The volume stays attached, as
        // install.sub leaves it, and the rescue system's shutdown saves
        // its metadata as it is.
        self.closers.push(Cmd::note(format!(
            "{shown}, the softraid volume, stays attached: bioctl -d would clear the bootable flag installboot set; shut the rescue system down (or reboot) to detach it"
        )));

        if new.has_mbr {
            if !default_mbr(&new.vol.rec) {
                self.notes.push(format!(
                    "{name}: the softraid volume's own MBR isn't the one fdisk -i makes; it's made as fdisk -i makes it"
                ));
            }
            out.push(on_volume(r#"fdisk -iy "$v""#).why(format!(
                "{shown}: the new volume, bioctl softraid0's Device for <{at}>; its own MBR, as the source's"
            )));
        }

        let proto = format!("{RUN_DIR}/{}.disklabel", super::safe_run_token(name, "vol"));
        out.push(Cmd::write_file(&proto, new.disklabel.to_string()));
        let quoted = crate::load::shell_quote(&proto);
        out.push(
            on_volume(&format!(r#"disklabel -R "$v" {quoted}"#))
                .why(format!("{name}'s disklabel, on {shown}")),
        );

        // The editor's commands: i, the new DUID, w, q.
        let quoted = crate::load::shell_quote(duid);
        let set_duid = format!(r#"printf 'i\n%s\nw\nq\n' {quoted} | disklabel -E "$v" >/dev/null"#);
        out.push(on_volume(&set_duid).why(format!(
            "{name}'s disklabel UID, {duid}: its partitions are {duid}.a and so on from here"
        )));
    }

    /// For a root in a softraid volume load makes: the shell prefix that
    /// finds the volume (installboot takes the volume, and writes the boot
    /// blocks to its chunk's disk and boot area).
    pub(crate) fn softraid_of(&self, src: &str) -> Option<String> {
        let v = volumes(self.layout)
            .into_iter()
            .find(|v| v.parts.iter().any(|(part, _)| part == src))?;
        if !self.names.made.contains_key(src) {
            return None;
        }
        let node = self.names.dev(v.chunks().first()?)?;
        Some(find_volume(node.trim_start_matches("/dev/")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::load::codes::ProblemCode;
    use crate::load::commands::{Built, KeyAsk, build};
    use crate::load::target::Mapping;
    use crate::load::{Parsed, Stage, parse_args, shell_quote};
    use crate::osrel;
    use crate::other::{labelled, node_path};
    use crate::parttable::build::mbr_entry;
    use crate::probe::ufs::sample;
    use crate::sys::FakeRunner;
    use crate::testutil::{Tree, executable};
    use std::process::{Command, Output};

    // What the openbsd8-crypt guest printed (docs/design/openbsd-crypto/,
    // O1's captures).
    const BIOCTL: &str = concat!(
        "Volume      Status               Size Device  \n",
        "softraid0 0 Online        17179566080 sd1     CRYPTO\n",
        "          0 Online        17179566080 0:0.0   noencl <sd0a>\n",
    );
    /// What `bioctl -v` prints after it.
    const SERIAL: &str = "                                                     'unknown serial'\n";
    const DISKNAMES: &str = "cd0:,sd0:f036e7e3534d6f8b,sd1:739d98841b65e745,fd0:\n";
    const LABEL_SD0: &str = "# /dev/rsd0c:\ntype: SCSI\ndisk: SCSI disk\nlabel: Block Device    \nduid: f036e7e3534d6f8b\nflags:\nbytes/sector: 512\nsectors/track: 63\ntracks/cylinder: 255\nsectors/cylinder: 16065\ncylinders: 2088\ntotal sectors: 33554432\nboundstart: 64\nboundend: 33554432\n\n16 partitions:\n#                size           offset  fstype [fsize bsize   cpg]\n  a:         33554368               64    RAID                    \n  c:         33554432                0  unused                    \n";
    const LABEL_SD1: &str = "# /dev/rsd1c:\ntype: SCSI\ndisk: SCSI disk\nlabel: SR CRYPTO\nduid: 739d98841b65e745\nflags:\nbytes/sector: 512\nsectors/track: 63\ntracks/cylinder: 255\nsectors/cylinder: 16065\ncylinders: 2088\ntotal sectors: 33553840\nboundstart: 64\nboundend: 33553840\n\n16 partitions:\n#                size           offset  fstype [fsize bsize   cpg]\n  a:         29359456               64  4.2BSD   2048 16384 12960 # /\n  b:          4194304         29359520    swap                    # none\n  c:         33553840                0  unused                    \n";
    const FSTAB: &str =
        "739d98841b65e745.b none swap sw\n739d98841b65e745.a / ffs rw,wxallowed 1 1\n";
    const MOUNT: &str = "/dev/sd1a on / type ffs (local, wxallowed)\n";
    const DUMPFS: &str = "magic\t19540119 (FFS2)\ttime\tSat Nov 14 01:06:00 2026\nncg\t71\tsize\t7339864\tblocks\t7108647\nbsize\t16384\tshift\t14\tmask\t0xffffc000\nfsize\t2048\tshift\t11\tmask\t0xfffff800\nminfree\t5%\toptim\ttime\tsymlinklen 120\nbpg\t12960\tfpg\t103680\tipg\t25920\n";
    const SWAPCTL: &str = "Device      512-blocks     Used    Avail Capacity  Priority\n/dev/sd1b     4194304        0  4194304     0%    0\n";
    const DUID: &str = "739d98841b65e745";

    // ---- the guest ----------------------------------------------------

    /// One of a chunk's optional metadata: its header, and zeroes up to LEN.
    fn optional(kind: u32, len: u32) -> Vec<u8> {
        let mut o = [kind.to_le_bytes(), len.to_le_bytes()].concat();
        o.resize((len as usize).max(8), 0);
        o
    }

    /// The CRYPTO one as kdf-rounds.txt describes the guest's: the masked
    /// keys, then the KDF hint (len 140, its type, `rounds`) at byte 2152,
    /// then a salt.
    fn crypto(kind: u32, rounds: u32) -> Vec<u8> {
        // autorewritten
        let mut o = optional(1, 2480);
        let mut put = |at: usize, bytes: &[u8]| o[at..][..bytes.len()].copy_from_slice(bytes);
        put(24, &2u32.to_le_bytes());
        put(28, &3u32.to_le_bytes());
        put(104, &b"MASKEDKEY".repeat(228)[..2048]);
        put(2152, &140u32.to_le_bytes());
        put(2156, &kind.to_le_bytes());
        put(2160, &rounds.to_le_bytes());
        put(2164, &b"SALTSALTS".repeat(15)[..128]);
        o
    }

    /// A chunk's softraid metadata: of a volume of CHUNKS chunks, with these
    /// optional ones, and nothing after them.
    fn metadata_of(chunks: u32, optionals: &[Vec<u8>]) -> Vec<u8> {
        let mut m = [vec![0; 168], [0; 92].repeat(chunks as usize)].concat();
        m[..8].copy_from_slice(b"marcCRAM");
        m[8] = 6;
        m[32..36].copy_from_slice(&chunks.to_le_bytes());
        m[40] = u8::try_from(optionals.len()).unwrap();
        m[176..180].copy_from_slice(b"sd0a");
        m.extend(optionals.concat());
        m
    }

    /// The guest's: one chunk, the CRYPTO optional metadata.
    fn metadata(kind: u32, rounds: u32) -> Vec<u8> {
        let mut m = metadata_of(1, &[crypto(kind, rounds)]);
        m.resize(META_LEN, 0);
        m
    }

    /// The volume's disk: its own MBR (slot 3, OpenBSD), FS at its "a".
    fn sd1(fs: &[u8]) -> Vec<u8> {
        let mut disk = vec![0; 64 * 512];
        mbr_entry(&mut disk[..512], 3, 0x80, 0xa6, 64, 33_553_776);
        disk.extend(fs);
        disk
    }

    /// The openbsd8-crypt guest, shrunk: sd0's MBR (slot 3, OpenBSD) and the
    /// softraid metadata 16 sectors into its "a" (fstype RAID); sd1, the
    /// volume, its own MBR and UFS2 at its "a".
    fn guest() -> (Tree, FakeRunner) {
        // autorewritten
        let mut sd0 = vec![0; 80 * 512];
        mbr_entry(&mut sd0[..512], 3, 0x80, 0xa6, 64, 33_554_368);
        sd0.extend(metadata(3, 242));
        let t = Tree::new("softraid-guest");
        t.file("/dev/rsd0c", &sd0)
            .file("/dev/rsd1c", sd1(&sample::image("")))
            .file("/etc/fstab", FSTAB);
        let r = FakeRunner::default()
            .with("hostname", "obsd8-crypt\n")
            // BIOS: no efi0 (labelled::report; without dmesg it's unknown).
            .with(
                "dmesg",
                "OpenBSD 8.0 (GENERIC.MP)\nmainbus0 at root\nbios0 at mainbus0\n",
            )
            .with("sysctl -n hw.disknames", DISKNAMES)
            .with("disklabel sd0", LABEL_SD0)
            .with("disklabel sd1", LABEL_SD1)
            .with("bioctl softraid0", BIOCTL)
            .with("mount", MOUNT)
            .with("dumpfs /dev/rsd1a", DUMPFS)
            .with("swapctl -l", SWAPCTL);
        (t, r)
    }

    fn sys(t: &Tree, r: FakeRunner) -> Sys {
        Sys::new(t.root(), Box::new(r), true)
    }

    /// A system whose hw.disknames is NAMES.
    fn sys_with_disks(t: &Tree, names: &str) -> Sys {
        let r = FakeRunner::default().with("sysctl -n hw.disknames", names);
        sys(t, r)
    }

    fn dump_of((t, r): (Tree, FakeRunner)) -> Value {
        let os = osrel::parse("ID=openbsd\nVERSION_ID=\"8.0\"\nPRETTY_NAME=\"OpenBSD 8.0\"\n");
        let when = "2026-11-14T00:00:00Z";
        labelled::report(&sys(&t, r), Family::OpenBsd, Some(&os), when)
    }

    fn dump() -> Value {
        dump_of(guest())
    }

    // ---- dump ---------------------------------------------------------

    /// Each volume as (device, level, chunks, key disk).
    fn listed(text: &str) -> Vec<(String, String, String, Option<String>)> {
        parse_bioctl(text)
            .into_iter()
            .map(|v| (v.device, v.level, v.chunks.join(" "), v.key_disk))
            .collect()
    }

    #[test]
    fn bioctl_volumes() {
        // autorewritten
        let want = [Volume {
            controller: Some("softraid0".into()),
            id: Some(0),
            status: "Online".into(),
            size: Some(17_179_566_080),
            device: "sd1".into(),
            level: "CRYPTO".into(),
            chunks: vec!["sd0a".into()],
            key_disk: None,
        }];
        assert_eq!(parse_bioctl(BIOCTL), want);
        assert_eq!(parse_bioctl(&format!("{BIOCTL}{SERIAL}")), want);
        assert_eq!(parse_bioctl(""), []);
        // A key disk (its size "key disk"), and a second volume: RAID1.
        let two = concat!(
            "Volume      Status               Size Device  \n",
            "softraid0 0 Online        17179566080 sd2     CRYPTO\n",
            "          0 Online        17179566080 0:0.0   noencl <sd0a>\n",
            "          1 Online           key disk 0:1.0   noencl <sd1d>\n",
            "softraid0 1 Online        8589934592 sd3     RAID1\n",
            "          0 Online        8589934592 1:0.0   noencl <sd4a>\n",
            "          1 Online        8589934592 1:1.0   noencl <sd5a>\n",
        );
        assert_eq!(
            listed(two),
            [
                (
                    "sd2".into(),
                    "CRYPTO".into(),
                    "sd0a".into(),
                    Some("sd1d".into())
                ),
                ("sd3".into(), "RAID1".into(), "sd4a sd5a".into(), None),
            ]
        );
        assert_eq!(parse_bioctl(two)[1].id, Some(1));
    }

    /// A volume's fields are where they stand from its device, the first
    /// sdN; what isn't there or isn't a number is unknown.
    #[test]
    fn bioctl_volume_lines_short_or_odd() {
        // autorewritten
        let volume = |line: &str| {
            let [v] = parse_bioctl(line).try_into().ok()?;
            let Volume { controller, id, .. } = v;
            Some((controller, id, v.status, v.size, v.device, v.level))
        };
        let of = |controller: Option<&str>, id, status: &str, size, device: &str, level: &str| {
            let controller = controller.map(str::to_string);
            Some((
                controller,
                id,
                status.into(),
                size,
                device.into(),
                level.into(),
            ))
        };
        for (line, want) in [
            ("sd1 CRYPTO", None),
            // The first sdN is the device, and no later one makes up for it.
            ("5 sd1 0 Online 5 sd2 RAID1", None),
            ("0 Online 5 sd RAID1", None),
            ("0 Online 5 sd1a RAID1", None),
            ("Online 5 sd1", of(None, None, "Online", Some(5), "sd1", "")),
            (
                "7 Online 5 sd12 RAID0 sd3",
                of(None, Some(7), "Online", Some(5), "sd12", "RAID0"),
            ),
            (
                "x softraid0 7th Degraded 5G sd1 RAID5 50%",
                of(Some("softraid0"), None, "Degraded", None, "sd1", "RAID5"),
            ),
            (
                "softraid0 0 Online 5 sd1 <>",
                of(Some("softraid0"), Some(0), "Online", Some(5), "sd1", "<>"),
            ),
        ] {
            assert_eq!(volume(line), want, "{line}");
        }
    }

    /// A chunk is the last <...> of its line, whatever else is on it, and
    /// belongs to the volume above.
    #[test]
    fn bioctl_chunk_lines_short_or_odd() {
        // autorewritten
        let volume = "softraid0 0 Online 5 sd1 CRYPTO\n";
        for (lines, chunks, key_disk) in [
            ("<sd0a>", "sd0a", None),
            ("<sd2a> <sd0a> <> < x", "sd0a", None),
            ("softraid0 0 Online 5 sd9 <sd0a>", "sd0a", None),
            ("1 key  disk <sd3d>", "sd3d", None),
            ("key disk <sd3d>\nkey disk <sd4d>", "", Some("sd4d")),
        ] {
            let text = format!("0 Online 5 0:0.0 noencl <sd8a>\n{volume}{lines}\n");
            assert_eq!(
                listed(&text),
                [(
                    "sd1".into(),
                    "CRYPTO".into(),
                    chunks.into(),
                    key_disk.map(str::to_string)
                )],
                "{lines}"
            );
        }
    }

    fn hint(kind: u32, rounds: Option<u32>) -> KdfHint {
        KdfHint { kind, rounds }
    }

    #[test]
    fn kdf_rounds_from_the_chunk() {
        // autorewritten
        for (kind, rounds, name) in [
            (KDF_BCRYPT_PBKDF, Some(242), Some("bcrypt_pbkdf")),
            (KDF_PBKDF2, Some(242), Some("pbkdf2")),
            (KDF_KEYDISK, None, Some("keydisk")),
            (4, None, None),
        ] {
            let got = kdf_hint(&metadata(kind, 242));
            assert_eq!(got, Some(hint(kind, rounds)));
            assert_eq!(got.unwrap().name(), name);
        }
        // Another hint's length: not a passphrase's rounds.
        for len in [139, 141] {
            let mut m = metadata(3, 242);
            m[2412] = len;
            assert_eq!(kdf_hint(&m), Some(hint(3, None)), "{len}");
        }
        let mut m = metadata(3, 242);
        m[8] = 5;
        assert_eq!(kdf_hint(&m), None, "another metadata version");
        assert_eq!(kdf_hint(&m[..100]), None);
        let mut m = metadata(3, 242);
        m[7] = b'm';
        assert_eq!(kdf_hint(&m), None, "another magic");
        assert_eq!(kdf_hint(&vec![0; META_LEN]), None);
    }

    /// The hint is found behind any chunks and other optional metadata, and
    /// damage gives none, never a panic.
    #[test]
    fn kdf_hint_in_damaged_metadata() {
        // autorewritten
        let found = Some(hint(3, Some(242)));
        let crypto = crypto(3, 242);
        let behind = |others: &[Vec<u8>]| {
            let optionals = [others, &[crypto.clone()]].concat();
            kdf_hint(&metadata_of(2, &optionals))
        };
        assert_eq!(behind(&[]), found);
        assert_eq!(behind(&[optional(2, 8), optional(3, 100)]), found);
        // No more than 16 are looked at.
        assert_eq!(behind(&vec![optional(2, 8); 15]), found);
        assert_eq!(behind(&vec![optional(2, 8); 16]), None);
        // A length that doesn't cover its header, or leads off the end.
        assert_eq!(behind(&[optional(2, 7)]), None);
        let mut far = optional(2, 8);
        far[4..].fill(0xff);
        assert_eq!(behind(&[far]), None);
        // The first CRYPTO one decides, and needs room for its hint.
        assert_eq!(behind(&[optional(1, 2163)]), None);
        assert_eq!(behind(&[optional(1, 2164)]), Some(hint(0, None)));

        // Cut anywhere before the hint's rounds end, there is none.
        let whole = metadata_of(1, &[crypto.clone()]);
        let end = 168 + 92 + 2164;
        assert_eq!(kdf_hint(&whole[..end]), found);
        for cut in [0, 8, 12, 44, 167, 168, 259, 260, 267, 268, end - 1] {
            assert_eq!(kdf_hint(&whole[..cut]), None, "{cut}");
        }
        // Counts that aren't so: no optional metadata, no end of chunks.
        let mut m = whole.clone();
        m[40] = 0;
        assert_eq!(kdf_hint(&m), None);
        let mut m = whole;
        m[32..36].fill(0xff);
        assert_eq!(kdf_hint(&m), None);
    }

    /// What unlocks it is told for the encrypted levels only; a KDF or key
    /// disk that's known is told for any, one that isn't is left out.
    #[test]
    fn the_volumes_record() {
        // autorewritten
        let record = |level: &str, key_disk: Option<&str>, hint| {
            let v = Volume {
                level: level.into(),
                key_disk: key_disk.map(str::to_string),
                ..Volume::default()
            };
            volume_json(&v, hint).compact()
        };
        for (level, key_disk, hint, key, rest) in [
            ("CRYPTO", None, None, r#""passphrase""#, ""),
            (
                "RAID1C",
                None,
                Some(hint(1, Some(9))),
                r#""passphrase""#,
                r#","kdf":"pbkdf2","kdf_rounds":9"#,
            ),
            (
                "CRYPTO",
                None,
                Some(hint(2, None)),
                r#""keydisk""#,
                r#","kdf":"keydisk""#,
            ),
            (
                "CRYPTO",
                Some("sd3d"),
                Some(hint(3, Some(16))),
                r#""keydisk""#,
                r#","key_disk":"sd3d","kdf":"bcrypt_pbkdf","kdf_rounds":16"#,
            ),
            ("CRYPTO", None, Some(hint(4, None)), r#""passphrase""#, ""),
            ("RAID1", None, None, "null", ""),
            (
                "RAID1",
                Some("sd3d"),
                Some(hint(2, None)),
                "null",
                r#","key_disk":"sd3d","kdf":"keydisk""#,
            ),
        ] {
            assert_eq!(
                record(level, key_disk, hint),
                format!(
                    r#"{{"controller":null,"volume_id":null,"level":"{level}","status":"","size_bytes":null,"chunks":[],"key":{key}{rest}}}"#
                )
            );
        }
    }

    /// A volume's partition with nothing recognised on it that fstab mounts
    /// is warned of; the chunk, which has none either, isn't
    /// (load/unrecognised.rs).
    #[test]
    fn dump_warns_of_an_unrecognised_filesystem() {
        // autorewritten
        let warned = |v: &Value| -> Vec<String> {
            v.arr_at(&["warnings"])
                .iter()
                .filter_map(Value::as_str)
                .filter(|w| w.contains("nothing bko-holt recognises"))
                .map(str::to_string)
                .collect()
        };
        assert_eq!(warned(&dump()), Vec::<String>::new());
        let (t, r) = guest();
        t.file("/dev/rsd1c", sd1(&vec![0; 131_072]));
        let w = warned(&dump_of((t, r)));
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(
            w[0].starts_with("sd1a: ") && w[0].contains("fstab mounts / (ffs)"),
            "{w:?}"
        );
    }

    #[test]
    fn dump_reports_the_volume_as_a_virtual_disk() {
        // autorewritten
        let v = dump();
        // sd0 is the only disk; its "a" is the volume's chunk.
        let [disk] = v.arr_at(&["storage", "disks"]) else {
            panic!("not one disk")
        };
        assert_eq!(disk.get_str("name"), Some("sd0"));
        assert_eq!(disk.get_str("kind"), Some("disk"));
        assert_eq!(disk.get("softraid"), None);
        let a = disk.at(&["label_partitions", "0"]).unwrap();
        assert_eq!(a.get_str("name"), Some("sd0a"));
        assert_eq!(a.get_str("fstype"), Some("RAID"));
        assert_eq!(a.get_str("softraid_volume"), Some("sd1"));
        assert_eq!(a.get("content"), Some(&Value::Null));
        // sd1, the volume: a disk's shape, and what bioctl and the chunk's
        // metadata say of it.
        let vol = v.at(&["storage", "softraid_volumes", "0"]).unwrap();
        assert_eq!(vol.get_str("name"), Some("sd1"));
        assert_eq!(vol.get_str("kind"), Some("softraid"));
        assert_eq!(vol.get_str("duid"), Some(DUID));
        assert_eq!(vol.get_u64("size_bytes"), Some(33_553_840 * 512));
        assert_eq!(
            vol.get("softraid").unwrap().compact(),
            r#"{"controller":"softraid0","volume_id":0,"level":"CRYPTO","status":"Online","size_bytes":17179566080,"chunks":["sd0a"],"key":"passphrase","kdf":"bcrypt_pbkdf","kdf_rounds":242}"#
        );
        assert_eq!(vol.str_at(&["partition_table", "type"]), Some("dos"));
        assert_eq!(vol.u64_at(&["partitions", "0", "start_lba"]), Some(64));
        assert_eq!(
            vol.u64_at(&["partitions", "0", "sectors"]),
            Some(33_553_776)
        );
        assert_eq!(vol.get_str("disklabel"), Some(LABEL_SD1));
        let root = vol.at(&["label_partitions", "0"]).unwrap();
        assert_eq!(root.get_str("name"), Some("sd1a"));
        assert_eq!(root.str_at(&["content", "type"]), Some("ufs"));
        assert_eq!(root.get("mounted_at"), Some(&Value::from(vec!["/"])));
        assert_eq!(
            root.get_str("newfs"),
            Some("newfs -O 2 -b 16384 -f 2048 -i 8192 -m 5 -o time -s 29359456 DEVICE")
        );
        // fstab's DUIDs, mount's and swapctl's devices are the volume's.
        for (list, i, key, want) in [
            ("fstab", "0", "resolves_to", "sd1b"),
            ("fstab", "1", "resolves_to", "sd1a"),
            ("mounts", "0", "device", "sd1a"),
            ("swaps", "0", "device", "sd1b"),
        ] {
            assert_eq!(
                v.str_at(&["storage", list, i, key]),
                Some(want),
                "{list} {i}"
            );
        }
        // No key material, and it plans the same redacted.
        let text = v.pretty();
        assert!(
            !text.contains("SALTS") && !text.contains("MASKED"),
            "{text}"
        );
        if let Err(e) = crate::bugreport::check_plan(&text) {
            panic!("redaction: {e}");
        }
    }

    #[test]
    fn dump_without_metadata_or_softraid() {
        // autorewritten
        // Without its metadata (no chunk to read): no KDF, bioctl's default.
        let (t, r) = guest();
        t.file("/dev/rsd0c", vec![0; 512]);
        let v = dump_of((t, r));
        let sr = v
            .at(&["storage", "softraid_volumes", "0", "softraid"])
            .unwrap();
        assert_eq!(sr.get("kdf_rounds"), None);
        assert_eq!(sr.get_str("key"), Some("passphrase"));
        // A system with no softraid: no section.
        let (t, r) = guest();
        let r = r
            .with("bioctl softraid0", "")
            .with("sysctl -n hw.disknames", "sd0:f036e7e3534d6f8b");
        assert_eq!(dump_of((t, r)).at(&["storage", "softraid_volumes"]), None);
    }

    /// OpenBSD's firmware is from dmesg (efi0 at ...): without dmesg it's
    /// unknown, with a warning, never bios, and load refuses the dump.
    #[test]
    fn firmware_unknown_without_dmesg() {
        // autorewritten
        assert_eq!(dump().str_at(&["firmware", "mode"]), Some("bios"));
        let (t, r) = guest();
        let uefi = dump_of((t, r.with("dmesg", "efi0 at bios0: UEFI 2.7\n")));
        assert_eq!(uefi.str_at(&["firmware", "mode"]), Some("uefi"));
        let (t, r) = guest();
        let v = dump_of((t, r.without("dmesg")));
        assert_eq!(v.str_at(&["firmware", "mode"]), Some("unknown"));
        assert_eq!(v.str_at(&["boot", "loader", "firmware"]), Some("unknown"));
        let w = v.arr_at(&["warnings"]);
        assert!(w.contains(&Value::from("the firmware mode (UEFI or BIOS) can't be told: dmesg isn't installed; the dump says unknown, and bko-holt load refuses it")), "{w:?}");
        let problems = plan_onto(v, &[], &[("sd0", "sd0")]).problems;
        assert!(
            problems
                .iter()
                .any(|p| p.starts_with("the dump couldn't tell UEFI from BIOS")),
            "{problems:?}"
        );
    }

    // ---- DUIDs --------------------------------------------------------

    #[test]
    fn duid_nodes() {
        // autorewritten
        let t = Tree::new("softraid-duid");
        let names = "cd0:,sd0:f036e7e3534d6f8b,sd3:739d98841b65e745,sd2:";
        let s = sys_with_disks(&t, names);
        for (node, want) in [
            ("739d98841b65e745.a", Some("/dev/sd3a")),
            ("0123456789abcdef.a", None),
            // hw.disknames has them in lower case.
            ("739D98841B65E745.a", None),
            ("/dev/sd0a", None),
        ] {
            assert_eq!(duid_path(&s, node).as_deref(), want, "{node}");
        }
        assert_eq!(node_path(&s, "739d98841b65e745.b"), "/dev/sd3b");
        assert_eq!(node_path(&s, "/dev/mapper/root"), "/dev/mapper/root");
        // sysctl is asked for a DUID only, and may not answer.
        let r = FakeRunner::default();
        let calls = r.calls.clone();
        let s = sys(&t, r);
        assert_eq!(duid_path(&s, "/dev/sd0a"), None);
        assert_eq!(*calls.borrow(), [""; 0]);
        assert_eq!(duid_path(&s, "739d98841b65e745.a"), None);
        assert_eq!(*calls.borrow(), ["sysctl -n hw.disknames"]);
    }

    #[test]
    fn what_is_a_duid_node() {
        // autorewritten
        assert_eq!(duid_node("739d98841b65e745.a"), Some((DUID, "a")));
        assert_eq!(
            duid_node("0123456789ABCDEF.z"),
            Some(("0123456789ABCDEF", "z"))
        );
        for n in [
            "/dev/sd3a",
            "sd3a",
            "739d98841b65e745",
            "739d98841b65e745.",
            "739d98841b65e745.ab",
            "739d98841b65e745.a.b",
            "739d98841b65e745.1",
            "739d98841b65e745.A",
            "739d98841b65e74.a",
            "739d98841b65e7450.a",
            "739d98841b65e74g.a",
            "/dev/mapper/root",
        ] {
            assert_eq!(duid_node(n), None, "{n}");
            assert!(!is_volume_node(n), "{n}");
        }
    }

    #[test]
    fn status_finds_the_volume_by_its_duid() {
        // autorewritten
        // After assemble the volume is sd3 here, its DUID the source's.
        let made = plan(dump(), &[]).made;
        let t = Tree::new("softraid-status");
        t.file("/dev/sd3a", "").file("/dev/sd3b", "");
        let here = |names: &str| {
            let s = sys_with_disks(&t, names);
            made.iter()
                .filter(|(_, n)| s.exists(&node_path(&s, n)))
                .count()
        };
        assert!(!made.is_empty());
        assert_eq!(
            here("sd0:a1,sd2:f036e7e3534d6f8b,sd3:739d98841b65e745"),
            made.len(),
            "{made:?}"
        );
        assert_eq!(here("sd0:a1,sd2:f036e7e3534d6f8b"), 0, "{made:?}");
        // close leaves the volume attached: status's close row counts none
        // of its partitions as open, and only them (`what_is_a_duid_node`).
        assert!(made.iter().all(|(_, n)| is_volume_node(n)), "{made:?}");
    }

    /// obc3, o6c: once mount had run, status read the root as not made,
    /// as OpenBSD won't open a mounted filesystem's block device.  It reads
    /// the volume's raw one.
    #[test]
    fn status_reads_the_mounted_volume_raw() {
        // autorewritten
        use crate::load::status::kind_at;
        let made = plan(dump(), &[]).filesystems;
        let ufs: Vec<&str> = made
            .iter()
            .filter(|f| f.1 == "ufs")
            .map(|f| f.0.as_str())
            .collect();
        assert_eq!(ufs, ["739d98841b65e745.a"], "{made:?}");
        let t = Tree::new("softraid-status-raw");
        // /dev/sd3a reads as nothing, as when it's mounted.
        t.file("/dev/sd3a", "")
            .file("/dev/rsd3a", sample::image(""));
        let s = sys_with_disks(&t, "sd0:a1,sd2:f036e7e3534d6f8b,sd3:739d98841b65e745");
        assert_eq!(
            kind_at(&s, Some(Family::OpenBsd), ufs[0]).as_deref(),
            Some("ufs")
        );
        // Elsewhere the block device is the one read.
        assert_eq!(kind_at(&s, None, ufs[0]), None);
    }

    // ---- the scripts --------------------------------------------------

    /// SCRIPT run by sh, with the programs of T's /bin before the system's.
    fn run_sh(t: &Tree, script: &str) -> Output {
        let system = std::env::var("PATH").unwrap_or_default();
        let path = format!("{}:{system}", t.p("/bin").display());
        let mut sh = Command::new("sh");
        sh.args(["-c", script]).env("PATH", path).output().unwrap()
    }

    fn fake(t: &Tree, name: &str, body: &str) {
        let at = format!("/bin/{name}");
        t.file(&at, format!("#!/bin/sh\n{body}\n"));
        executable(t.p(&at));
    }

    fn text(bytes: &[u8]) -> String {
        String::from_utf8_lossy(bytes).into_owned()
    }

    /// The prefix that finds the volume, run with the guest's bioctl and two
    /// more volumes, one's chunk a name the shell needs quoted.
    #[test]
    fn find_volume_by_its_chunk() {
        // autorewritten
        let odd = "sd0a'\"; id #";
        let t = Tree::new("softraid-find");
        let more = format!(
            "softraid0 1 Online 5 sd12 RAID1\n 0 Online 5 1:0.0 noencl <sd4a>\n 1 Online 5 1:1.0 noencl <sd5a>\nsoftraid0 2 Online 5 sd7 CRYPTO\n 0 Online 5 2:0.0 noencl <{odd}>\n"
        );
        fake(
            &t,
            "bioctl",
            &format!("[ \"$1\" = softraid0 ] || exit 1\ncat <<'X'\n{BIOCTL}{SERIAL}{more}X"),
        );
        let run = |chunk: &str| run_sh(&t, &format!("{}echo \"$v\"", find_volume(chunk)));
        for (chunk, volume) in [("sd0a", "sd1"), ("sd5a", "sd12"), (odd, "sd7")] {
            let o = run(chunk);
            assert!(o.status.success(), "{o:?}");
            assert_eq!(text(&o.stdout), format!("{volume}\n"));
        }
        // sd0 isn't sd0a, and "" isn't any chunk.
        for chunk in ["sd2a", "sd0", "", "sd0a'\"; id"] {
            let o = run(chunk);
            assert_eq!(o.status.code(), Some(1), "{o:?}");
            assert_eq!(text(&o.stdout), "");
            assert_eq!(text(&o.stderr), format!("no softraid volume on {chunk}\n"));
        }
    }

    /// The prefix is in the plan's text, so in `plan_sha256`: letter by
    /// letter, in both its forms.
    #[test]
    fn find_volume_text() {
        assert_eq!(
            find_volume("sd2a"),
            r#"v=$(bioctl softraid0 2>/dev/null | awk '{ for (i = 1; i <= NF; i++) if ($i ~ /^sd[0-9]+$/) d = $i } index($0, "<sd2a>") { print d; exit }'); [ -n "$v" ] || { echo 'no softraid volume on sd2a' >&2; exit 1; }; "#
        );
        assert_eq!(
            find_volume("a b"),
            r#"v=$(bioctl softraid0 2>/dev/null | C='a b' awk '{ for (i = 1; i <= NF; i++) if ($i ~ /^sd[0-9]+$/) d = $i } index($0, "<" ENVIRON["C"] ">") { print d; exit }'); [ -n "$v" ] || { echo 'no softraid volume on a b' >&2; exit 1; }; "#
        );
    }

    /// The copy bioctl -p reads ends in exactly one newline, whether the
    /// key file had one or not, and is mode 600 (bioctl refuses 400 too),
    /// replacing what was there.
    #[test]
    fn the_passphrase_copy_ends_in_a_newline() {
        // autorewritten
        use std::fs::{Permissions, metadata, read, set_permissions};
        use std::os::unix::fs::PermissionsExt;
        let t = Tree::new("softraid-pass");
        let to = t.p("/keys/sd1.pass");
        let copy = |from: &str| {
            let from = t.p(from);
            let script = pass_copy(from.to_str().unwrap(), to.to_str().unwrap());
            run_sh(&t, &script).status.success()
        };
        for (given, want) in [
            ("s3cret pass", "s3cret pass\n"),
            ("s3cret pass\n", "s3cret pass\n"),
            ("two\nlines", "two\nlines\n"),
        ] {
            t.file("/k/pass file", given)
                .file("/keys/sd1.pass", "stale");
            set_permissions(&to, Permissions::from_mode(0o644)).unwrap();
            assert!(copy("/k/pass file"));
            assert_eq!(read(&to).unwrap(), want.as_bytes());
            assert_eq!(metadata(&to).unwrap().permissions().mode() & 0o7777, 0o600);
        }
        // No key file: the copy fails, and bioctl isn't reached.
        assert!(!copy("/k/none"));
    }

    /// close's unmount on a softraid layout: -f only when umount fails and
    /// fstat lists nothing open; a tree with a file open stops close.
    #[test]
    fn close_forces_only_a_busy_tree_with_nothing_open() {
        // autorewritten
        let t = Tree::new("softraid-umount");
        let log = t.p("/log");
        // The loop body against a fake umount (busy, or not, but for -f)
        // and fstat: whether it went on, what umount was called with, and
        // what it said.
        let run = |busy: bool, fstat: &str| {
            let _ = std::fs::remove_file(&log);
            let umount = format!(
                "echo \"umount $*\" >> {}; [ \"$1\" = -f ] && exit 0; exit {}",
                log.display(),
                i32::from(busy)
            );
            fake(&t, "umount", &umount);
            fake(&t, "fstat", fstat);
            let body = format!("echo /mnt/t | while read -r m; do {UMOUNT_BUSY}; done");
            let o = run_sh(&t, &body);
            let calls = std::fs::read_to_string(&log).unwrap_or_default();
            (o.status.success(), calls, text(&o.stderr))
        };
        // Every fstat lists files on other trees: the root, a tree under
        // $m, one whose name starts with $m's.  The rescue image's fstat -f
        // listed the root's, as if they were $m's (UMOUNT_BUSY).
        let others = "echo 'USER     CMD          PID   FD MOUNT        INUM  MODE          R/W    SZ|DV'; echo 'root     ksh        45238 text /           69803  -r-xr-xr-x      r   809840'; echo 'root     sh         81563   wd /mnt/t/boot      2  drwx------      r      512'; echo 'root     sh         81563    1 /mnt/tt     102914  -rw-r--r--     wp    10291'; echo 'root     sh         81563   11 pipe 0xffffef00a8ccbd98 state: '";
        let forced = "umount /mnt/t\numount -f /mnt/t\n";
        let once = "umount /mnt/t\n";
        assert_eq!(
            run(true, others),
            (
                true,
                forced.into(),
                "bko-holt: /mnt/t is busy with no file open on it: umount -f\n".into()
            )
        );
        assert_eq!(run(false, others), (true, once.into(), String::new()));
        for stops in [
            // A file open on $m.
            format!(
                "{others}; echo 'root     ksh           1   wd /mnt/t            2  drwxr-xr-x      r      512'"
            ),
            // A command name with a space puts MOUNT later on its line:
            // still $m's.
            format!(
                "{others}; echo 'root     my cmd        7    3 /mnt/t         4711  -rw-r--r--      r        9'"
            ),
            // No fstat to ask (it fails).
            "echo 'fstat: kvm_openfiles: no such file' >&2; exit 1".to_string(),
        ] {
            let (went_on, calls, _) = run(true, &stops);
            assert!(!went_on, "{stops}");
            assert_eq!(calls, once, "{stops}");
        }
    }

    // ---- load ---------------------------------------------------------

    /// The plan of V, its disks mapped as PAIRS say.
    fn plan_onto(v: Value, args: &[&str], pairs: &[(&str, &str)]) -> Built {
        // autorewritten
        let args: Vec<String> = ["l.json"]
            .iter()
            .chain(args)
            .map(ToString::to_string)
            .collect();
        let Ok(Parsed::Run(o)) = parse_args(&args) else {
            unreachable!()
        };
        let pairs = pairs
            .iter()
            .map(|(src, to)| ((*src).into(), (*to).into()))
            .collect();
        let mapping = Mapping {
            pairs,
            ..Mapping::default()
        };
        build(&Layout::from_json(v).unwrap(), &o, &mapping)
    }

    fn plan(v: Value, args: &[&str]) -> Built {
        plan_onto(v, args, &[("sd0", "sd2")])
    }

    /// The dump's volume, to change.
    fn volume(v: &mut Value) -> &mut Value {
        v.at_mut(&["storage", "softraid_volumes", "0"]).unwrap()
    }

    /// The dump with its volume changed.
    fn dump_with(change: impl FnOnce(&mut Value)) -> Value {
        let mut v = dump();
        change(volume(&mut v));
        v
    }

    /// Sets KEY of the volume's `softraid` record.
    fn set(vol: &mut Value, key: &str, x: impl Into<Value>) {
        vol.at_mut(&["softraid"]).unwrap().put(key, x);
    }

    fn remove(v: &mut Value, key: &str) {
        let Value::Obj(o) = v else {
            panic!("not an object")
        };
        o.retain(|(k, _)| k != key);
    }

    /// A stage's commands as a shell would take them (files to write as
    /// `cat > PATH`), each with its reason, notes left out.
    fn steps(b: &Built, s: Stage) -> Vec<(String, String)> {
        // autorewritten
        b.stage(s)
            .iter()
            .filter(|c| !c.is_note())
            .map(|c| {
                let words = || c.argv.iter().map(|a| shell_quote(a)).collect::<Vec<_>>();
                let command = match &c.write {
                    Some(p) => format!("cat > {p}"),
                    None => words().join(" "),
                };
                (command, c.why.clone().unwrap_or_default())
            })
            .collect()
    }

    fn stage(b: &Built, s: Stage) -> Vec<String> {
        steps(b, s)
            .into_iter()
            .map(|(command, _)| command)
            .collect()
    }

    /// SCRIPT for the volume on CHUNK, as the plan has it.
    fn sh_on(chunk: &str, script: &str) -> String {
        let script = format!("{}{script}", find_volume(chunk));
        format!("sh -c {}", shell_quote(&script))
    }

    fn installboot() -> String {
        sh_on(
            "sd2a",
            "installboot -v -r /mnt/bko-target \"$v\" /usr/mdec/biosboot /usr/mdec/boot",
        )
    }

    /// What assemble does once the volume is made.
    fn label_steps() -> Vec<(String, String)> {
        // autorewritten
        let proto = format!("{RUN_DIR}/sd1.disklabel");
        [
            (
                sh_on("sd2a", "fdisk -iy \"$v\""),
                "<volume of sd2a>: the new volume, bioctl softraid0's Device for <sd2a>; its own MBR, as the source's",
            ),
            (format!("cat > {proto}"), ""),
            (
                sh_on("sd2a", &format!("disklabel -R \"$v\" {proto}")),
                "sd1's disklabel, on <volume of sd2a>",
            ),
            (
                sh_on("sd2a", "printf 'i\\n%s\\nw\\nq\\n' 739d98841b65e745 | disklabel -E \"$v\" >/dev/null"),
                "sd1's disklabel UID, 739d98841b65e745: its partitions are 739d98841b65e745.a and so on from here",
            ),
        ]
        .map(|(command, why)| (command, why.to_string()))
        .to_vec()
    }

    const KEY_FILE_NOTE: &str = "softraid CRYPTO volume sd1 (on sd0a): --key-file takes sd1, 739d98841b65e745; it is <volume of sd2a> until bioctl makes it";
    const ATTACHED_NOTE: &str = "<volume of sd2a>, the softraid volume, stays attached: bioctl -d would clear the bootable flag installboot set; shut the rescue system down (or reboot) to detach it";

    #[test]
    fn crypto_root_is_made_on_its_chunk() {
        // autorewritten
        let b = plan(dump(), &[]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        // partition: sd0 as a plain disk, its "a" fstype RAID.
        let p = stage(&b, Stage::Partition);
        assert!(
            p.contains(&format!("disklabel -R sd2 {RUN_DIR}/sd0.disklabel")),
            "{p:?}"
        );
        assert!(
            p.iter()
                .any(|c| c.contains("f036e7e3534d6f8b | disklabel -E sd2")),
            "{p:?}"
        );
        // assemble: the volume on /dev/sd2a, its MBR and disklabel, its DUID.
        let bioctl = (
            "bioctl -C force -c C -l /dev/sd2a -r 242 softraid0".to_string(),
            "sd1: softraid CRYPTO on /dev/sd2a (sd0a on the source), bcrypt_pbkdf, 242 rounds as the source's; bioctl asks for the new passphrase, twice".to_string(),
        );
        assert_eq!(
            steps(&b, Stage::Assemble),
            [vec![bioctl], label_steps()].concat()
        );
        let assemble = b.stage(Stage::Assemble);
        assert_eq!(assemble[2].stdin.as_deref(), Some(LABEL_SD1));
        assert!(assemble.iter().all(|c| c.on == ["sd0"]), "{assemble:?}");
        assert!(b.notes.iter().any(|n| n == KEY_FILE_NOTE), "{:?}", b.notes);
        assert!(
            !b.notes.iter().any(|n| n.starts_with("sd1: ")),
            "{:?}",
            b.notes
        );
        assert!(b.made.contains(&("sd1a".into(), format!("{DUID}.a"))));
        // format and mount: by the DUID.
        assert_eq!(
            stage(&b, Stage::Format),
            [format!(
                "newfs -O 2 -b 16384 -f 2048 -i 8192 -m 5 -o time -s 29359456 {DUID}.a"
            )]
        );
        assert_eq!(
            stage(&b, Stage::Mount),
            [
                "mkdir -p /mnt/bko-target".to_string(),
                format!("mount -t ffs -o rw,wxallowed {DUID}.a /mnt/bko-target")
            ]
        );
        let ufs = (format!("{DUID}.a"), "ufs".to_string(), None);
        assert!(b.filesystems.contains(&ufs), "{:?}", b.filesystems);
        // boot: installboot on the volume.
        let boot = stage(&b, Stage::Boot);
        assert!(boot.contains(&installboot()), "{boot:?}");
        assert!(
            !boot.iter().any(|c| c.starts_with("installboot")),
            "{boot:?}"
        );
    }

    /// close: unmounted, and the volume left attached (bioctl -d would
    /// clear the bootable flag installboot set), with a note saying so.
    /// The unmount is `UMOUNT_BUSY` with a softraid volume only: the plain
    /// loop elsewhere (openbsd8's corpus plan) is unchanged.
    #[test]
    fn close_unmounts_and_leaves_the_volume_attached() {
        // autorewritten
        let b = plan(dump(), &[]);
        let close = stage(&b, Stage::Close);
        assert!(close[0].contains("umount"), "{close:?}");
        assert!(!close.iter().any(|c| c.contains("bioctl")), "{close:?}");
        let noted = |c: &Cmd| c.is_note() && c.why.as_deref() == Some(ATTACHED_NOTE);
        assert!(b.stage(Stage::Close).iter().any(noted));
        let forces = |b: &Built| {
            let close = b.stage(Stage::Close);
            close
                .iter()
                .any(|c| c.argv.get(2).is_some_and(|a| a.contains(UMOUNT_BUSY)))
        };
        assert!(forces(&b));
        let mut v = dump();
        remove(v.at_mut(&["storage"]).unwrap(), "softraid_volumes");
        let plain = plan(v, &[]);
        let close = stage(&plain, Stage::Close);
        assert!(
            !forces(&plain) && close[0].ends_with("do umount \"$m\" || exit; done'"),
            "{close:?}"
        );
    }

    /// Under --json bioctl's question is `key_needed` (holt-json.md); the
    /// volume is in the plan's keys, by its name and its DUID.
    #[test]
    fn json_asks_for_the_volumes_passphrase() {
        // autorewritten
        let ask = |given| KeyAsk {
            kind: "softraid",
            group: "sd1".into(),
            names: vec!["sd1".into(), DUID.into()],
            devices: vec!["sd0a".into()],
            provides: vec!["sd1".into()],
            unlock: "passphrase",
            given,
            min_bytes: 1,
            max_bytes: 1022,
        };
        let b = plan(dump(), &["--json"]);
        let problems = b.coded_problems();
        let needed = problems
            .iter()
            .find(|p| p.code == ProblemCode::KeyNeeded)
            .unwrap_or_else(|| panic!("{problems:?}"));
        assert_eq!(
            needed.text,
            "sd1: give the softraid CRYPTO volume's new passphrase with --key-file sd1=FILE"
        );
        for (field, want) in [("kind", "softraid"), ("name", "sd1"), ("group", "sd1")] {
            assert_eq!(needed.str_field(field), Some(want));
        }
        assert_eq!(b.keys, [ask(false)]);
        // The volume is planned all the same.
        assert_eq!(stage(&b, Stage::Assemble).len(), 5);
        // Without --json bioctl asks.
        let b = plan(dump(), &[]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert_eq!(b.keys, [ask(false)]);
        let b = plan(dump(), &["--json", "--key-file", "sd1=/k/0"]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert_eq!(b.keys, [ask(true)]);
    }

    #[test]
    fn key_file_names_the_volume() {
        // autorewritten
        let copy = format!("{RUN_DIR}/keys/sd1.pass");
        let made = [
            (format!("mkdir -p -m 700 {RUN_DIR}/keys"), ""),
            (
                format!("sh -c {}", shell_quote(&pass_copy("/media/k/pass", &copy))),
                "bioctl -p takes a passphrase file owned by root, mode 600, its first line ending in a newline: /media/k/pass's, copied, the newline added if it has none",
            ),
            (
                format!("bioctl -C force -c C -l /dev/sd2a -r 242 -p {copy} softraid0"),
                "sd1: softraid CRYPTO on /dev/sd2a (sd0a on the source), bcrypt_pbkdf, 242 rounds as the source's; the passphrase in /media/k/pass",
            ),
            (
                format!("rm -f {copy}"),
                "sd1's passphrase is in the volume's metadata now",
            ),
        ]
        .map(|(command, why)| (command, why.to_string()));
        for name in ["sd1", DUID] {
            let b = plan(dump(), &["--key-file", &format!("{name}=/media/k/pass")]);
            assert!(b.problems.is_empty(), "{:?}", b.problems);
            assert_eq!(
                steps(&b, Stage::Assemble),
                [made.to_vec(), label_steps()].concat()
            );
            // close undoes the last first: the copy goes after the note.
            let close = b.stage(Stage::Close);
            let note = close
                .iter()
                .position(|c| c.why.as_deref() == Some(ATTACHED_NOTE));
            let rm = close.iter().position(|c| c.argv == ["rm", "-f", &copy]);
            assert!(note.is_some() && note < rm, "{close:?}");
        }
        // Its name's file, where both are given.
        let by_duid = format!("{DUID}=/k/duid");
        let b = plan(
            dump(),
            &["--key-file", &by_duid, "--key-file", "sd1=/k/name"],
        );
        let a = stage(&b, Stage::Assemble);
        assert!(a[1].contains("cat /k/name"), "{a:?}");
    }

    /// The open stage (J14): `bioctl -c C` on the chunk, never `-C force`,
    /// only when the chunk holds softraid metadata and no volume on it is
    /// attached; with --key-file through the same mode-600 copy as
    /// assemble's, removed after.
    #[test]
    fn open_attaches_the_volume_only() {
        // autorewritten
        let script = |attach: &str| {
            format!(
                "if bioctl softraid0 2>/dev/null | grep -qF '<sd2a>'; then :; else [ \"$(dd if=/dev/rsd2a bs=512 skip=16 count=1 2>/dev/null | dd bs=8 count=1 2>/dev/null)\" = marcCRAM ] || {{ echo '/dev/sd2a: no softraid metadata on it, so there is no volume to attach; left alone' >&2; exit 1; }}; {attach}; fi"
            )
        };
        let copy = format!("{RUN_DIR}/keys/sd1.pass");
        let b = plan(dump(), &["--key-file", "sd1=/media/k/pass"]);
        let [mkdir, attach] = b.stage(Stage::Open) else {
            panic!("{:?}", b.stage(Stage::Open))
        };
        assert_eq!(
            mkdir.argv.join(" "),
            format!("mkdir -p -m 700 {RUN_DIR}/keys")
        );
        assert_eq!(
            attach.argv[2],
            script(&format!(
                "{} && bioctl -c C -l /dev/sd2a -p {copy} softraid0; s=$?; rm -f {copy}; exit $s",
                pass_copy("/media/k/pass", &copy)
            ))
        );
        // Attended: bioctl asks.
        let b = plan(dump(), &[]);
        let [attach] = b.stage(Stage::Open) else {
            panic!("{:?}", b.stage(Stage::Open))
        };
        assert_eq!(attach.argv[2], script("bioctl -c C -l /dev/sd2a softraid0"));
    }

    /// bioctl makes `bcrypt_pbkdf` only, with the source's rounds where they
    /// are known to be that KDF's, else its own.
    #[test]
    fn without_the_sources_rounds_bioctls_own() {
        // autorewritten
        let unread = "bcrypt_pbkdf, bioctl's rounds (the source's weren't read)";
        let own = "bcrypt_pbkdf, bioctl's rounds";
        for (kdf, rounds, said) in [
            (None, None, unread),
            (Some("bcrypt_pbkdf"), None, unread),
            (None, Some(242), unread),
            (Some("keydisk"), Some(242), unread),
            (Some("pbkdf2"), Some(8192), own),
            (Some("pbkdf2"), None, own),
        ] {
            let v = dump_with(|vol| {
                set(vol, "kdf", kdf);
                set(vol, "kdf_rounds", rounds);
            });
            let b = plan(v, &[]);
            assert!(b.problems.is_empty(), "{:?}", b.problems);
            let (command, why) = steps(&b, Stage::Assemble).swap_remove(0);
            assert_eq!(command, "bioctl -C force -c C -l /dev/sd2a softraid0");
            assert_eq!(
                why,
                format!(
                    "sd1: softraid CRYPTO on /dev/sd2a (sd0a on the source), {said}; bioctl asks for the new passphrase, twice"
                )
            );
            let noted = b.notes.iter().any(|n| {
                n == "sd1: the source's softraid KDF is PBKDF2; bioctl makes bcrypt_pbkdf, with its own rounds"
            });
            assert_eq!(noted, kdf == Some("pbkdf2"), "{:?}", b.notes);
        }
    }

    /// The volume's MBR is made as fdisk -i makes it, with a note where the
    /// source's was another; with no MBR on the source, none is made.
    #[test]
    fn the_volumes_own_mbr() {
        // autorewritten
        // Whether assemble runs fdisk, and whether the note is there.
        let mbr = |change: &dyn Fn(&mut Value)| {
            let b = plan(dump_with(change), &[]);
            assert!(b.problems.is_empty(), "{:?}", b.problems);
            let a = stage(&b, Stage::Assemble);
            assert!(a.len() == 4 || a[1] == sh_on("sd2a", "fdisk -iy \"$v\""));
            let noted = b.notes.iter().any(|n| {
                n == "sd1: the softraid volume's own MBR isn't the one fdisk -i makes; it's made as fdisk -i makes it"
            });
            (a.len() == 5, noted)
        };
        let part = |key: &'static str, x: Value| {
            move |vol: &mut Value| {
                let part = vol.at_mut(&["partitions", "0"]).unwrap();
                part.put(key, x.clone());
            }
        };
        let as_made = (true, false);
        let another = (true, true);
        assert_eq!(mbr(&part("type", "0xa5".into())), another);
        assert_eq!(mbr(&part("start_lba", 63u64.into())), another);
        assert_eq!(mbr(&part("sectors", 33_553_775u64.into())), another);
        assert_eq!(
            mbr(&|vol| vol.put("partitions", Value::Arr(vec![]))),
            another
        );
        assert_eq!(
            mbr(&|vol| {
                let parts = vol.at_mut(&["partitions"]).unwrap();
                let twice = [parts.arr_at(&[]), parts.arr_at(&[])].concat();
                *parts = Value::Arr(twice);
            }),
            another
        );
        // The end is told in the volume's sectors, 512 bytes at least, a
        // last part of one left out.
        assert_eq!(mbr(&|vol| vol.put("logical_sector_size", 4096u64)), another);
        assert_eq!(mbr(&|vol| vol.put("logical_sector_size", 0u64)), as_made);
        assert_eq!(mbr(&|vol| remove(vol, "logical_sector_size")), as_made);
        let odd_end = 33_553_840u64 * 512 + 511;
        assert_eq!(mbr(&|vol| vol.put("size_bytes", odd_end)), as_made);
        // No MBR: no fdisk, whatever the partitions.
        assert_eq!(
            mbr(&|vol| {
                remove(vol, "partition_table");
                remove(vol, "partitions");
            }),
            (false, false)
        );
    }

    /// The plan's problems with the volume.
    fn refusals(b: &Built) -> Vec<&str> {
        let own = |p: &&str| p.starts_with("sd1: ");
        b.problems.iter().map(String::as_str).filter(own).collect()
    }

    #[test]
    fn what_load_cannot_make_is_refused() {
        // autorewritten
        let refused = |change: &dyn Fn(&mut Value), want: &str| {
            let b = plan(dump_with(change), &[]);
            assert_eq!(refusals(&b), [want]);
            assert_eq!(stage(&b, Stage::Assemble), [""; 0]);
            assert!(b.keys.is_empty() && b.stage(Stage::Open).is_empty());
            // What's in it is still planned, by the DUID, and so is its boot.
            let f = stage(&b, Stage::Format);
            assert!(f.iter().any(|c| c.ends_with(&format!("{DUID}.a"))), "{f:?}");
            let boot = stage(&b, Stage::Boot);
            assert!(boot.contains(&installboot()), "{boot:?}");
        };
        for level in ["RAID1", "RAID1C", "CONCAT", ""] {
            refused(
                &|vol| set(vol, "level", level),
                &format!(
                    "sd1: a softraid {level} volume (on sd0a); bko-holt load makes softraid CRYPTO volumes only"
                ),
            );
        }
        refused(
            &|vol| {
                set(vol, "key", "keydisk");
                set(vol, "key_disk", "sd3d");
            },
            "sd1: a softraid CRYPTO volume a key disk (sd3d) unlocks; bko-holt load makes passphrase ones only",
        );
        // Its chunk's disk not mapped: nothing makes the volume.
        assert_eq!(
            refusals(&plan_onto(dump(), &[], &[])),
            [
                "sd1: the softraid CRYPTO volume sits on sd0a, which nothing in this layout makes (an unmapped disk?)"
            ]
        );
    }

    /// Of a volume with everything wrong, the plan tells the first thing, and
    /// the next once that is put right.
    #[test]
    fn the_first_refusal_is_told() {
        // autorewritten
        type Repair<'a> = &'a dyn Fn(&mut Value);
        let mut v = dump();
        let vol = volume(&mut v);
        set(vol, "chunks", Value::Arr(vec![]));
        set(vol, "level", "RAID1");
        set(vol, "key", "keydisk");
        remove(vol, "duid");
        remove(vol, "disklabel");
        vol.put("partition_table", Obj::new().set("type", "gpt").build());
        v.at_mut(&["os"]).unwrap().put("family", "netbsd");

        let put_right: [(&str, Repair<'_>); 9] = [
            (
                "sd1: the softraid RAID1 volume sits on chunks the dump doesn't name, which nothing in this layout makes (an unmapped disk?)",
                &|v| set(volume(v), "chunks", vec!["sd8a", "sd0a", "sd9a"]),
            ),
            (
                "sd1: the softraid RAID1 volume sits on sd8a, sd9a, which nothing in this layout makes (an unmapped disk?)",
                &|v| set(volume(v), "chunks", vec!["sd0a", "sd0a"]),
            ),
            (
                "sd1: softraid is OpenBSD's; bko-holt load makes it only on OpenBSD",
                &|v| v.at_mut(&["os"]).unwrap().put("family", "openbsd"),
            ),
            (
                "sd1: the softraid volume's disklabel has no DUID, which load names its partitions by",
                &|v| volume(v).put("duid", DUID),
            ),
            (
                "sd1: a softraid RAID1 volume (on sd0a, sd0a); bko-holt load makes softraid CRYPTO volumes only",
                &|v| set(volume(v), "level", "CRYPTO"),
            ),
            (
                "sd1: a softraid CRYPTO volume a key disk unlocks; bko-holt load makes passphrase ones only",
                &|v| set(volume(v), "key", "passphrase"),
            ),
            (
                "sd1: a softraid CRYPTO volume on 2 chunks (sd0a, sd0a); CRYPTO has one",
                &|v| set(volume(v), "chunks", vec!["sd0a"]),
            ),
            (
                "sd1: the dump has no disklabel for the softraid volume",
                &|v| volume(v).put("disklabel", LABEL_SD1),
            ),
            (
                "sd1: the softraid volume holds a gpt table; load makes the MBR fdisk -i makes",
                &|v| {
                    let dos = Obj::new().set("type", "dos").build();
                    volume(v).put("partition_table", dos);
                },
            ),
        ];
        for (want, repair) in put_right {
            let b = plan(v.clone(), &[]);
            assert_eq!(refusals(&b), [want]);
            repair(&mut v);
        }
        let b = plan(v, &[]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert_eq!(stage(&b, Stage::Assemble).len(), 5);
    }

    /// A volume whose chunk is in another one, made or refused, that comes
    /// before it: on that one's partition, by its DUID, and its disks.
    #[test]
    fn a_volume_on_another_volume() {
        // autorewritten
        // sd1 on two disks, sd0 and its twin sd7, and sd5, a copy of sd1, on
        // sd1's "b".
        let mut v = dump();
        let twin = |v: &Value, from: &str, to: &str| {
            crate::json::parse(&v.compact().replace(from, to)).unwrap()
        };
        let disks = v.at_mut(&["storage", "disks"]).unwrap();
        let sd7 = twin(disks.at(&["0"]).unwrap(), "sd0", "sd7");
        disks.as_array_mut().unwrap().push(sd7);
        let mut sd5 = twin(volume(&mut v), "sd1", "sd5");
        sd5.put("duid", "00000000000000ff");
        set(&mut sd5, "chunks", vec!["sd1b"]);
        set(volume(&mut v), "level", "RAID1");
        set(volume(&mut v), "chunks", vec!["sd0a", "sd7a", "sd0a"]);
        let volumes = v.at_mut(&["storage", "softraid_volumes"]).unwrap();
        volumes.as_array_mut().unwrap().push(sd5);

        let pairs = [("sd0", "sd2"), ("sd7", "sd8")];
        let b = plan_onto(v.clone(), &[], &pairs);
        let a = stage(&b, Stage::Assemble);
        assert_eq!(
            a[0],
            format!("bioctl -C force -c C -l {DUID}.b -r 242 softraid0")
        );
        assert_eq!(
            a[1],
            sh_on(&format!("{DUID}.b"), "fdisk -iy \"$v\""),
            "{a:?}"
        );
        assert_eq!(a.len(), 5, "{a:?}");
        let on = |b: &Built| -> Vec<Vec<String>> {
            let steps = b.stage(Stage::Assemble).iter();
            steps.map(|c| c.on.clone()).collect()
        };
        assert_eq!(on(&b), vec![["sd0", "sd7"]; 5]);
        assert!(
            b.made
                .contains(&("sd5a".into(), "00000000000000ff.a".into()))
        );

        // Both made: each one's steps in turn, and on its own disks.
        set(volume(&mut v), "level", "CRYPTO");
        set(volume(&mut v), "chunks", vec!["sd0a"]);
        let mut apart = v.clone();
        let sd5 = apart.at_mut(&["storage", "softraid_volumes", "1"]).unwrap();
        set(sd5, "chunks", vec!["sd7a"]);
        let b = plan_onto(apart, &[], &pairs);
        let a = stage(&b, Stage::Assemble);
        assert!(
            a[0].contains(" /dev/sd2a ") && a[5].contains(" /dev/sd8a "),
            "{a:?}"
        );
        assert_eq!(on(&b), [vec![["sd0"]; 5], vec![["sd7"]; 5]].concat());

        // Before the volume its chunk is in, there's no such chunk yet.
        let volumes = v.at_mut(&["storage", "softraid_volumes"]).unwrap();
        volumes.as_array_mut().unwrap().reverse();
        let b = plan_onto(v, &[], &pairs);
        let want = "sd5: the softraid CRYPTO volume sits on sd1b, which nothing in this layout makes (an unmapped disk?)";
        assert!(b.problems.iter().any(|p| p == want), "{:?}", b.problems);
    }

    /// format's leaves are every named partition with a content, whether or
    /// not load can name its volume or give it a letter.
    #[test]
    fn leaves_are_what_the_partitions_hold() {
        // autorewritten
        let v = dump_with(|vol| {
            remove(vol, "name");
            let parts = r#"[{"name": "sd1a", "content": {"type": "ufs"}}, {"name": "sd1b", "letter": "b", "content": null}, {"name": "sd1d", "letter": "d"}, {"letter": "e", "content": 1}, {"name": "sd1f", "content": 2}]"#;
            vol.put("label_partitions", crate::json::parse(parts).unwrap());
        });
        assert_eq!(
            leaves(&Layout::from_json(v).unwrap()),
            [
                ("sd1a".to_string(), Obj::new().set("type", "ufs").build()),
                ("sd1f".to_string(), Value::from(2u64)),
            ]
        );
    }
}
