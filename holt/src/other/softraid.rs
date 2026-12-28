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
    use crate::load::Stage;
    use crate::sys::FakeRunner;
    use crate::testutil::Tree;

    // What the openbsd8-crypt guest printed (docs/design/openbsd-crypto/,
    // O1's captures).
    const BIOCTL: &str = "Volume      Status               Size Device  \nsoftraid0 0 Online        17179566080 sd1     CRYPTO\n          0 Online        17179566080 0:0.0   noencl <sd0a>\n";
    const BIOCTL_V: &str = "Volume      Status               Size Device  \nsoftraid0 0 Online        17179566080 sd1     CRYPTO\n          0 Online        17179566080 0:0.0   noencl <sd0a>\n                                                     'unknown serial'\n";
    const DISKNAMES: &str = "cd0:,sd0:f036e7e3534d6f8b,sd1:739d98841b65e745,fd0:\n";
    const LABEL_SD0: &str = "# /dev/rsd0c:\ntype: SCSI\ndisk: SCSI disk\nlabel: Block Device    \nduid: f036e7e3534d6f8b\nflags:\nbytes/sector: 512\nsectors/track: 63\ntracks/cylinder: 255\nsectors/cylinder: 16065\ncylinders: 2088\ntotal sectors: 33554432\nboundstart: 64\nboundend: 33554432\n\n16 partitions:\n#                size           offset  fstype [fsize bsize   cpg]\n  a:         33554368               64    RAID                    \n  c:         33554432                0  unused                    \n";
    const LABEL_SD1: &str = "# /dev/rsd1c:\ntype: SCSI\ndisk: SCSI disk\nlabel: SR CRYPTO\nduid: 739d98841b65e745\nflags:\nbytes/sector: 512\nsectors/track: 63\ntracks/cylinder: 255\nsectors/cylinder: 16065\ncylinders: 2088\ntotal sectors: 33553840\nboundstart: 64\nboundend: 33553840\n\n16 partitions:\n#                size           offset  fstype [fsize bsize   cpg]\n  a:         29359456               64  4.2BSD   2048 16384 12960 # /\n  b:          4194304         29359520    swap                    # none\n  c:         33553840                0  unused                    \n";
    const FSTAB: &str =
        "739d98841b65e745.b none swap sw\n739d98841b65e745.a / ffs rw,wxallowed 1 1\n";
    const MOUNT: &str = "/dev/sd1a on / type ffs (local, wxallowed)\n";
    const DUID: &str = "739d98841b65e745";

    /// A chunk's softraid metadata as kdf-rounds.txt describes the guest's:
    /// one chunk, the CRYPTO optional metadata, its `bcrypt_pbkdf` hint (len
    /// 140, type 3, `rounds`) at byte 2412, then a salt.
    fn metadata(kind: u32, rounds: u32) -> Vec<u8> {
        let mut m = vec![0u8; META_LEN];
        m[0..8].copy_from_slice(b"marcCRAM");
        m[8..12].copy_from_slice(&6u32.to_le_bytes());
        m[32..36].copy_from_slice(&1u32.to_le_bytes());
        m[40..44].copy_from_slice(&1u32.to_le_bytes());
        m[168 + 8..168 + 12].copy_from_slice(b"sd0a");
        m[260..264].copy_from_slice(&1u32.to_le_bytes());
        m[264..268].copy_from_slice(&2480u32.to_le_bytes());
        m[284..288].copy_from_slice(&2u32.to_le_bytes());
        m[288..292].copy_from_slice(&3u32.to_le_bytes());
        for (i, b) in m[364..2412].iter_mut().enumerate() {
            *b = b"MASKEDKEY"[i % 9];
        }
        m[2412..2416].copy_from_slice(&140u32.to_le_bytes());
        m[2416..2420].copy_from_slice(&kind.to_le_bytes());
        m[2420..2424].copy_from_slice(&rounds.to_le_bytes());
        for (i, b) in m[2424..2552].iter_mut().enumerate() {
            *b = b"SALTSALTS"[i % 9];
        }
        m
    }

    #[test]
    fn bioctl_volumes() {
        let want = vec![Volume {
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
        assert_eq!(parse_bioctl(BIOCTL_V), want);
        assert_eq!(parse_bioctl(""), vec![]);
        // A key disk (its size "key disk"), and a second volume: RAID1.
        let t = "Volume      Status               Size Device  \nsoftraid0 0 Online        17179566080 sd2     CRYPTO\n          0 Online        17179566080 0:0.0   noencl <sd0a>\n          1 Online           key disk 0:1.0   noencl <sd1d>\nsoftraid0 1 Online        8589934592 sd3     RAID1\n          0 Online        8589934592 1:0.0   noencl <sd4a>\n          1 Online        8589934592 1:1.0   noencl <sd5a>\n";
        let v = parse_bioctl(t);
        assert_eq!(v.len(), 2);
        assert_eq!(
            (
                v[0].device.as_str(),
                v[0].chunks.clone(),
                v[0].key_disk.as_deref()
            ),
            ("sd2", vec!["sd0a".to_string()], Some("sd1d"))
        );
        assert_eq!(
            (
                v[1].device.as_str(),
                v[1].level.as_str(),
                v[1].chunks.clone(),
                v[1].id
            ),
            (
                "sd3",
                "RAID1",
                vec!["sd4a".to_string(), "sd5a".to_string()],
                Some(1)
            )
        );
    }

    #[test]
    fn kdf_rounds_from_the_chunk() {
        assert_eq!(
            kdf_hint(&metadata(3, 242)),
            Some(KdfHint {
                kind: KDF_BCRYPT_PBKDF,
                rounds: Some(242)
            })
        );
        assert_eq!(
            kdf_hint(&metadata(3, 242)).unwrap().name(),
            Some("bcrypt_pbkdf")
        );
        assert_eq!(
            kdf_hint(&metadata(2, 0)),
            Some(KdfHint {
                kind: KDF_KEYDISK,
                rounds: None
            })
        );
        let mut m = metadata(3, 242);
        m[8] = 5;
        assert_eq!(kdf_hint(&m), None, "another metadata version");
        assert_eq!(kdf_hint(&m[..100]), None);
        assert_eq!(kdf_hint(&vec![0u8; META_LEN]), None);
    }

    #[test]
    fn duid_nodes() {
        let t = Tree::new("softraid-duid");
        let s = Sys::new(
            t.root(),
            Box::new(FakeRunner::default().with(
                "sysctl -n hw.disknames",
                "cd0:,sd0:f036e7e3534d6f8b,sd3:739d98841b65e745,sd2:",
            )),
            true,
        );
        assert_eq!(
            duid_path(&s, "739d98841b65e745.a").as_deref(),
            Some("/dev/sd3a")
        );
        assert_eq!(duid_path(&s, "0123456789abcdef.a"), None);
        assert_eq!(duid_path(&s, "/dev/sd0a"), None);
        assert_eq!(
            super::super::node_path(&s, "739d98841b65e745.b"),
            "/dev/sd3b"
        );
        assert_eq!(
            super::super::node_path(&s, "/dev/mapper/root"),
            "/dev/mapper/root"
        );
    }

    /// The prefix that finds the volume, run with the guest's bioctl.
    #[test]
    fn find_volume_by_its_chunk() {
        let t = Tree::new("softraid-find");
        t.file(
            "/bin/bioctl",
            format!("#!/bin/sh\n[ \"$1\" = softraid0 ] || exit 1\ncat <<'X'\n{BIOCTL_V}X\n"),
        );
        let bin = t.p("/bin");
        crate::testutil::executable(bin.join("bioctl"));
        let path = format!(
            "{}:{}",
            bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let run = |chunk: &str| {
            std::process::Command::new("sh")
                .arg("-c")
                .arg(format!("{}echo \"$v\"", find_volume(chunk)))
                .env("PATH", &path)
                .output()
                .unwrap()
        };
        let o = run("sd0a");
        assert!(o.status.success());
        assert_eq!(String::from_utf8_lossy(&o.stdout), "sd1\n");
        let o = run("sd2a");
        assert!(!o.status.success());
        assert_eq!(
            String::from_utf8_lossy(&o.stderr),
            "no softraid volume on sd2a\n"
        );
        let bad = "sd0a'\"; id #";
        let o = run(bad);
        assert!(!o.status.success());
        assert_eq!(
            String::from_utf8_lossy(&o.stderr),
            format!("no softraid volume on {bad}\n")
        );
    }

    /// The openbsd8-crypt guest, shrunk: sd0's MBR (slot 3, OpenBSD) and the
    /// softraid metadata 16 sectors into its "a" (fstype RAID); sd1, the
    /// volume, its own MBR and UFS2 at its "a".
    fn guest() -> (Tree, FakeRunner) {
        use crate::parttable::build::mbr_entry;
        let mut sd0 = vec![0u8; 80 * 512 + META_LEN];
        mbr_entry(&mut sd0[..512], 3, 0x80, 0xa6, 64, 33_554_368);
        sd0[80 * 512..].copy_from_slice(&metadata(3, 242));
        let mut sd1 = vec![0u8; 64 * 512 + 131_072];
        mbr_entry(&mut sd1[..512], 3, 0x80, 0xa6, 64, 33_553_776);
        sd1[64 * 512..].copy_from_slice(&crate::probe::ufs::sample::image(""));
        let t = Tree::new("softraid-guest");
        t.file("/dev/rsd0c", &sd0)
            .file("/dev/rsd1c", &sd1)
            .file("/etc/fstab", FSTAB);
        let ob = "magic\t19540119 (FFS2)\ttime\tSat Nov 14 01:06:00 2026\nncg\t71\tsize\t7339864\tblocks\t7108647\nbsize\t16384\tshift\t14\tmask\t0xffffc000\nfsize\t2048\tshift\t11\tmask\t0xfffff800\nminfree\t5%\toptim\ttime\tsymlinklen 120\nbpg\t12960\tfpg\t103680\tipg\t25920\n";
        let r = FakeRunner::default()
            .with("hostname", "obsd8-crypt\n")
            // BIOS: no efi0 (labelled::report; without dmesg it's unknown).
            .with("dmesg", "OpenBSD 8.0 (GENERIC.MP)\nmainbus0 at root\nbios0 at mainbus0\n")
            .with("sysctl -n hw.disknames", DISKNAMES)
            .with("disklabel sd0", LABEL_SD0)
            .with("disklabel sd1", LABEL_SD1)
            .with("bioctl softraid0", BIOCTL)
            .with("mount", MOUNT)
            .with("dumpfs /dev/rsd1a", ob)
            .with("swapctl -l", "Device      512-blocks     Used    Avail Capacity  Priority\n/dev/sd1b     4194304        0  4194304     0%    0\n");
        (t, r)
    }

    fn dump() -> Value {
        let (t, r) = guest();
        let sys = Sys::new(t.root(), Box::new(r), true);
        let os =
            crate::osrel::parse("ID=openbsd\nVERSION_ID=\"8.0\"\nPRETTY_NAME=\"OpenBSD 8.0\"\n");
        super::super::labelled::report(&sys, Family::OpenBsd, Some(&os), "2026-11-14T00:00:00Z")
    }

    fn str_at<'a>(v: &'a Value, path: &[&str]) -> Option<&'a str> {
        v.at(path).and_then(Value::as_str)
    }

    /// A volume's partition with nothing recognised on it that fstab mounts
    /// is warned of; the chunk, which has none either, isn't
    /// (load/unrecognised.rs).
    #[test]
    fn dump_warns_of_an_unrecognised_filesystem() {
        let warned = |v: &Value| -> Vec<String> {
            v.get("warnings")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|w| w.contains("nothing bko-holt recognises"))
                .map(str::to_string)
                .collect()
        };
        assert_eq!(warned(&dump()), Vec::<String>::new());
        let (t, r) = guest();
        let mut sd1 = vec![0u8; 64 * 512 + 131_072];
        crate::parttable::build::mbr_entry(&mut sd1[..512], 3, 0x80, 0xa6, 64, 33_553_776);
        t.file("/dev/rsd1c", &sd1);
        let os = crate::osrel::parse("ID=openbsd\nVERSION_ID=\"8.0\"\n");
        let v = super::super::labelled::report(
            &Sys::new(t.root(), Box::new(r), true),
            Family::OpenBsd,
            Some(&os),
            "x",
        );
        let w = warned(&v);
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(
            w[0].starts_with("sd1a: ") && w[0].contains("fstab mounts / (ffs)"),
            "{w:?}"
        );
    }

    #[test]
    fn dump_reports_the_volume_as_a_virtual_disk() {
        let v = dump();
        // sd0 is the only disk; its "a" is the volume's chunk.
        let disks = v
            .at(&["storage", "disks"])
            .and_then(Value::as_array)
            .unwrap();
        assert_eq!(disks.len(), 1);
        assert_eq!(str_at(&disks[0], &["name"]), Some("sd0"));
        assert_eq!(str_at(&disks[0], &["kind"]), Some("disk"));
        assert_eq!(disks[0].get("softraid"), None);
        let a = disks[0].at(&["label_partitions", "0"]).unwrap();
        assert_eq!(
            (
                str_at(a, &["name"]),
                str_at(a, &["fstype"]),
                str_at(a, &["softraid_volume"])
            ),
            (Some("sd0a"), Some("RAID"), Some("sd1"))
        );
        assert_eq!(a.get("content"), Some(&Value::Null));
        // sd1, the volume: a disk's shape, and what bioctl and the chunk's
        // metadata say of it.
        let vol = v.at(&["storage", "softraid_volumes", "0"]).unwrap();
        assert_eq!(
            (
                str_at(vol, &["name"]),
                str_at(vol, &["kind"]),
                str_at(vol, &["duid"])
            ),
            (Some("sd1"), Some("softraid"), Some(DUID))
        );
        assert_eq!(
            vol.get("size_bytes").and_then(Value::as_u64),
            Some(33_553_840 * 512)
        );
        assert_eq!(
            vol.get("softraid").unwrap().compact(),
            r#"{"controller":"softraid0","volume_id":0,"level":"CRYPTO","status":"Online","size_bytes":17179566080,"chunks":["sd0a"],"key":"passphrase","kdf":"bcrypt_pbkdf","kdf_rounds":242}"#
        );
        assert_eq!(str_at(vol, &["partition_table", "type"]), Some("dos"));
        assert_eq!(
            vol.at(&["partitions", "0", "start_lba"])
                .and_then(Value::as_u64),
            Some(64)
        );
        assert_eq!(
            vol.at(&["partitions", "0", "sectors"])
                .and_then(Value::as_u64),
            Some(33_553_776)
        );
        assert_eq!(str_at(vol, &["disklabel"]), Some(LABEL_SD1));
        let root = vol.at(&["label_partitions", "0"]).unwrap();
        assert_eq!(
            (str_at(root, &["name"]), str_at(root, &["content", "type"])),
            (Some("sd1a"), Some("ufs"))
        );
        assert_eq!(root.get("mounted_at"), Some(&Value::from(vec!["/"])));
        assert_eq!(
            str_at(root, &["newfs"]),
            Some("newfs -O 2 -b 16384 -f 2048 -i 8192 -m 5 -o time -s 29359456 DEVICE")
        );
        // fstab's DUIDs, mount's and swapctl's devices are the volume's.
        assert_eq!(
            str_at(&v, &["storage", "fstab", "0", "resolves_to"]),
            Some("sd1b")
        );
        assert_eq!(
            str_at(&v, &["storage", "fstab", "1", "resolves_to"]),
            Some("sd1a")
        );
        assert_eq!(
            str_at(&v, &["storage", "mounts", "0", "device"]),
            Some("sd1a")
        );
        assert_eq!(
            str_at(&v, &["storage", "swaps", "0", "device"]),
            Some("sd1b")
        );
        // No key material, and it plans the same redacted.
        let text = v.pretty();
        assert!(
            !text.contains("SALTS") && !text.contains("MASKED"),
            "{text}"
        );
        if let Err(e) = crate::bugreport::check_plan(&text) {
            panic!("redaction: {e}");
        }
        // Without its metadata (no chunk to read): no KDF, bioctl's default.
        let (t, r) = guest();
        t.file("/dev/rsd0c", vec![0u8; 512]);
        let os = crate::osrel::parse("ID=openbsd\nVERSION_ID=\"8.0\"\n");
        let v = super::super::labelled::report(
            &Sys::new(t.root(), Box::new(r), true),
            Family::OpenBsd,
            Some(&os),
            "x",
        );
        assert_eq!(
            v.at(&["storage", "softraid_volumes", "0", "softraid", "kdf_rounds"]),
            None
        );
        assert_eq!(
            str_at(&v, &["storage", "softraid_volumes", "0", "softraid", "key"]),
            Some("passphrase")
        );
        // A system with no softraid: no section.
        let (t, r) = guest();
        let r = r
            .with("bioctl softraid0", "")
            .with("sysctl -n hw.disknames", "sd0:f036e7e3534d6f8b");
        let v = super::super::labelled::report(
            &Sys::new(t.root(), Box::new(r), true),
            Family::OpenBsd,
            Some(&os),
            "x",
        );
        assert_eq!(v.at(&["storage", "softraid_volumes"]), None);
    }

    /// OpenBSD's firmware is from dmesg (efi0 at ...): without dmesg it's
    /// unknown, with a warning, never bios, and load refuses the dump.
    #[test]
    fn firmware_unknown_without_dmesg() {
        let os = crate::osrel::parse("ID=openbsd\nVERSION_ID=\"8.0\"\n");
        let report = |r: FakeRunner| {
            let (t, _) = guest();
            super::super::labelled::report(
                &Sys::new(t.root(), Box::new(r), true),
                Family::OpenBsd,
                Some(&os),
                "x",
            )
        };
        assert_eq!(str_at(&dump(), &["firmware", "mode"]), Some("bios"));
        assert_eq!(
            str_at(
                &report(guest().1.with("dmesg", "efi0 at bios0: UEFI 2.7\n")),
                &["firmware", "mode"]
            ),
            Some("uefi")
        );
        let v = report(guest().1.without("dmesg"));
        assert_eq!(
            (
                str_at(&v, &["firmware", "mode"]),
                str_at(&v, &["boot", "loader", "firmware"])
            ),
            (Some("unknown"), Some("unknown"))
        );
        let w = v.get("warnings").and_then(Value::as_array).unwrap();
        assert!(w.contains(&Value::from("the firmware mode (UEFI or BIOS) can't be told: dmesg isn't installed; the dump says unknown, and bko-holt load refuses it")), "{w:?}");
        let l = Layout::from_json(v).unwrap();
        let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()])
        else {
            unreachable!()
        };
        let b = crate::load::commands::build(
            &l,
            &o,
            &crate::load::target::Mapping {
                pairs: vec![("sd0".into(), "sd0".into())],
                ..Default::default()
            },
        );
        assert!(
            b.problems
                .iter()
                .any(|p| p.starts_with("the dump couldn't tell UEFI from BIOS")),
            "{:?}",
            b.problems
        );
    }

    // ---- load ---------------------------------------------------------

    fn at_mut<'a>(v: &'a mut Value, path: &[&str]) -> &'a mut Value {
        let mut v = v;
        for p in path {
            v = match v {
                Value::Arr(a) => &mut a[p.parse::<usize>().unwrap()],
                Value::Obj(o) => {
                    &mut o
                        .iter_mut()
                        .find(|(k, _)| k == p)
                        .unwrap_or_else(|| panic!("no {p}"))
                        .1
                }
                _ => panic!("{p}: not a container"),
            };
        }
        v
    }

    fn put(v: &mut Value, key: &str, x: Value) {
        let Value::Obj(o) = v else {
            panic!("not an object")
        };
        match o.iter_mut().find(|(k, _)| k == key) {
            Some(slot) => slot.1 = x,
            None => o.push((key.to_string(), x)),
        }
    }

    fn plan(v: Value, args: &[&str]) -> crate::load::commands::Built {
        use crate::load::{Parsed, commands, target::Mapping};
        let l = Layout::from_json(v).unwrap();
        let mut a = vec!["l.json".to_string()];
        a.extend(args.iter().map(ToString::to_string));
        let Ok(Parsed::Run(o)) = crate::load::parse_args(&a) else {
            unreachable!()
        };
        commands::build(
            &l,
            &o,
            &Mapping {
                pairs: vec![("sd0".into(), "sd2".into())],
                ..Mapping::default()
            },
        )
    }

    /// A stage's commands as a shell would take them (files to write as
    /// `cat > PATH`), notes left out.
    fn stage(b: &crate::load::commands::Built, s: Stage) -> Vec<String> {
        b.stage(s)
            .iter()
            .filter(|c| !c.is_note())
            .map(|c| match &c.write {
                Some(p) => format!("cat > {p}"),
                None => c
                    .argv
                    .iter()
                    .map(|a| crate::load::shell_quote(a))
                    .collect::<Vec<_>>()
                    .join(" "),
            })
            .collect()
    }

    fn sh(script: &str) -> String {
        format!(
            "sh -c {}",
            crate::load::shell_quote(&format!("{}{script}", find_volume("sd2a")))
        )
    }

    #[test]
    fn crypto_root_is_made_on_its_chunk() {
        let b = plan(dump(), &[]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        // partition: sd0 as a plain disk, its "a" fstype RAID.
        let p = stage(&b, Stage::Partition);
        assert!(
            p.iter()
                .any(|c| c == &format!("disklabel -R sd2 {RUN_DIR}/sd0.disklabel")),
            "{p:?}"
        );
        assert!(
            p.iter()
                .any(|c| c.contains("f036e7e3534d6f8b | disklabel -E sd2")),
            "{p:?}"
        );
        // assemble: the volume on /dev/sd2a, its MBR and disklabel, its DUID.
        let a = stage(&b, Stage::Assemble);
        let proto = format!("{RUN_DIR}/sd1.disklabel");
        assert_eq!(
            a,
            vec![
                "bioctl -C force -c C -l /dev/sd2a -r 242 softraid0".to_string(),
                sh("fdisk -iy \"$v\""),
                format!("cat > {proto}"),
                sh(&format!("disklabel -R \"$v\" {proto}")),
                sh(&format!(
                    "printf 'i\\n%s\\nw\\nq\\n' {DUID} | disklabel -E \"$v\" >/dev/null"
                )),
            ]
        );
        assert_eq!(
            b.stage(Stage::Assemble)[2].stdin.as_deref(),
            Some(LABEL_SD1)
        );
        assert!(b.stage(Stage::Assemble)[0].why.as_deref().unwrap().ends_with("bcrypt_pbkdf, 242 rounds as the source's; bioctl asks for the new passphrase, twice"));
        assert!(b.notes.contains(&format!("softraid CRYPTO volume sd1 (on sd0a): --key-file takes sd1, {DUID}; it is <volume of sd2a> until bioctl makes it")), "{:?}", b.notes);
        assert!(b.made.contains(&("sd1a".to_string(), format!("{DUID}.a"))));
        // format and mount: by the DUID.
        assert_eq!(
            stage(&b, Stage::Format),
            vec![format!(
                "newfs -O 2 -b 16384 -f 2048 -i 8192 -m 5 -o time -s 29359456 {DUID}.a"
            )]
        );
        assert_eq!(
            stage(&b, Stage::Mount),
            vec![
                "mkdir -p /mnt/bko-target".to_string(),
                format!("mount -t ffs -o rw,wxallowed {DUID}.a /mnt/bko-target")
            ]
        );
        assert!(
            b.filesystems
                .contains(&(format!("{DUID}.a"), "ufs".to_string(), None))
        );
        // boot: installboot on the volume.
        let bt = stage(&b, Stage::Boot);
        assert!(
            bt.contains(&sh(
                "installboot -v -r /mnt/bko-target \"$v\" /usr/mdec/biosboot /usr/mdec/boot"
            )),
            "{bt:?}"
        );
        assert!(!bt.iter().any(|c| c.starts_with("installboot")), "{bt:?}");
        // close: unmounted, and the volume left attached (bioctl -d would
        // clear the bootable flag installboot set), with a note saying so.
        let c = stage(&b, Stage::Close);
        assert!(c[0].contains("umount"), "{c:?}");
        assert!(!c.iter().any(|x| x.contains("bioctl")), "{c:?}");
        assert!(
            b.stage(Stage::Close).iter().any(|x| x.is_note()
                && x.why.as_deref().is_some_and(
                    |w| w.contains("<volume of sd2a>, the softraid volume, stays attached")
                )),
            "{:?}",
            b.stage(Stage::Close)
        );
    }

    /// Under --json bioctl's question is `key_needed` (holt-json.md); the
    /// volume is in the plan's keys, by its name and its DUID.
    #[test]
    fn json_asks_for_the_volumes_passphrase() {
        use crate::load::codes::ProblemCode;
        let b = plan(dump(), &["--json"]);
        let p = b.coded_problems();
        let k = p
            .iter()
            .find(|x| x.code == ProblemCode::KeyNeeded)
            .unwrap_or_else(|| panic!("{p:?}"));
        assert_eq!(
            (k.str_field("kind"), k.str_field("name")),
            (Some("softraid"), k.str_field("group"))
        );
        assert_eq!(b.keys.len(), 1);
        let q = &b.keys[0];
        assert_eq!(
            (q.kind, q.unlock, q.given, q.names.len(), q.max_bytes),
            ("softraid", "passphrase", false, 2, 1022)
        );
        assert!(plan(dump(), &[]).problems.is_empty());
        let name = q.names[0].clone();
        let b = plan(dump(), &["--json", "--key-file", &format!("{name}=/k/0")]);
        assert!(b.problems.is_empty() && b.keys[0].given, "{:?}", b.problems);
    }

    #[test]
    fn key_file_names_the_volume() {
        for name in ["sd1", DUID] {
            let b = plan(dump(), &["--key-file", &format!("{name}=/media/k/pass")]);
            assert!(b.problems.is_empty(), "{:?}", b.problems);
            let a = stage(&b, Stage::Assemble);
            let p = format!("{RUN_DIR}/keys/sd1.pass");
            assert_eq!(a[0], format!("mkdir -p -m 700 {RUN_DIR}/keys"));
            assert_eq!(
                a[1],
                format!(
                    "sh -c {}",
                    crate::load::shell_quote(&pass_copy("/media/k/pass", &p))
                )
            );
            assert_eq!(
                a[2],
                format!("bioctl -C force -c C -l /dev/sd2a -r 242 -p {p} softraid0")
            );
            assert_eq!(a[3], format!("rm -f {p}"));
            assert!(stage(&b, Stage::Close).contains(&format!("rm -f {p}")));
        }
    }

    /// The open stage (J14): `bioctl -c C` on the chunk, never `-C force`,
    /// only when the chunk holds softraid metadata and no volume on it is
    /// attached; with --key-file through the same mode-600 copy as
    /// assemble's, removed after.
    #[test]
    fn open_attaches_the_volume_only() {
        let p = format!("{RUN_DIR}/keys/sd1.pass");
        let b = plan(dump(), &["--key-file", "sd1=/media/k/pass"]);
        let o = stage(&b, Stage::Open);
        assert_eq!(o[0], format!("mkdir -p -m 700 {RUN_DIR}/keys"));
        assert_eq!(o.len(), 2, "{o:?}");
        let script = &b.stage(Stage::Open)[1].argv[2];
        assert_eq!(
            script,
            &format!(
                "if bioctl softraid0 2>/dev/null | grep -qF '<sd2a>'; then :; else [ \"$(dd if=/dev/rsd2a bs=512 skip=16 count=1 2>/dev/null | dd bs=8 count=1 2>/dev/null)\" = marcCRAM ] || {{ echo '/dev/sd2a: no softraid metadata on it, so there is no volume to attach; left alone' >&2; exit 1; }}; {} && bioctl -c C -l /dev/sd2a -p {p} softraid0; s=$?; rm -f {p}; exit $s; fi",
                pass_copy("/media/k/pass", &p)
            )
        );
        assert!(
            !o.iter()
                .any(|x| x.contains("-C force") || x.contains("-r 242")),
            "{o:?}"
        );
        // Attended: bioctl asks.
        let o = stage(&plan(dump(), &[]), Stage::Open);
        assert_eq!(o.len(), 1, "{o:?}");
        assert!(
            o[0].contains("bioctl -c C -l /dev/sd2a softraid0; fi"),
            "{o:?}"
        );
    }

    /// close's unmount on a softraid layout: -f only when umount fails and
    /// fstat lists nothing open; a tree with a file open stops close.  The
    /// plain loop elsewhere (openbsd8's corpus plan) is unchanged.
    #[test]
    fn close_forces_only_a_busy_tree_with_nothing_open() {
        let has = |b: &crate::load::commands::Built| {
            b.stage(Stage::Close)
                .iter()
                .any(|c| c.argv.get(2).is_some_and(|a| a.contains(UMOUNT_BUSY)))
        };
        assert!(has(&plan(dump(), &[])));
        let mut v = dump();
        let Value::Obj(o) = at_mut(&mut v, &["storage"]) else {
            unreachable!()
        };
        o.retain(|(k, _)| k != "softraid_volumes");
        let plain = plan(v, &[]);
        assert!(
            !has(&plain)
                && stage(&plain, Stage::Close)[0].ends_with("do umount \"$m\" || exit; done'"),
            "{:?}",
            stage(&plain, Stage::Close)
        );
        // The loop body against a fake umount (busy, or not, but for -f)
        // and fstat (a file open on the tree, or none).
        let t = Tree::new("softraid-umount");
        let bin = t.p("/bin");
        let log = t.p("/log");
        let fake = |name: &str, body: &str| {
            t.file(&format!("/bin/{name}"), format!("#!/bin/sh\n{body}\n"));
            crate::testutil::executable(bin.join(name));
        };
        // Every fstat lists files on other trees: the root, a tree under
        // $m, one whose name starts with $m's.  The rescue image's fstat -f
        // listed the root's, as if they were $m's (UMOUNT_BUSY).
        let others = "echo 'USER     CMD          PID   FD MOUNT        INUM  MODE          R/W    SZ|DV'; echo 'root     ksh        45238 text /           69803  -r-xr-xr-x      r   809840'; echo 'root     sh         81563   wd /mnt/t/boot      2  drwx------      r      512'; echo 'root     sh         81563    1 /mnt/tt     102914  -rw-r--r--     wp    10291'; echo 'root     sh         81563   11 pipe 0xffffef00a8ccbd98 state: '";
        let fstat_open = format!(
            "{others}; echo 'root     ksh           1   wd /mnt/t            2  drwxr-xr-x      r      512'"
        );
        let fstat_spaced = format!(
            "{others}; echo 'root     my cmd        7    3 /mnt/t         4711  -rw-r--r--      r        9'"
        );
        let run_with = |busy: bool, fstat: &str| {
            let _ = std::fs::remove_file(&log);
            fake(
                "umount",
                &format!(
                    "echo \"umount $*\" >> {l}; [ \"$1\" = -f ] && exit 0; exit {}",
                    if busy { 1 } else { 0 },
                    l = log.display()
                ),
            );
            fake("fstat", fstat);
            let path = format!(
                "{}:{}",
                bin.display(),
                std::env::var("PATH").unwrap_or_default()
            );
            let st = std::process::Command::new("sh")
                .arg("-c")
                .arg(format!(
                    "echo /mnt/t | while read -r m; do {UMOUNT_BUSY}; done"
                ))
                .env("PATH", &path)
                .output()
                .unwrap();
            (
                st.status.success(),
                std::fs::read_to_string(&log).unwrap_or_default(),
                String::from_utf8_lossy(&st.stderr).to_string(),
            )
        };
        let run = |busy: bool, open: bool| run_with(busy, if open { &fstat_open } else { others });
        let (ok, calls, err) = run(true, false);
        assert!(ok, "{calls} {err}");
        assert_eq!(calls, "umount /mnt/t\numount -f /mnt/t\n");
        assert_eq!(
            err,
            "bko-holt: /mnt/t is busy with no file open on it: umount -f\n"
        );
        let (ok, calls, _) = run(true, true);
        assert!(!ok);
        assert_eq!(calls, "umount /mnt/t\n");
        let (ok, calls, err) = run(false, false);
        assert!(ok && err.is_empty());
        assert_eq!(calls, "umount /mnt/t\n");
        // A command name with a space puts MOUNT later on its line: still $m's.
        let (ok, calls, _) = run_with(true, &fstat_spaced);
        assert!(!ok);
        assert_eq!(calls, "umount /mnt/t\n");
        // No fstat to ask (it fails): close stops, nothing forced.
        let (ok, calls, _) = run_with(
            true,
            "echo 'fstat: kvm_openfiles: no such file' >&2; exit 1",
        );
        assert!(!ok);
        assert_eq!(calls, "umount /mnt/t\n");
    }

    /// The copy bioctl -p reads ends in exactly one newline, whether the
    /// key file had one or not, and is mode 600 (bioctl refuses 400 too),
    /// replacing what was there.
    #[test]
    fn the_passphrase_copy_ends_in_a_newline() {
        use std::os::unix::fs::PermissionsExt;
        let t = Tree::new("softraid-pass");
        let to = t.p("/keys/sd1.pass");
        let to = to.to_str().unwrap();
        for (given, want) in [
            (&b"s3cret pass"[..], &b"s3cret pass\n"[..]),
            (b"s3cret pass\n", b"s3cret pass\n"),
            (b"two\nlines", b"two\nlines\n"),
        ] {
            t.file("/k/pass file", given)
                .file("/keys/sd1.pass", "stale");
            std::fs::set_permissions(to, std::fs::Permissions::from_mode(0o644)).unwrap();
            let from = t.p("/k/pass file");
            let st = std::process::Command::new("sh")
                .arg("-c")
                .arg(pass_copy(from.to_str().unwrap(), to))
                .status()
                .unwrap();
            assert!(st.success());
            assert_eq!(std::fs::read(to).unwrap(), want);
            assert_eq!(
                std::fs::metadata(to).unwrap().permissions().mode() & 0o7777,
                0o600
            );
        }
        // No key file: the copy fails, and bioctl isn't reached.
        let st = std::process::Command::new("sh")
            .arg("-c")
            .arg(pass_copy(t.p("/k/none").to_str().unwrap(), to))
            .status()
            .unwrap();
        assert!(!st.success());
    }

    #[test]
    fn without_the_sources_rounds_bioctls_own() {
        let mut v = dump();
        let sr = at_mut(&mut v, &["storage", "softraid_volumes", "0", "softraid"]);
        let Value::Obj(o) = sr else { unreachable!() };
        o.retain(|(k, _)| k != "kdf" && k != "kdf_rounds");
        let b = plan(v, &[]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert_eq!(
            stage(&b, Stage::Assemble)[0],
            "bioctl -C force -c C -l /dev/sd2a softraid0"
        );
    }

    #[test]
    fn what_load_cannot_make_is_refused() {
        let refused = |change: &dyn Fn(&mut Value), want: &str| {
            let mut v = dump();
            change(at_mut(&mut v, &["storage", "softraid_volumes", "0"]));
            let b = plan(v, &[]);
            assert!(b.problems.iter().any(|p| p == want), "{:?}", b.problems);
            assert!(
                !stage(&b, Stage::Assemble)
                    .iter()
                    .any(|c| c.starts_with("bioctl")),
                "{:?}",
                stage(&b, Stage::Assemble)
            );
            // What's in it is still planned, by the DUID.
            assert!(
                stage(&b, Stage::Format)
                    .iter()
                    .any(|c| c.ends_with(&format!("{DUID}.a")))
            );
        };
        refused(
            &|v| put(at_mut(v, &["softraid"]), "level", Value::from("RAID1")),
            "sd1: a softraid RAID1 volume (on sd0a); bko-holt load makes softraid CRYPTO volumes only",
        );
        refused(
            &|v| put(at_mut(v, &["softraid"]), "level", Value::from("RAID1C")),
            "sd1: a softraid RAID1C volume (on sd0a); bko-holt load makes softraid CRYPTO volumes only",
        );
        refused(
            &|v| put(at_mut(v, &["softraid"]), "level", Value::from("CONCAT")),
            "sd1: a softraid CONCAT volume (on sd0a); bko-holt load makes softraid CRYPTO volumes only",
        );
        refused(
            &|v| {
                let sr = at_mut(v, &["softraid"]);
                put(sr, "key", Value::from("keydisk"));
                put(sr, "key_disk", Value::from("sd3d"));
            },
            "sd1: a softraid CRYPTO volume a key disk (sd3d) unlocks; bko-holt load makes passphrase ones only",
        );
        // Its chunk's disk not mapped: nothing makes the volume.
        let b = {
            use crate::load::{Parsed, commands, target::Mapping};
            let l = Layout::from_json(dump()).unwrap();
            let Ok(Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else {
                unreachable!()
            };
            commands::build(&l, &o, &Mapping::default())
        };
        assert!(b.problems.contains(&"sd1: the softraid CRYPTO volume sits on sd0a, which nothing in this layout makes (an unmapped disk?)".to_string()), "{:?}", b.problems);
        // Not OpenBSD's: softraid is refused elsewhere.
        let mut v = dump();
        put(at_mut(&mut v, &["os"]), "family", Value::from("netbsd"));
        put(at_mut(&mut v, &["os"]), "id", Value::from("netbsd"));
        put(at_mut(&mut v, &["os"]), "version_id", Value::from("11.0"));
        assert!(plan(v, &[]).problems.contains(
            &"sd1: softraid is OpenBSD's; bko-holt load makes it only on OpenBSD".to_string()
        ));
    }

    #[test]
    fn status_finds_the_volume_by_its_duid() {
        // After assemble the volume is sd3 here, its DUID the source's.
        let b = plan(dump(), &[]);
        let t = Tree::new("softraid-status");
        t.file("/dev/sd3a", "").file("/dev/sd3b", "");
        let attached = Sys::new(
            t.root(),
            Box::new(FakeRunner::default().with(
                "sysctl -n hw.disknames",
                "sd0:a1,sd2:f036e7e3534d6f8b,sd3:739d98841b65e745",
            )),
            true,
        );
        assert!(
            b.made
                .iter()
                .all(|(_, n)| attached.exists(&super::super::node_path(&attached, n))),
            "{:?}",
            b.made
        );
        let detached = Sys::new(
            t.root(),
            Box::new(
                FakeRunner::default().with("sysctl -n hw.disknames", "sd0:a1,sd2:f036e7e3534d6f8b"),
            ),
            true,
        );
        assert!(
            !b.made
                .iter()
                .any(|(_, n)| detached.exists(&super::super::node_path(&detached, n))),
            "{:?}",
            b.made
        );
        // close leaves the volume attached: status's close row counts none
        // of its partitions as open, and only them.
        assert!(
            !b.made.is_empty() && b.made.iter().all(|(_, n)| is_volume_node(n)),
            "{:?}",
            b.made
        );
        for n in [
            "/dev/sd3a",
            "sd3a",
            "739d98841b65e745",
            "739d98841b65e745.ab",
            "739d98841b65e74.a",
            "739d98841b65e745.A",
            "/dev/mapper/root",
        ] {
            assert!(!is_volume_node(n), "{n}");
        }
    }

    /// obc3, o6c: once mount had run, status read the root as not made,
    /// as OpenBSD won't open a mounted filesystem's block device.  It reads
    /// the volume's raw one.
    #[test]
    fn status_reads_the_mounted_volume_raw() {
        use crate::load::status::kind_at;
        let b = plan(dump(), &[]);
        let t = Tree::new("softraid-status-raw");
        // /dev/sd3a reads as nothing, as when it's mounted.
        t.file("/dev/sd3a", "")
            .file("/dev/rsd3a", crate::probe::ufs::sample::image(""));
        let s = Sys::new(
            t.root(),
            Box::new(FakeRunner::default().with(
                "sysctl -n hw.disknames",
                "sd0:a1,sd2:f036e7e3534d6f8b,sd3:739d98841b65e745",
            )),
            true,
        );
        let ufs: Vec<&str> = b
            .filesystems
            .iter()
            .filter(|f| f.1 == "ufs")
            .map(|f| f.0.as_str())
            .collect();
        assert_eq!(ufs, ["739d98841b65e745.a"], "{:?}", b.filesystems);
        assert_eq!(
            kind_at(&s, Some(Family::OpenBsd), ufs[0]).as_deref(),
            Some("ufs")
        );
        // Elsewhere the block device is the one read.
        assert_eq!(kind_at(&s, None, ufs[0]), None);
    }
}
