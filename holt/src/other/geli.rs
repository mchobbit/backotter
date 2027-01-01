//! FreeBSD's GELI providers (docs/design/geli.md): `dump` records how each
//! was made (probe/geli.rs reads its metadata), what's inside it when it's
//! attached, and whether a passphrase, a key file or both unlock it; `load`
//! makes it again with `geli init`, attaches it, and builds the pool or UFS
//! on its `.eli` device.  No key material is read, kept or written here:
//! the passphrase comes from --key-file or a prompt, and a key file the
//! restored system keeps is put in from the restored tree.

// A parser of on-disk bytes: here a panic is a damaged disk crashing a restore (RA3).
#![warn(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::unwrap_used
)]

use super::flags::GELI_WRITE;
use super::freebsd;
use super::{Found, RawDisk};
use crate::bytes::FileSource;
use crate::json::{Obj, Value};
use crate::load::RUN_DIR;
use crate::load::commands::{Builder, Cmd, OnMark, Undo};
use crate::load::layout::{Layout, TableKind};
use crate::mounts::FstabEntry;
use crate::probe::geli::{self as meta, Meta};
use crate::probe::{self, Content};
use crate::sys::Sys;

type Seen = [(RawDisk, Vec<Found>, Vec<(String, String)>)];

// ---- dump -------------------------------------------------------------

/// An attached provider, as `geli list` shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Attached {
    /// Its device name: vtbd0p3.eli, gpt/zfs0.eli.
    pub name: String,
    /// What it's attached on: vtbd0p3, gpt/zfs0.
    pub consumer: String,
    pub onetime: bool,
}

/// `geli list`: each geom's name, its first consumer, and whether it is
/// ONETIME.  Nothing else of it is kept.
pub fn parse_list(text: &str) -> Vec<Attached> {
    let mut out: Vec<Attached> = Vec::new();
    let mut in_consumers = false;
    for l in text.lines() {
        let t = l.trim();
        if let Some(n) = t.strip_prefix("Geom name:") {
            out.push(Attached {
                name: n.trim().to_string(),
                consumer: String::new(),
                onetime: false,
            });
            in_consumers = false;
        } else if t == "Consumers:" {
            in_consumers = true;
        } else if t == "Providers:" {
            in_consumers = false;
        } else if let Some(f) = t.strip_prefix("Flags:") {
            if let Some(a) = out.last_mut() {
                a.onetime = f.split(',').any(|x| x.trim() == "ONETIME");
            }
        } else if in_consumers {
            if let (Some(a), Some((_, n))) = (out.last_mut(), t.split_once(". Name:")) {
                if a.consumer.is_empty() {
                    a.consumer = n.trim().to_string();
                }
            }
        }
    }
    out.retain(|a| !a.name.is_empty() && !a.consumer.is_empty());
    out
}

/// `NAME="value"` lines of loader.conf or rc.conf (the last one wins), with
/// comments and blank lines left out.
pub fn parse_conf(text: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for l in text.lines() {
        let l = l.trim();
        if l.starts_with('#') {
            continue;
        }
        let Some((k, v)) = l.split_once('=') else {
            continue;
        };
        let k = k.trim();
        if k.is_empty() || !k.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') {
            continue;
        }
        let v = v.trim();
        let v = match v.strip_prefix('"') {
            Some(r) => r.split('"').next().unwrap_or(""),
            None => v.split('#').next().unwrap_or("").trim(),
        };
        out.retain(|(x, _)| x != k);
        out.push((k.to_string(), v.to_string()));
    }
    out
}

/// A provider's name as loader.conf's `geli_X_keyfileN_*` variables
/// conventionally spell it (X: gpt/zfs0 is `gpt_zfs0`), for a key file
/// with no `_type` naming its provider.  rc.d/geli's own spelling is
/// `rc_flags_var`'s.
fn var_name(dev: &str) -> String {
    dev.trim_start_matches("/dev/")
        .replace(['/', '-', '.'], "_")
}

/// The variable rc.d/geli (libexec/rc/rc.d/geli, releng/15.0) reads a
/// provider's flags from, `eval "flags=\${geli_${provider_}_flags}"`, if
/// one: `provider_` is rc.subr's `ltr PROVIDER '/-' '_'`, which splits on
/// '/' and '-' as sh does (no last empty field) and joins the fields with
/// '_', leading empty ones dropped: gpt/backup-1 is `gpt_backup_1`.  A
/// name that isn't then all letters, digits and '_' (a glabel-mangled
/// gpt/my%20disk) isn't a variable: up to a '%' or '#' the expansion is
/// the variable before it with a suffix or prefix taken off (taken as
/// that variable).  Any other character (gpt/a.b, a,b, a:b) makes most
/// of sh's expansions a "Bad substitution" (bin/sh parser.c's VSERROR,
/// expand.c's error; '+', '=' and '?' are operators instead), which ends
/// rc.d/geli's run there: FreeBSD attaches neither that provider nor any
/// after it at boot.  A deliberate simplification here: None, so
/// `geli_default_flags` apply, as if it had gone on (a system that
/// boots can't have such a provider in `geli_devices`).  Its fields
/// aren't globbed here, as sh's would be.
fn rc_flags_var(provider: &str) -> Option<String> {
    let mut fields: Vec<&str> = provider.split(['/', '-']).collect();
    if provider.ends_with(['/', '-']) {
        fields.pop();
    }
    let mut out = String::new();
    for f in fields {
        if !out.is_empty() {
            out.push('_');
        }
        out.push_str(f);
    }
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    match out.find(|c: char| !ident(c)) {
        None => Some(format!("geli_{out}_flags")),
        Some(i) if out[i..].starts_with(['%', '#']) => Some(format!("geli_{}", &out[..i])),
        Some(_) => None,
    }
}

/// The key files (-k) in FLAGS, `geli attach`'s, and whether they have -p,
/// read as its getopt does ("Cdj:k:n:pr" and v: lib/geom/eli/geom_eli.c,
/// releng/15.0): a value is the rest of its word, else the next word, and the
/// first word that is no flag, or `--`, ends them.  A file named twice stays
/// twice: geli hashes it twice, which makes another key than once.
fn attach_flags(flags: &str) -> (Vec<String>, bool) {
    let (mut files, mut no_pass) = (Vec::new(), false);
    let mut words = flags.split_whitespace();
    while let Some(letters) = words.next().and_then(|w| w.strip_prefix('-')) {
        if letters.is_empty() || letters.starts_with('-') {
            break;
        }
        let mut rest = letters.chars();
        while let Some(c) = rest.next() {
            no_pass |= c == 'p';
            if matches!(c, 'j' | 'k' | 'n') {
                let value = Some(rest.as_str()).filter(|v| !v.is_empty());
                let value = value.or_else(|| words.next());
                if c == 'k' {
                    files.extend(value.map(str::to_string));
                }
                break;
            }
        }
    }
    (files, no_pass)
}

/// The key files that unlock a provider known by any of `names`, in order:
/// loader.conf's `geli_X_keyfileN_name` (N's order, for a boot provider), then
/// rc.conf's `geli_X_flags`' -k (rc.d/geli, for one in `geli_devices`, or in
/// fstab: `Source::read`); and
/// whether rc.d/geli attaches it with -p (no passphrase).
pub fn keyfiles(
    names: &[String],
    loader: &[(String, String)],
    rc: &[(String, String)],
) -> (Vec<String>, bool) {
    let get =
        |c: &[(String, String)], k: &str| c.iter().find(|(x, _)| x == k).map(|(_, v)| v.clone());
    let vars: Vec<String> = names.iter().map(|n| var_name(n)).collect();
    let mut found: Vec<(u32, String)> = Vec::new();
    for (k, v) in loader {
        let Some(rest) = k.strip_prefix("geli_") else {
            continue;
        };
        let Some((x, n)) = rest
            .strip_suffix("_name")
            .and_then(|r| r.rsplit_once("_keyfile"))
        else {
            continue;
        };
        let Ok(n) = n.parse::<u32>() else { continue };
        // The loader loads it for the provider its _type names
        // (PROV:geli_keyfileN), else the one in the variable's name.
        let ty = get(loader, &format!("geli_{x}_keyfile{n}_type"));
        let ours = match ty.as_deref().and_then(|t| t.split_once(":geli_keyfile")) {
            Some((p, _)) => names.iter().any(|m| m == p.trim_start_matches("/dev/")),
            None => vars.contains(&x.to_string()),
        };
        if ours
            && !v.is_empty()
            && get(loader, &format!("geli_{x}_keyfile{n}_load"))
                .is_none_or(|l| l.eq_ignore_ascii_case("yes"))
        {
            found.push((n, v.clone()));
        }
    }
    found.sort();
    let mut files: Vec<String> = found.into_iter().map(|(_, f)| f).collect();
    let mut no_pass = false;
    let devices = get(rc, "geli_devices").unwrap_or_default();
    // rc.subr's geli_make_list: `${provider%.eli}`, then `${provider#/dev/}`.
    let provider = |d: &str| {
        let d = d.strip_suffix(".eli").unwrap_or(d);
        d.strip_prefix("/dev/").unwrap_or(d).to_string()
    };
    if let Some(dev) = devices
        .split_whitespace()
        .map(provider)
        .find(|d| names.iter().any(|m| m == d))
    {
        // rc.d/geli: `[ -z "${flags}" ]` takes the default.
        let flags = rc_flags_var(&dev)
            .and_then(|v| get(rc, &v))
            .filter(|f| !f.is_empty())
            .or_else(|| get(rc, "geli_default_flags"))
            .unwrap_or_default();
        let (flag_files, flag_p) = attach_flags(&flags);
        no_pass = flag_p;
        // Of the loader's and the flags', one that both name counts once.
        let new = |f: &String| !files.contains(f);
        let more: Vec<String> = flag_files.into_iter().filter(new).collect();
        files.extend(more);
    }
    (files, no_pass)
}

/// What `dump` knows of GELI on this system beyond the metadata: what's
/// attached, and the loader's and rc.d/geli's configuration.
#[derive(Debug)]
pub struct Source {
    pub attached: Vec<Attached>,
    pub loader: Vec<(String, String)>,
    pub rc: Vec<(String, String)>,
}

impl Source {
    pub fn read(sys: &Sys) -> Self {
        // As one text: `parse_conf` takes the last of a name, as they do.
        let conf = |files: Vec<String>| {
            let texts: Vec<String> = files.iter().filter_map(|f| sys.read(f)).collect();
            parse_conf(&texts.join("\n"))
        };
        let mut rc = conf(super::geom::rc_conf_files(sys));
        // sh takes single quotes too; the loader doesn't (stand/lua/config.lua).
        for (_, v) in &mut rc {
            let inside = v.strip_prefix('\'').and_then(|v| v.split_once('\''));
            if let Some((inside, _)) = inside {
                *v = inside.to_string();
            }
        }
        // rc.subr's geli_make_list: the providers fstab mounts at each start,
        // then geli_devices.  (Not the root's, which the loader opens.)
        let fstab = crate::mounts::parse_fstab(&sys.read("/etc/fstab").unwrap_or_default());
        let mut devices: Vec<String> = fstab
            .iter()
            .filter(|e| e.spec.ends_with(".eli") && e.vfstype != "swap" && e.file != "/")
            .filter(|e| e.options != "sw" && !e.options.contains("noauto"))
            .map(|e| e.spec.clone())
            .collect();
        if !devices.is_empty() {
            let set = rc.iter().position(|(k, _)| k == "geli_devices");
            devices.extend(set.map(|i| rc.remove(i).1));
            rc.push(("geli_devices".into(), devices.join(" ")));
        }
        Self {
            attached: parse_list(&sys.ask("geli", &["list"]).unwrap_or_default()),
            loader: conf(super::geom::loader_conf_files(sys)),
            rc,
        }
    }
}

/// The names a partition goes by for GELI: its own, its GPT label's and
/// GPT UUID's paths, and its GEOM label's.
fn names_of(f: &Found, glabel: Option<&str>) -> Vec<String> {
    let pj = |k: &str| {
        f.json
            .0
            .iter()
            .find(|(key, _)| key == k)
            .and_then(|(_, v)| v.as_str().map(str::to_string))
            .filter(|s| !s.is_empty())
    };
    let mut n = vec![f.name.clone()];
    n.extend(pj("partlabel").and_then(|l| freebsd::gpt_node(&l)));
    n.extend(pj("uuid").map(|u| format!("gptid/{u}")));
    n.extend(glabel.and_then(|l| freebsd::glabel_node("label/", l.as_bytes())));
    n
}

/// A provider's size: diskinfo's mediasize, else the metadata's sector size
/// below the consumer's last sector.
fn provider_size(sys: &Sys, dev: &str, part_size: u64, m: &Meta) -> u64 {
    sys.run("diskinfo", &[dev])
        .and_then(|t| t.split_whitespace().nth(2).and_then(|n| n.parse().ok()))
        .unwrap_or_else(|| {
            let ss = u64::from(m.sectorsize.max(512));
            part_size.saturating_sub(512) / ss * ss
        })
}

/// A GELI partition's `geli` record, for `dump`: its metadata, the
/// provider it's attached as and what's in it, and what unlocks it.  The
/// contents inside an attached one are given back, by the provider's name,
/// for `zfs_section`; `part_extra` gets what belongs to the partition itself
/// (/.snap of a UFS inside, as for a plain UFS).
pub fn dump_partition(
    sys: &Sys,
    f: &Found,
    glabel: Option<&str>,
    seen: &Seen,
    mounts: &[FstabEntry],
    part_extra: &mut Obj,
) -> Vec<(String, Content)> {
    let Some(c) = f.contents.first().filter(|c| c.kind == "geli") else {
        return Vec::new();
    };
    let src = Source::read(sys);
    let m = meta::from_json(&{
        let mut o = c.details.clone();
        o.put("version", c.version.clone());
        o.build()
    });
    let att = src.attached.iter().find(|a| {
        freebsd::resolve(&format!("/dev/{}", a.consumer), seen).as_deref() == Some(f.name.as_str())
    });
    let provider = att.map_or_else(|| format!("{}.eli", f.name), |a| a.name.clone());
    let mut names = names_of(f, glabel);
    let open = |n: &&String| sys.exists(&format!("/dev/{n}.eli"));
    if let Some(n) = names.iter().find(open).filter(|_| att.is_none()) {
        sys.warn(format!(
            "/dev/{n}.eli: `geli list` doesn't list it: what is in it isn't in the dump"
        ));
    }
    if let Some(a) = att {
        if !names.contains(&a.consumer) {
            names.push(a.consumer.clone());
        }
    }
    let mut inner: Vec<Content> = Vec::new();
    let mut ufs = Obj::new();
    if let (Some(_), Some(m)) = (att, &m) {
        let dev = format!("/dev/{provider}");
        let size = provider_size(sys, &dev, f.size, m);
        if sys.privileged {
            match FileSource::open_sized(&sys.p(&dev), size) {
                Ok(s) => {
                    inner = probe::probe_all(&s);
                    sys.warn_unread(&dev, &s);
                }
                Err(e) => sys.warn(format!("{dev}: {e}")),
            }
        }
        if inner.first().is_some_and(|c| c.kind == "ufs") {
            if let Some(mp) = mounts
                .iter()
                .find(|e| {
                    let on = freebsd::real_spec(sys, &e.spec);
                    on == dev
                        || (on.ends_with(".eli")
                            && freebsd::resolve(&on, seen).as_deref() == Some(f.name.as_str()))
                })
                .map(|e| e.file.clone())
            {
                if let Some(w) = freebsd::snapshots_warning(&inner[0], &mp) {
                    sys.warn(w);
                }
                part_extra.put(
                    "snap_dir",
                    sys.is_dir(&format!(
                        "{}/.snap",
                        if mp == "/" { "" } else { mp.as_str() }
                    )),
                );
            }
            if let Some(t) = sys.run("dumpfs", &["-m", &dev]) {
                ufs.put("newfs", freebsd::newfs_of(&t, &dev));
            }
            ufs.put_some("tunefs", freebsd::tunefs_of(sys, &dev));
        }
    }
    let (files, no_pass) = keyfiles(&names, &src.loader, &src.rc);
    let no_passphrase = no_pass || m.as_ref().is_some_and(|m| m.iterations == -1);
    let keyed_by = match (files.is_empty(), no_passphrase) {
        (true, false) => KeyedBy::Passphrase,
        (_, true) => KeyedBy::Keyfile,
        (false, false) => KeyedBy::Both,
    };
    let mut rec = Obj::new().set("version", m.as_ref().map(|m| m.version));
    for (k, v) in &c.details.0 {
        rec.put(k, v.clone());
    }
    rec.put("provider", provider.as_str());
    rec.put("attached", att.is_some());
    rec.put("onetime", att.is_some_and(|a| a.onetime));
    rec.put("content", probe::content_json(&inner));
    rec.put("keyed_by", keyed_by.as_str());
    // A key file with a symbolic link on its path: where it leads in the
    // source's tree (docs/design/geli-zfs-key-link.md), so load can refuse
    // one the restore can't set a key slot from before `geli init`.
    let links: Vec<Value> = files
        .iter()
        .filter_map(|k| {
            crate::keylink::of_path(sys, k)
                .map(|l| l.into_entry(Obj::new().set("key_file", k.as_str()).into()))
        })
        .collect();
    rec.put("keyfiles", files);
    if !links.is_empty() {
        rec.put("keyfile_links", links);
    }
    for (k, v) in ufs.0 {
        rec.put(&k, v);
    }
    part_extra.put("geli", rec.build());
    inner.into_iter().map(|c| (provider.clone(), c)).collect()
}

/// A mount, fstab or swap entry's JSON, marked `eli` when its device is a
/// GELI provider (/dev/X.eli: `resolve` gives X's partition).
pub fn mark(v: Value, spec: &str) -> Value {
    match v {
        Value::Obj(mut o) if spec.ends_with(".eli") => {
            o.push(("eli".into(), Value::Bool(true)));
            Value::Obj(o)
        }
        v => v,
    }
}

/// A swap's JSON: on a .eli device of a partition with no GELI metadata,
/// it's onetime swap (rc's swapon attaches it with a fresh key each boot).
pub fn mark_swap(v: Value, file: &str, seen: &Seen) -> Value {
    let v = mark(v, file);
    if !file.ends_with(".eli") {
        return v;
    }
    let part = freebsd::resolve(file, seen);
    let has_meta = seen.iter().flat_map(|(_, f, _)| f.iter()).any(|f| {
        Some(&f.name) == part.as_ref() && f.contents.first().is_some_and(|c| c.kind == "geli")
    });
    match v {
        Value::Obj(mut o) => {
            o.push(("onetime".into(), Value::Bool(!has_meta)));
            Value::Obj(o)
        }
        v => v,
    }
}

/// What unlocks a GELI provider: the dump's `keyed_by`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyedBy {
    /// A passphrase only.
    Passphrase,
    /// Key files only (loader.conf's, rc.conf's; geli init -P).
    Keyfile,
    /// Key files and a passphrase.
    Both,
    /// A `keyed_by` this holt doesn't know (a newer dump's): none of the
    /// three, so load refuses it (`geli_refusals`) rather than make it with
    /// a temporary key that boot never replaces.
    Unknown,
}

impl KeyedBy {
    /// Its word in the dump's JSON.
    fn as_str(self) -> &'static str {
        match self {
            Self::Passphrase => "passphrase",
            Self::Keyfile => "keyfile",
            Self::Both => "both",
            Self::Unknown => "unknown",
        }
    }

    /// The dump's word; a layout without one (or not a string) is keyed by
    /// a passphrase, as a dump before `keyed_by` was.
    fn of_json(v: Option<&Value>) -> Self {
        match v.and_then(Value::as_str).unwrap_or("passphrase") {
            "passphrase" => Self::Passphrase,
            "keyfile" => Self::Keyfile,
            "both" => Self::Both,
            _ => Self::Unknown,
        }
    }

    /// Whether a passphrase unlocks it (alone or with key files).
    fn has_passphrase(self) -> bool {
        matches!(self, Self::Passphrase | Self::Both)
    }
}

// ---- load -------------------------------------------------------------

/// A GELI provider of a layout, as load makes it again.
#[derive(Debug, Clone)]
struct Prov {
    /// The source partition (or whole disk) it's on.
    src: String,
    /// Its .eli name on the source: what the pool's vdev and fstab name.
    provider: String,
    rec: Value,
    meta: Option<Meta>,
    /// What --key-file NAME= takes for it.
    names: Vec<String>,
    /// Its GPT names, the provider's own first when it was attached by one,
    /// then the partition's label's (gpt/LABEL) and its partition GUID's
    /// (gptid/UUID): names the restored table keeps, so a metadata backup
    /// `geli init -B` wrote under one stays right (`geli_boot`).
    gpt_names: Vec<String>,
    disk_sector: u64,
    size: u64,
}

impl Prov {
    fn keyed_by(&self) -> KeyedBy {
        KeyedBy::of_json(self.rec.get("keyed_by"))
    }

    fn keyfiles(&self) -> Vec<String> {
        self.rec
            .get("keyfiles")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect()
    }

    /// The link the dump found on key file K's path (`keyfile_links`), if
    /// any: none in a dump made before it was recorded (2026-12-21).
    fn keyfile_link(&self, k: &str) -> Option<crate::keylink::Link> {
        self.rec
            .get("keyfile_links")?
            .as_array()?
            .iter()
            .find(|e| e.get("key_file").and_then(Value::as_str) == Some(k))
            .and_then(crate::keylink::Link::recorded)
    }

    /// Why the restore can't set key slot 0 from key file K, a path under
    /// the target (`safe_target_subpath`): it is under /dev, /proc, /sys or
    /// /run, which the restore doesn't bring back (a raw key device the
    /// rescue system would read as its own; `bko-holt key-path` refuses it
    /// too), or the dump found a link on its path that leads to nothing the
    /// restore brings back (`keylink::Link::refusal`).  None for a path
    /// that isn't under the target, which `geli_refusals` names as such.
    fn keyfile_refusal(&self, k: &str) -> Option<String> {
        if !crate::load::commands::safe_target_subpath(k) {
            return None;
        }
        if !crate::keylink::in_restored_tree(k) {
            return Some(format!(
                "{k} is under /dev, /proc, /sys or /run, which the restore doesn't bring back"
            ));
        }
        self.keyfile_link(k).and_then(|l| l.refusal(k))
    }
}

fn providers(layout: &Layout) -> Vec<Prov> {
    let mut out = Vec::new();
    for d in &layout.disks {
        let whole = (d.name.clone(), d.content.clone(), None, None, d.size_bytes);
        let gpt = d.table.as_ref().is_some_and(|t| t.kind == TableKind::Gpt);
        let parts = d.parts.iter().map(|p| {
            (
                p.name.clone(),
                p.content.clone(),
                p.label.clone(),
                p.uuid.clone().filter(|_| gpt),
                p.sectors * d.sector_size,
            )
        });
        for (name, content, label, uuid, size) in std::iter::once(whole).chain(parts) {
            if content.get("type").and_then(Value::as_str) != Some("geli") {
                continue;
            }
            let rec = layout
                .device(&name)
                .and_then(|v| v.get("geli"))
                .cloned()
                .unwrap_or_else(|| content.clone());
            let m = meta::from_json(&rec).or_else(|| meta::from_json(&content));
            let provider = rec
                .get("provider")
                .and_then(Value::as_str)
                .map_or_else(|| format!("{name}.eli"), str::to_string);
            let mut names = vec![name.clone()];
            let node = label.and_then(|l| freebsd::gpt_node(&l));
            names.extend(node.clone());
            let base = provider.trim_end_matches(".eli").to_string();
            if !names.contains(&base) {
                names.push(base.clone());
            }
            let mut gpt_names = Vec::new();
            if base.starts_with("gpt/") || base.starts_with("gptid/") {
                gpt_names.push(base);
            }
            gpt_names.extend(node);
            gpt_names.extend(uuid.filter(|u| is_guid(u)).map(|u| format!("gptid/{}", u.to_ascii_lowercase())));
            let mut seen = Vec::new();
            gpt_names.retain(|n| {
                let new = !seen.contains(n);
                seen.push(n.clone());
                new
            });
            out.push(Prov {
                src: name,
                provider,
                rec,
                meta: m,
                names,
                gpt_names,
                disk_sector: d.sector_size,
                size,
            });
        }
    }
    out
}

/// Each provider's GPT names that are its for certain (`geli_boot`'s
/// backup names): one a provider was attached by is that provider's (GEOM
/// made the node for it); any other only when no other provider of the
/// layout has it too.  GPT labels can repeat, and a disk copied whole
/// repeats its partition GUIDs: GEOM gives such a node to whichever
/// partition it tastes first, so a backup under it names neither for
/// certain, and is left as it is.
fn gpt_owned(provs: &[Prov]) -> Vec<Vec<String>> {
    let attached = |p: &Prov, n: &str| p.provider.trim_end_matches(".eli") == n;
    provs
        .iter()
        .map(|p| {
            p.gpt_names
                .iter()
                .filter(|n| {
                    if provs.iter().any(|o| attached(o, n)) {
                        attached(p, n)
                    } else {
                        provs.iter().filter(|o| o.gpt_names.contains(n)).count() == 1
                    }
                })
                .cloned()
                .collect()
        })
        .collect()
}

/// A GUID as GPT writes it, 8-4-4-4-12 hex digits: what /dev/gptid/ names.
fn is_guid(u: &str) -> bool {
    let b = u.as_bytes();
    b.len() == 36
        && b.iter().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                *c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

/// What's inside the GELI provider on `src`, for format: (its .eli name,
/// its content).
pub(crate) fn inner_leaf(layout: &Layout, src: &str) -> Option<(String, Value)> {
    let rec = layout.device(src)?.get("geli")?;
    let c = rec.get("content").filter(|c| !c.is_null())?;
    Some((
        rec.get("provider").and_then(Value::as_str)?.to_string(),
        c.clone(),
    ))
}

/// The source device an fstab entry's filesystem is on: the provider, for a
/// /dev/X.eli entry whose partition holds GELI's metadata.
pub(crate) fn fstab_src(layout: &Layout, entry: &Value, src: String) -> String {
    if entry.get("eli").and_then(Value::as_bool) != Some(true) {
        return src;
    }
    match layout
        .device(&src)
        .and_then(|v| v.at(&["geli", "provider"]))
        .and_then(Value::as_str)
    {
        Some(p) => p.to_string(),
        None => src,
    }
}

/// The file the passphrase load asks for once (D3) is kept in: mode 600, in
/// RAM, removed after its last use and at close.
fn pass_file(src: &str) -> String {
    format!("{RUN_DIR}/keys/{}.pass", super::safe_run_token(src, "prov"))
}

/// Reads a new passphrase from the terminal without echo, into `file`.
fn prompt(src: &str, file: &str) -> Cmd {
    // SRC and FILE shell-quoted, SRC's % kept from printf (a word with
    // nothing to quote stays bare, and the question as it was).
    let ask = crate::load::shell_quote(&format!(
        "GELI passphrase for the new {}: ",
        src.replace('%', "%%")
    ));
    let script = format!(
        "umask 077; mkdir -p {RUN_DIR}/keys; stty -echo </dev/tty; printf {ask} >/dev/tty; IFS= read -r p </dev/tty; s=$?; stty echo </dev/tty; printf '\\n' >/dev/tty; [ $s -eq 0 ] && [ -n \"$p\" ] && printf %s \"$p\" > {}",
        crate::load::shell_quote(file)
    );
    Cmd::new(&["sh", "-c", &script]).why(format!("GELI on {src}: asks for the new passphrase, once (not echoed; kept in {file}, mode 600, until it's used)"))
}

/// The longest GELI passphrase the restored system's boot prompt takes
/// back: the loader's geliboot and the kernel's `g_eli` prompt read into a
/// 256-byte buffer with its NUL (FreeBSD's `GELI_PW_MAXLEN` in
/// stand/libsa/geli/geliboot.h, `g_eli_taste`'s passphrase[256]; geli -J
/// itself takes 1023, checked 2026-11-24 for holt-json.md's `RT10c` Check).
const GELI_PASS_MAX: u64 = 255;

pub(crate) fn tmp_key(src: &str) -> String {
    format!("{RUN_DIR}/keys/{}.key", super::safe_run_token(src, "prov"))
}

/// The boot stage's setkey words for SRC's restored key file K (keyed by
/// KEYED): K resolved inside the restored tree T into the shell variable
/// VAR (`bko-holt key-path`, docs/design/geli-zfs-key-link.md), as the
/// restored system's loader and rc.d/geli read it (a chroot at T's root),
/// never followed in the rescue system: an absolute link, or `..` past /,
/// would key the provider with the rescuer's file.  A refusal, or a
/// `key-path` that can't run, fails the step there, before setkey and
/// before the step after it removes the temporary key, with a text saying
/// what still opens the provider and how to go on.  `key-path` runs as
/// `"${BKO_HOLT:-bko-holt}"`: exec gives a key step `BKO_HOLT`, the
/// bko-holt running the plan (on FreeBSD, the rescue image's own build).
fn setkey_key_path(t: &str, k: &str, var: &str, src: &str, keyed: KeyedBy) -> String {
    use crate::keylink::{REFUSED, REFUSED_LINK, Why, call};
    use crate::load::shell_quote as q;
    let failed = format!(
        "{src}: bko-holt key-path (BKO_HOLT, else the bko-holt on PATH) could not be run, so GELI key slot 0 was not set and nothing was changed; exit status"
    );
    format!(
        "{var}=$({}) || {{ s=$?; case $s in {REFUSED}) echo {} >&2 ;; {REFUSED_LINK}) echo {} >&2 ;; *) echo {} \"$s\" >&2 ;; esac; exit $s; }}; ",
        call(t, k, false, Why::Stderr),
        q(&setkey_refused(src, k, keyed, false)),
        q(&setkey_refused(src, k, keyed, true)),
        q(&failed),
    )
}

/// The text of a refused key file K of SRC's provider (`setkey_key_path`);
/// LINKED: refused with a symbolic link on its path (`REFUSED_LINK`).
/// Before setkey the provider holds only the temporary key: assemble made
/// it with `-P -K` that key whether keyed by key files alone or by both
/// (boot's setkey sets the passphrase too).
fn setkey_refused(src: &str, k: &str, keyed: KeyedBy, linked: bool) -> String {
    let tmp = tmp_key(src);
    let go_on = match (linked, keyed) {
        (false, KeyedBy::Both) => format!(
            "To go on, put {k} back in the restored tree as the source had it (the backup may not hold it), and run the boot stage again"
        ),
        (false, _) => format!(
            "To go on, put {k} back in the restored tree as the source had it (the backup may not hold it), and run the boot stage again; or start again from the format stage with --key-file {src}=FILE (FILE: the key the source's key file held): the provider is then made with FILE's key, no key slot is set from {k}, and it stays as restored"
        ),
        (true, KeyedBy::Both) => format!(
            "To go on, put the file the link leads to back in the restored tree as the source had it (on a filesystem the restore brings back), and run the boot stage again: --key-file gives a provider keyed by a passphrase and key files only its passphrase, so nothing else can set its key slot 0"
        ),
        (true, _) => format!(
            "To go on, if the backup lacks the file the link leads to (on a filesystem the restore brings back), put that file back in the restored tree as the source had it and run the boot stage again; or start again from the format stage with --key-file {src}=FILE (FILE: the key the source's key file held): the provider is then made with FILE's key, no key slot is set from {k}, and it stays as restored"
        ),
    };
    format!(
        "{src}: GELI key slot 0 not set: bko-holt key-path refused the restored key file {k} (above). Nothing was changed: the provider still opens only with the temporary key {tmp}, while this run has it (in RAM: after a reboot nothing opens it, and the restore starts again from the format stage). {go_on}"
    )
}

impl Builder<'_> {
    /// The key the source's slot `slot` takes here from --key-file, by any
    /// of the provider's names (NAME, or NAME:1 for slot 1).
    fn geli_key(&self, p: &Prov, slot: u32) -> Option<String> {
        p.names
            .iter()
            .find_map(|n| {
                self.opts.key_file(&if slot == 0 {
                    n.clone()
                } else {
                    format!("{n}:{slot}")
                })
            })
            .map(str::to_string)
    }

    /// Each GELI provider, after partitioning and before any pool or
    /// newfs: `geli init` as the source's, `geli attach`, its closer, and
    /// its .eli node for what goes on it.
    pub(crate) fn geli_assemble(&mut self, have: &mut Vec<String>) -> Vec<Cmd> {
        let mut out = Vec::new();
        let mut on = OnMark::at(0);
        for p in providers(self.layout) {
            on.next(&mut out, self.disks_under(&p.src));
            let Some(dev) = self.names.dev(&p.src) else {
                continue;
            };
            if !have.contains(&p.src) {
                continue;
            }
            if self.fam != Some(super::Family::FreeBsd) {
                self.problems.push(format!(
                    "{}: GELI is FreeBSD's; bko-holt load makes it only on FreeBSD",
                    p.src
                ));
                continue;
            }
            // What sits on it is planned either way: a refusal is the
            // provider's own problem.
            let eli = format!("{dev}.eli");
            self.names.made.insert(p.provider.clone(), eli.clone());
            self.under
                .insert(p.provider.clone(), self.disks_under(&p.src));
            have.push(p.provider.clone());
            let Some(m) = p.meta.clone() else {
                self.problems.push(format!(
                    "{}: GELI, but the dump's metadata for it can't be read",
                    p.src
                ));
                continue;
            };
            if !self.geli_refusals(&p, &m) {
                continue;
            }
            let mut names = p.names.join(", ");
            if m.slots().contains(&1) {
                names += &format!(
                    "; key slot 1: {}",
                    p.names
                        .iter()
                        .map(|n| format!("{n}:1"))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
            self.notes
                .push(format!("GELI on {}: --key-file takes {names}", p.src));
            self.bsd_unmounted_note(&p.src);
            let lost: Vec<String> = m
                .flag_names()
                .into_iter()
                .filter(|f| {
                    ![
                        "BOOT",
                        "AUTH",
                        "NODELETE",
                        "GELIBOOT",
                        "GELIDISPLAYPASS",
                        "AUTORESIZE",
                    ]
                    .contains(&f.as_str())
                })
                .collect();
            if !lost.is_empty() {
                self.notes.push(format!(
                    "{}: GELI flags {} aren't made by geli init",
                    p.src,
                    lost.join(", ")
                ));
            }
            // The key init and attach take: the passphrase (--key-file, or
            // asked for once), or for a provider a key file unlocks, the
            // key file named or a temporary random one, replaced by the
            // restored key file in boot.
            let keyed = p.keyed_by();
            let given = self.geli_key(&p, 0);
            // The questions it is (holt-json.md, the plan's keys): slot 0's,
            // and slot 1's where the source used it.  A provider keyed by
            // both is made with a temporary key, and boot sets the restored
            // key file with a new passphrase: one to ask for.
            let unlock = match keyed {
                KeyedBy::Passphrase | KeyedBy::Both => "passphrase",
                KeyedBy::Keyfile
                    if p.keyfiles().is_empty()
                        || p.keyfiles().iter().any(|k| p.keyfile_refusal(k).is_some()) =>
                {
                    "key_file_elsewhere"
                }
                KeyedBy::Keyfile | KeyedBy::Unknown => "temporary",
            };
            self.key_asks.push(crate::load::commands::KeyAsk {
                kind: "geli",
                group: p.names.first().cloned().unwrap_or_else(|| p.src.clone()),
                names: p.names.clone(),
                devices: vec![p.src.clone()],
                provides: vec![p.provider.clone()],
                unlock,
                given: given.is_some(),
                min_bytes: 1,
                max_bytes: GELI_PASS_MAX,
            });
            if m.slots().contains(&1) {
                let names: Vec<String> = p.names.iter().map(|n| format!("{n}:1")).collect();
                self.key_asks.push(crate::load::commands::KeyAsk {
                    kind: "geli",
                    group: names
                        .first()
                        .cloned()
                        .unwrap_or_else(|| format!("{}:1", p.src)),
                    names,
                    devices: vec![p.src.clone()],
                    provides: vec![p.provider.clone()],
                    unlock: "passphrase",
                    given: self.geli_key(&p, 1).is_some(),
                    min_bytes: 1,
                    max_bytes: GELI_PASS_MAX,
                });
            }
            // Under --json nothing prompts (holt-json.md): no /dev/tty
            // question is built, and the passphrase nobody gave is a problem.
            if self.opts.json && keyed.has_passphrase() && given.is_none() {
                let name = p.names.first().cloned().unwrap_or_else(|| p.src.clone());
                self.coded(
                    crate::load::codes::Problem::new(
                        crate::load::codes::ProblemCode::KeyNeeded,
                        format!(
                            "{}: give its new GELI passphrase with --key-file {name}=FILE",
                            p.src
                        ),
                    )
                    .with("name", name.as_str())
                    .with("group", name.as_str())
                    .with("kind", "geli"),
                );
            }
            let (init_key, attach_key, pass_made): (Vec<String>, Vec<String>, Option<String>) =
                match (keyed, &given) {
                    (KeyedBy::Passphrase, Some(f)) => (
                        vec!["-J".into(), f.clone()],
                        vec!["-j".into(), f.clone()],
                        None,
                    ),
                    (KeyedBy::Passphrase, None) if self.opts.json => {
                        let f = pass_file(&p.src);
                        (vec!["-J".into(), f.clone()], vec!["-j".into(), f], None)
                    }
                    (KeyedBy::Passphrase, None) => {
                        let f = pass_file(&p.src);
                        out.push(prompt(&p.src, &f));
                        self.closers.push(Cmd::new(&["rm", "-f", &f]));
                        (
                            vec!["-J".into(), f.clone()],
                            vec!["-j".into(), f.clone()],
                            Some(f),
                        )
                    }
                    (KeyedBy::Keyfile, Some(f)) => (
                        vec!["-P".into(), "-K".into(), f.clone()],
                        vec!["-p".into(), "-k".into(), f.clone()],
                        None,
                    ),
                    _ => {
                        let k = tmp_key(&p.src);
                        out.push(Cmd::new(&[
                            "mkdir",
                            "-p",
                            "-m",
                            "700",
                            &format!("{RUN_DIR}/keys"),
                        ]));
                        out.push(Cmd::new(&["dd", "if=/dev/urandom", &format!("of={k}"), "bs=64", "count=1", "status=none"]).why(format!(
                        "GELI on {} unlocks with {} on the restored system; until that's restored, a temporary key",
                        p.src,
                        if p.keyfiles().is_empty() { "a key file".to_string() } else { p.keyfiles().join(", ") }
                    )));
                        self.closers.push(Cmd::new(&["rm", "-f", &k]));
                        (
                            vec!["-P".into(), "-K".into(), k.clone()],
                            vec!["-p".into(), "-k".into(), k],
                            None,
                        )
                    }
                };
            let mut a: Vec<String> = vec!["geli".into(), "init".into()];
            for (bit, flag) in [
                (meta::FLAG_BOOT, "-b"),
                (meta::FLAG_GELIBOOT, "-g"),
                (meta::FLAG_GELIDISPLAYPASS, "-d"),
                (meta::FLAG_NODELETE, "-T"),
            ] {
                if m.flags & bit != 0 {
                    a.push(flag.into());
                }
            }
            if m.flags & meta::FLAG_AUTORESIZE == 0 {
                a.push("-R".into());
            }
            if m.auth() {
                a.extend([
                    "-a".into(),
                    m.aalgo
                        .and_then(meta::aalgo_name)
                        .unwrap_or("?")
                        .to_string(),
                ]);
            }
            a.extend([
                "-e".into(),
                meta::ealgo_name(m.ealgo).unwrap_or("?").to_string(),
                "-l".into(),
                m.keylen.to_string(),
                "-s".into(),
                m.sectorsize.to_string(),
            ]);
            // The source's PKCS#5v2 cost (D2), where a passphrase is set now.
            if init_key[0] == "-J" && m.iterations >= 0 {
                a.extend(["-i".into(), m.iterations.to_string()]);
            }
            a.extend(["-V".into(), m.version.to_string()]);
            a.extend(init_key);
            // No metadata backup in the rescue system: boot writes the
            // restored system's (D5).
            a.extend(["-B".into(), "none".into(), dev.clone()]);
            let why = format!(
                "GELI on {dev} ({}): {} {}-bit, {}-byte sectors, version {}, as the source's",
                p.src,
                meta::ealgo_name(m.ealgo).unwrap_or("?"),
                m.keylen,
                m.sectorsize,
                m.version
            );
            out.push(Cmd {
                argv: a,
                why: Some(why),
                ..Cmd::default()
            });
            // open (load/open.rs): attached with the same key, or asked
            // for on the terminal where assemble asked for a new one.
            let open_key = if pass_made.is_some() {
                Vec::new()
            } else {
                attach_key.clone()
            };
            let mut at: Vec<String> = vec!["geli".into(), "attach".into()];
            at.extend(attach_key);
            at.push(dev.clone());
            out.push(Cmd {
                argv: at,
                ..Cmd::default()
            });
            let detach = Cmd::new(&["geli", "detach", &eli]);
            self.undo.push(Undo {
                nodes: vec![eli.clone()],
                close: detach,
                wipe: Vec::new(),
            });
            // (Not attached: close run again, or after a restart.)
            self.closers.push(crate::load::commands::unless_gone(
                &["test", "-c", &eli],
                &format!("{eli}: not attached, nothing to detach"),
                &["geli", "detach", &eli],
            ));
            self.open_geli(&p.src, &dev, &eli, &open_key);
            if m.auth() {
                let ss = m.sectorsize.max(512);
                let mins = p.size / (100 << 20) / 60;
                let qe = crate::load::shell_quote(&eli);
                let script = format!(
                    "n=$(diskinfo {qe} | cut -f3); m=$((n / 1048576)); dd if=/dev/zero of={qe} bs=1m count=$m status=none && r=$(((n - m * 1048576) / {ss})) && {{ [ $r -eq 0 ] || dd if=/dev/zero of={qe} bs={ss} seek=$((m * 1048576 / {ss})) count=$r status=none; }}"
                );
                out.push(Cmd::new(&["sh", "-c", &script]).why(format!(
                    "{eli} is authenticated ({}): every sector's checksum is written once, all {} of it (about {} at 100 MB/s)",
                    m.aalgo.and_then(meta::aalgo_name).unwrap_or("?"),
                    crate::report::human(p.size),
                    if mins == 0 { "a minute".to_string() } else { format!("{mins} min") }
                )));
            }
            // Slot 1 (D4), when the source used it: with the passphrase
            // given for it.  A provider with both, after boot's slot 0.
            if keyed != KeyedBy::Both {
                out.extend(self.geli_slot1(&p, &m, &dev));
            }
            if let Some(f) = pass_made {
                out.push(
                    Cmd::new(&["rm", "-f", &f])
                        .why(format!("{}'s passphrase is in GELI's metadata now", p.src)),
                );
            }
        }
        on.done(&mut out);
        out
    }

    /// Key slot 1 as the source had it, and slot 0 removed where the source
    /// had only slot 1.
    fn geli_slot1(&mut self, p: &Prov, m: &Meta, dev: &str) -> Vec<Cmd> {
        let mut out = Vec::new();
        if !m.slots().contains(&1) {
            return out;
        }
        if let Some(f) = self.geli_key(p, 1) {
            out.push(
                Cmd::new(&["geli", "setkey", "-n", "1", "-J", &f, dev]).why(format!(
                    "{}: key slot 1, as the source's, with the passphrase in {f}",
                    p.src
                )),
            );
        }
        if !m.slots().contains(&0) {
            out.push(
                Cmd::new(&["geli", "delkey", "-n", "0", dev])
                    .why(format!("{}: the source had key slot 1 only", p.src)),
            );
        }
        out
    }

    /// What load refuses for a provider (in the plan, before any write).
    fn geli_refusals(&mut self, p: &Prov, m: &Meta) -> bool {
        let before = self.problems.len();
        let src = &p.src;
        if m.version > meta::VERSION_MAX {
            self.problems.push(format!(
                "{src}: GELI metadata version {}; this rescue system's geli makes {} and older",
                m.version,
                meta::VERSION_MAX
            ));
        } else {
            if !meta::EALGOS_MADE.contains(&m.ealgo) {
                self.problems.push(format!(
                    "{src}: GELI encryption {} ({}) isn't one this rescue system's geli makes",
                    meta::ealgo_name(m.ealgo).unwrap_or("unknown"),
                    m.ealgo
                ));
            }
            if m.auth() && !m.aalgo.is_some_and(|a| meta::AALGOS_MADE.contains(&a)) {
                let a = m.aalgo.unwrap_or(0);
                self.problems.push(format!(
                    "{src}: GELI authentication {} ({a}) isn't one this rescue system's geli makes",
                    meta::aalgo_name(a).unwrap_or("unknown")
                ));
            }
            let ss = u64::from(m.sectorsize);
            if ss < p.disk_sector || ss % p.disk_sector.max(1) != 0 {
                self.problems.push(format!(
                    "{src}: GELI's {ss}-byte sectors don't fit the target's {}-byte ones",
                    p.disk_sector
                ));
            }
        }
        if m.slots().contains(&1) && self.geli_key(p, 1).is_none() {
            self.problems.push(format!("{src}: the source's GELI key slot 1 is in use; give its passphrase with --key-file {src}:1=FILE, or the restored system loses that way in"));
        }
        if p.keyed_by() == KeyedBy::Unknown {
            let word = p.rec.get("keyed_by").and_then(Value::as_str).unwrap_or("");
            self.problems.push(format!("{src}: GELI keyed by {word:?}, which this bko-holt doesn't know (passphrase, keyfile, both), so it can't tell what unlocks the restored provider"));
        }
        if p.keyed_by() == KeyedBy::Keyfile
            && p.keyfiles().is_empty()
            && self.geli_key(p, 0).is_none()
        {
            self.problems.push(format!("{src}: a GELI key file unlocks it, and the dump doesn't say which (loader.conf, rc.conf); give it with --key-file {src}=FILE"));
        }
        let uses_restored_keys = p.keyed_by() == KeyedBy::Both
            || (p.keyed_by() == KeyedBy::Keyfile && self.geli_key(p, 0).is_none());
        if uses_restored_keys {
            for k in p.keyfiles() {
                if !crate::load::commands::safe_target_subpath(&k) {
                    self.problems.push(format!(
                        "{src}: GELI key file path {k:?} isn't an absolute path under the target"
                    ));
                } else if let Some(why) = p.keyfile_refusal(&k) {
                    // Before `geli init`: the boot stage's `key-path` would
                    // refuse it after the provider was made with a
                    // temporary key (docs/design/geli-zfs-key-link.md).
                    let go_on = if p.keyed_by() == KeyedBy::Both {
                        "--key-file gives a provider keyed by a passphrase and key files only its passphrase, so none covers it".to_string()
                    } else {
                        format!("give --key-file {src}=FILE (the key the source's key file held)")
                    };
                    self.problems.push(format!(
                        "{src}: GELI key file {why}: the restore can't set the provider's key slot 0 from it; {go_on}"
                    ));
                }
            }
        }
        self.problems.len() == before
    }

    /// After the restore: the restored key files put in for the temporary
    /// ones, and /var/backups' and /boot's metadata backups written again
    /// for the new providers (D5), all providers' at once (`backup_script`).
    pub(crate) fn geli_boot(&mut self) -> Vec<Cmd> {
        let t = self.opts.target.clone();
        let q = crate::load::shell_quote;
        let mut out = Vec::new();
        let mut backs = Vec::new();
        let provs = providers(self.layout);
        let owned = gpt_owned(&provs);
        for (p, gpt) in provs.iter().zip(owned) {
            let (Some(dev), Some(m)) = (self.names.dev(&p.src), p.meta.clone()) else {
                continue;
            };
            if !self.names.made.contains_key(&p.provider) {
                continue;
            }
            let keyed = p.keyed_by();
            if (keyed == KeyedBy::Both
                || (keyed == KeyedBy::Keyfile && self.geli_key(&p, 0).is_none()))
                && p.keyfiles()
                    .iter()
                    .all(|k| crate::load::commands::safe_target_subpath(k))
            {
                // Each key file resolved inside T as the restored system
                // reads it (`bko-holt key-path`), never followed in the
                // rescue system: a refusal fails the step before setkey,
                // and the temporary key stays (setkey_key_path).
                let mut resolve = String::new();
                let mut words = String::from("geli setkey -n 0");
                for (i, k) in p.keyfiles().iter().enumerate() {
                    let var = format!("k{}", i.saturating_add(1));
                    resolve += &setkey_key_path(&t, k, &var, &p.src, keyed);
                    words += &format!(" -K \"${var}\"");
                }
                let mut a: Vec<String> = Vec::new();
                let mut pass = None;
                if keyed == KeyedBy::Both {
                    let f = match self.geli_key(&p, 0) {
                        Some(f) => f,
                        // Under --json no /dev/tty question is built: the
                        // passphrase nobody gave is key_needed (assemble).
                        None if self.opts.json => pass_file(&p.src),
                        None => {
                            let f = pass_file(&p.src);
                            out.push(prompt(&p.src, &f).key_step());
                            self.closers.push(Cmd::new(&["rm", "-f", &f]));
                            pass = Some(f.clone());
                            f
                        }
                    };
                    if m.iterations >= 0 && m.slots() == [0] {
                        a.extend(["-i".into(), m.iterations.to_string()]);
                    }
                    a.extend(["-J".into(), f]);
                } else {
                    a.push("-P".into());
                }
                a.push(dev.clone());
                for w in &a {
                    words.push(' ');
                    words += &q(w);
                }
                // The key steps (holt-json.md's open question 25): first
                // in the stage, before RUN_DIR/keys is wiped.  Each can run
                // again: setkey and delkey set a slot, never add one.
                out.push(
                    Cmd::new(&["sh", "-c", &format!("{resolve}{words}")])
                        .why(format!(
                            "{}: the restored key file{} {}",
                            p.src,
                            if p.keyfiles().len() == 1 { "" } else { "s" },
                            p.keyfiles().join(", ")
                        ))
                        .key_step(),
                );
                out.push(Cmd::new(&["rm", "-f", &tmp_key(&p.src)]).key_step());
                if keyed == KeyedBy::Both {
                    out.extend(self.geli_slot1(&p, &m, &dev).into_iter().map(Cmd::key_step));
                }
                if let Some(f) = pass {
                    out.push(Cmd::new(&["rm", "-f", &f]).key_step());
                }
            }
            // geli init's backup of the source's metadata describes a
            // master key that no longer exists: `geli restore` from it
            // would destroy the new provider.
            // A backup under one of the provider's GPT names (`geli init
            // -B` on /dev/gpt/LABEL writes gpt_LABEL.eli) keeps that name:
            // the restored table keeps the labels and partition GUIDs.
            let tgt = dev.trim_start_matches("/dev/").replace('/', "_");
            let mut cands = vec![p.src.replace('/', "_")];
            let base = p.provider.trim_end_matches(".eli");
            if !gpt.iter().any(|n| n == base) {
                let base = base.replace('/', "_");
                if !cands.contains(&base) {
                    cands.push(base);
                }
            }
            backs.push(Backup {
                src: p.src.clone(),
                dev,
                tgt,
                cands,
                labels: gpt.iter().map(|n| n.replace('/', "_")).collect(),
            });
        }
        if !backs.is_empty() {
            let srcs = backs
                .iter()
                .map(|b| b.src.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let one = backs.len() == 1;
            let meta = format!("{RUN_DIR}/geli-meta");
            out.push(
                Cmd::new(&["sh", "-c", &(backup_dir(&t, &["/var", "/var/backups"]) + &backup_script(&backs, &meta))])
                    .why(if one {
                        format!("{srcs}: /var/backups' GELI metadata backup, written again for the new provider (the restored one is the old provider's)")
                    } else {
                        format!("{srcs}: /var/backups' GELI metadata backups, written again for the new providers (the restored ones are the old providers'), every one before any old name goes")
                    })
                    .may_lack(&["realpath", "fsync"])
                    .warns(),
            );
            // The same for /boot's (geli.md load step 5): bsdinstall's
            // boot-pool layout makes its provider with `geli init -B
            // /boot/PROV.eli`, and its /boot is a link into the boot pool
            // (bootpool/boot), so the directory is the link's, when that
            // stays in the target; never one outside it (the rescuer's).
            out.push(
                Cmd::new(&["sh", "-c", &(backup_dir(&t, &["/boot"]) + &backup_script(&backs, &meta))])
                    .why(if one {
                        format!("{srcs}: /boot's GELI metadata backup (geli init -B, the boot-pool layout's), written again for the new provider (the restored one is the old provider's)")
                    } else {
                        format!("{srcs}: /boot's GELI metadata backups (geli init -B, the boot-pool layout's), written again for the new providers (the restored ones are the old providers'), every one before any old name goes")
                    })
                    .may_lack(&["realpath", "fsync"])
                    .warns(),
            );
            out.push(
                Cmd::script(BACKUP_CHECK, &backup_check(&t, &backs))
                    .why(format!("{srcs}: whether the GELI metadata backups in /var/backups and /boot are the new providers'"))
                    .may_lack(&["realpath"])
                    .warns(),
            );
        }
        out
    }
}

/// `$t`, the target, and `$b`, the folder that the last of WAY is there, by way of any
/// links: the others of WAY are what is above it.  One that leads out of the target (an
/// absolute link does here) is the rescue system's, so nothing in it is touched.
fn backup_dir(target: &str, way: &[&str]) -> String {
    let dir = way.last().copied().unwrap_or_default();
    let link: Vec<String> = way.iter().map(|w| format!("[ -L \"$t\"{w} ]")).collect();
    format!(
        "out() {{ echo \"warning: {dir} is reached by a link that leads out of the restored system while load runs (to ${{b:-nothing}}), so any GELI metadata backups in it are left as they are. They are the old providers': never give one to geli restore, or the new provider would be lost. Write them again on the restored system: geli backup PROVIDER FILE (if ls -lo shows schg, uchg, sappnd or uappnd on FILE, first run chflags 0 FILE, and set the flags again afterwards)\" >&2; exit 0; }}; t=$(cd -P {} && pwd -P) || exit 1; b=$(cd -P \"$t\"{dir} 2>/dev/null && pwd -P) || {{ {} || exit 0; out; }}; case $b/ in \"$t\"/*) ;; *) out ;; esac; ",
        crate::load::shell_quote(target),
        link.join(" || ")
    )
}

/// One provider's metadata backup, to be written again (`geli_boot`): the
/// new provider's device, the backup's name for it (`geli init -B`'s
/// default, the device's), the device names the source's backup may have,
/// and its GPT names (gpt_LABEL, gptid_UUID), which the restored table
/// keeps: the first of these the source's backup has is the new backup's
/// name, in place of the device's.
struct Backup {
    src: String,
    dev: String,
    tgt: String,
    cands: Vec<String>,
    labels: Vec<String>,
}

/// The script that writes the backups again in the folder `$b`.  `meta` is load's own
/// folder, in RAM.
///
/// - A backup whose name stays is written in place, through a link too, as `ours` says.
/// - One whose name changes is the same file under the new name: so it keeps its mode,
///   owner, ACL, extended attributes and flags.  A link isn't renamed: the new backup is a
///   file then.  Where the provider has two, the one that has the new name already stays,
///   or else the first that is a file; the others go.  (Where the one with the new name is
///   a link to another of them, that other one stays.)
/// - One provider's new name can be another's old one (disks' names shifted or swapped).
/// - A provider without a backup on the source gets none.
///
/// The step can run again after it was cut anywhere, or had finished.  What was done then
/// is read from the backups themselves, by their salts (`salt!`): a file with a new
/// provider's salt is that one's new backup, whatever its name is; any other one with an
/// old name is an old one.  That holds too where the disks have other names than in the run
/// before (another `--map`): `look` reads each backup in the folder.  An empty one under a
/// new name is that name's provider's.  The note (2) says which provider had one, where a
/// cut left only the file of another.
///
/// But one with another provider's new salt can still be the source's own: that provider's
/// link led there.  `hold` tells, before any `look`, and then the name keeps its file.
/// (Load makes no links.)  A second name in the other folder can't tell; then the contents
/// come first, and `fresh` says which file is new.
///
/// 1. `hold`, then `look`, for each provider: which file stays (`y`), which go
///    (`$d/old`), and the new metadata read into `$d`.  Nothing is touched before all have that.
/// 2. If any file has to go or loses a flag for a moment (`$r`): the folder's flags go, and
///    the note `$b/.bko-had` has all flags, those of each provider's file by its salt, and
///    the folder's.  A next run takes them from there.  (Its lines have this
///    restore's salts, so one that the source had says nothing.)  It also has, after a `-`,
///    the new names and those that go: the next run can have other names for the disks,
///    and has to know which of two names of one file the source didn't have.
/// 3. `take`: each file that gets another name has `.bko-SALT.eli` as a second name, and
///    is written.  One is made where there was none, or only one that by now is another
///    provider's (one file for two).  It stands for the provider's backup
///    from here on, so the old names can go: `drop`, links first, or one could lead to
///    nothing for the next run.  (Without that salt it is one from before the restore stage
///    ran again, and is made anew.)
/// 4. `put`: these get their new names, the others are written in place, all with their
///    flags.  Then the note goes, and the folder has its times and flags again.
///
/// Each thing is on the disk before what relies on it (`flush`), so that the disk always
/// has a whole old or new backup of each provider.  A cut loses the folder's times,
/// and its flags if it comes just before the note is there or just after it went.
///
/// Two providers' backups that are one file (a second name, or a link that stays)
/// can't both be right.  `backup_check` says so.
///
/// A provider with GPT names (`Backup::labels`) keeps the first of them the source's backup
/// has as its new name (`$n{i}`), else it is the device's.
fn backup_script(bs: &[Backup], meta: &str) -> String {
    let q = |n: &str| quoted(bs, n);
    let at = |n: &str| format!("\"$b\"/{}", q(&format!("{n}.eli")));
    let new = |i: usize| if bs[i].labels.is_empty() { q(&bs[i].tgt) } else { format!("\"$n{i}\"") };
    let each = |f: &dyn Fn(usize, &Backup) -> String| bs.iter().enumerate().map(|(i, b)| f(i, b)).collect::<String>();
    let mut all: Vec<String> = Vec::new();
    for n in bs.iter().flat_map(|b| b.cands.iter().chain(&b.labels).chain([&b.tgt])).map(|n| at(n)) {
        if !all.contains(&n) {
            all.push(n);
        }
    }
    let names = each(&|i, b| {
        let first: String = b.labels.iter().rev().map(|l| format!("! ours {} || n{i}={}; ", at(l), q(l))).collect();
        if first.is_empty() { first } else { format!("n{i}={}; {first}", q(&b.tgt)) }
    });
    let looks = each(&|i, b| {
        let old: String = b.cands.iter().chain(&b.labels).map(|n| format!(" {}", q(n))).collect();
        // (Its new name, where the source's backup can't have had it.)
        let late = if b.cands.contains(&b.tgt) { String::new() } else { format!(" . {}", q(&b.tgt)) };
        format!("each {i} {} \"$s{i}\" {}{old}{late}; ", q(&b.dev), new(i))
    });
    format!(
        "umask 077; d={}; rm -rf \"$d\"; mkdir -p \"$d\" || exit 1; trap 'rm -rf \"$d\"' EXIT; {GELI_WRITE} h=\"$b\"/.bko-had; : > \"$d\"/old; : > \"$d\"/todo; : > \"$d\"/fresh; : > \"$d\"/names; {names}{}olds=/{}; news=/{}; keep=/; twin=/; salts=\"  {}\"; k=$(was \".$s0\"); r=; [ ! -e \"$h\" ] || r=1; noted=$k; for pass in hold look; do [ \"$pass\" = hold ] || for x in {}; do away \"$x\"; done; {looks}done; say; \
         trap '' HUP INT QUIT TERM; k=${{k:-$(octal \"$b\")}}; note() {{ [ -n \"$noted\" ] || rm -f \"$h\"; {{ cat \"$d\"/had; sed 's/^/-/' \"$d\"/old; echo \".$s0 $k\"; }} >> \"$h\" && flush \"$h\"; }}; all() {{ [ -z \"$r\" ] || {{ touch -r \"$b\" \"$d\"/times && bare \"$b\" && note || return 1; stops=0x160016; }}; take && drop && put && {{ [ -z \"$r\" ] || rm -f \"$h\"; }}; }}; \
         all; e=$?; [ -z \"$r\" ] || {{ has \"$b\" 0x60006 || touch -r \"$d\"/times \"$b\" || echo \"warning: $(seen \"$b\"): its times aren't the source's\" >&2; same \"$k\" \"$b\"; flush; }}; exit $e",
        q(meta),
        each(&|i, b| format!("s{i}=$(salt {}); ", q(&b.dev))),
        each(&|_, b| b.cands.iter().chain(&b.labels).map(|n| q(n) + "/").collect()),
        each(&|i, _| format!("{}/", new(i))),
        each(&|i, _| format!("$s{i} ")),
        all.join(" "),
    )
}

/// NAME for the shell: a GPT name always in quotes, as its redacted form is (report-bug's
/// proof: a label's pseudonym needs no quoting where the label may).
fn quoted(bs: &[Backup], n: &str) -> String {
    if bs.iter().any(|b| b.labels.iter().any(|l| n == l || n == format!("{l}.eli"))) {
        format!("'{}'", n.replace('\'', "'\\''"))
    } else {
        crate::load::shell_quote(n)
    }
}

/// After both folders' `backup_script`: whether each backup there that has a new provider's
/// name is that one's.  It isn't where one is a link to another, in the other folder too.
/// One that leads out of the target was said before (also where nothing is there).  Its arguments are TARGET, then
/// "DEVICE NAME" for each name (`backup_check`).
const BACKUP_CHECK: &str = concat!(
    crate::other::flags::seen!(),
    crate::other::flags::salt!(),
    r#" is() { for n; do dev=${n%% *}; f="$b/${n#* }.eli"; [ -e "$f" ] || [ -L "$f" ] || continue; x=$(realpath "$f" 2>/dev/null) || x=$(readlink "$f"); case $x in "$t"/*) ;; /*) continue ;; esac; [ "$(salt "$f")" = "$(salt "$dev")" ] || echo "warning: $(seen "$f") isn't a backup of the GELI metadata that $dev has now, though its name says so. Never give it to geli restore: the provider would be lost. On the restored system, delete it (if ls -ldo shows schg, uchg, sappnd or uappnd on its folder, first run chflags 0 on that, and set the flags again afterwards), then write it again: geli backup PROVIDER $(seen "$f")" >&2; done; };"#,
    r#" t=$(cd -P "$1" && pwd -P) || exit 1; shift; for b in /var/backups /boot; do b=$(cd -P "$t$b" 2>/dev/null && pwd -P) || continue; case $b/ in "$t"/*) is "${@}" ;; esac; done; exit 0"#
);

/// `BACKUP_CHECK`'s arguments.  A device and a name are one word, as the space puts each in
/// quotes: a GPT name can need them where its redacted form doesn't (`quoted`).
fn backup_check(target: &str, bs: &[Backup]) -> Vec<String> {
    let names = bs.iter().flat_map(|b| b.labels.iter().chain([&b.tgt]).map(|n| format!("{} {n}", b.dev)));
    [target.to_string()].into_iter().chain(names).collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// `keyed_by`'s words, typed (`RustAudit1` H9-15): each the dump writes
    /// reads back as itself, a missing or non-string one as a passphrase,
    /// and any other word as none of the three.
    #[test]
    fn keyed_by_words() {
        for k in [KeyedBy::Passphrase, KeyedBy::Keyfile, KeyedBy::Both] {
            assert_eq!(KeyedBy::of_json(Some(&Value::from(k.as_str()))), k);
        }
        assert_eq!(KeyedBy::of_json(None), KeyedBy::Passphrase);
        assert_eq!(
            KeyedBy::of_json(Some(&Value::Bool(true))),
            KeyedBy::Passphrase
        );
        assert_eq!(
            KeyedBy::of_json(Some(&Value::from("Both"))),
            KeyedBy::Unknown
        );
        assert!(KeyedBy::Both.has_passphrase() && KeyedBy::Passphrase.has_passphrase());
        assert!(!KeyedBy::Keyfile.has_passphrase() && !KeyedBy::Unknown.has_passphrase());
    }

    /// What `geli list` printed on the freebsd15-geli guest (geli.md, G1).
    pub(super) const GUEST_LIST: &str = "Geom name: vtbd0p3.eli\nState: ACTIVE\nEncryptionAlgorithm: AES-XTS\nKeyLength: 256\nCrypto: accelerated software\nVersion: 7\nUsedKey: 0\nFlags: BOOT, GELIBOOT, AUTORESIZE\nKeysAllocated: 4\nKeysTotal: 4\nProviders:\n1. Name: vtbd0p3.eli\n   Mediasize: 14757654528 (14G)\n   Sectorsize: 4096\n   Mode: r1w1e1\nConsumers:\n1. Name: vtbd0p3\n   Mediasize: 14757658624 (14G)\n   Sectorsize: 512\n   Mode: r1w1e1\n";

    #[test]
    fn geli_list() {
        assert_eq!(
            parse_list(GUEST_LIST),
            vec![Attached {
                name: "vtbd0p3.eli".into(),
                consumer: "vtbd0p3".into(),
                onetime: false
            }]
        );
        let two = format!(
            "{GUEST_LIST}\nGeom name: vtbd0p2.eli\nFlags: ONETIME, W-DETACH\nProviders:\n1. Name: vtbd0p2.eli\nConsumers:\n1. Name: gpt/swap0\n"
        );
        let l = parse_list(&two);
        assert_eq!(
            l[1],
            Attached {
                name: "vtbd0p2.eli".into(),
                consumer: "gpt/swap0".into(),
                onetime: true
            }
        );
        assert!(parse_list("").is_empty());
    }

    #[test]
    fn key_files_from_loader_and_rc_conf() {
        let n = |v: &[&str]| v.iter().map(ToString::to_string).collect::<Vec<_>>();
        // The guest: neither has geli_ lines.
        let loader = parse_conf("aesni_load=\"YES\"\ngeom_eli_load=\"YES\"\n");
        assert_eq!(
            keyfiles(&n(&["vtbd0p3", "gpt/zfs0"]), &loader, &[]),
            (vec![], false)
        );
        // A boot provider's two key files, by the _type's provider.
        let loader = parse_conf(
            "geli_ada0p3_keyfile1_load=\"YES\"\ngeli_ada0p3_keyfile1_type=\"ada0p3:geli_keyfile1\"\ngeli_ada0p3_keyfile1_name=\"/boot/keys/b.key\"\n# a comment\ngeli_ada0p3_keyfile0_load=\"YES\"\ngeli_ada0p3_keyfile0_type=\"ada0p3:geli_keyfile0\"\ngeli_ada0p3_keyfile0_name=\"/boot/keys/a.key\"\ngeli_x_keyfile0_type=\"gpt/data:geli_keyfile0\"\ngeli_x_keyfile0_name=\"/boot/keys/d.key\"\ngeli_off_keyfile0_load=\"NO\"\ngeli_off_keyfile0_name=\"/boot/keys/off.key\"\n",
        );
        assert_eq!(
            keyfiles(&n(&["ada0p3"]), &loader, &[]).0,
            n(&["/boot/keys/a.key", "/boot/keys/b.key"])
        );
        assert_eq!(
            keyfiles(&n(&["ada0p4", "gpt/data"]), &loader, &[]).0,
            n(&["/boot/keys/d.key"])
        );
        assert!(keyfiles(&n(&["off"]), &loader, &[]).0.is_empty());
        // rc.d/geli: geli_devices and the provider's flags, gpt/ names as
        // gpt_ in the variable.
        let rc = parse_conf(
            "geli_devices=\"ada1 gpt/backup-1\"\ngeli_ada1_flags=\"-p -k /etc/geli/ada1.key\"\ngeli_gpt_backup_1_flags=\"-k /etc/geli/b.key\"   # passphrase too\n",
        );
        assert_eq!(
            keyfiles(&n(&["ada1"]), &[], &rc),
            (n(&["/etc/geli/ada1.key"]), true)
        );
        assert_eq!(
            keyfiles(&n(&["ada2p1", "gpt/backup-1"]), &[], &rc),
            (n(&["/etc/geli/b.key"]), false)
        );
        assert_eq!(keyfiles(&n(&["ada3"]), &[], &rc), (vec![], false));
        let rc = parse_conf("geli_devices=\"ada4\"\ngeli_default_flags=\"-pk /k\"\n");
        assert_eq!(keyfiles(&n(&["ada4"]), &[], &rc), (n(&["/k"]), true));
    }

    /// rc.d/geli's flags as `geli attach` takes them, by getopt (geom_eli.c,
    /// releng/15.0: C, d, p, r, v, and j, k, n with a value).
    #[test]
    fn geli_flags_as_getopt_reads_them() {
        let n = |v: &[&str]| v.iter().map(ToString::to_string).collect::<Vec<_>>();
        let loader = parse_conf("geli_ada1_keyfile0_name=\"/l.key\"\n");
        for (flags, files, no_pass) in [
            // A value is the rest of its word, else the next word.
            ("-k/etc/geli/da1.key", &["/etc/geli/da1.key"][..], false),
            ("-k/root/backup.key", &["/root/backup.key"], false),
            ("-pk/k", &["/k"], true),
            ("-pk /k", &["/k"], true),
            ("-rvk /k -dp", &["/k"], true),
            ("-k /a -k/b", &["/a", "/b"], false),
            // Of j and n too: neither a p nor a k in it is a flag.
            ("-j/etc/pk -k /k", &["/k"], false),
            ("-rj -pk -n0 -k /k", &["/k"], false),
            ("-n 1 -p", &[], true),
            // No value, and what getopt leaves alone.
            ("-k", &[], false),
            ("-p -- -k /k", &[], true),
            ("", &[], false),
            // geli hashes a file it is given twice, twice.
            ("-k /k -pk/k", &["/k", "/k"], true),
        ] {
            let rc = parse_conf(&format!("geli_devices=\"ada1\"\ngeli_ada1_flags=\"{flags}\"\n"));
            assert_eq!(keyfiles(&n(&["ada1"]), &[], &rc), (n(files), no_pass), "{flags}");
        }
        // One the loader has too is the same key, said once.
        for flags in ["-k /l.key", "-pk /l.key", "-k/l.key"] {
            let rc = parse_conf(&format!("geli_devices=\"ada1\"\ngeli_ada1_flags=\"{flags}\"\n"));
            assert_eq!(keyfiles(&n(&["ada1"]), &loader, &rc).0, n(&["/l.key"]), "{flags}");
        }
    }

    /// rc.conf is sh, which takes single quotes too.  The loader doesn't: a
    /// key file so named there isn't loaded, and keeps its quotes here.
    #[test]
    fn geli_flags_in_single_quotes() {
        let t = crate::testutil::Tree::new("geli-quotes");
        t.file(
            "/etc/rc.conf",
            "geli_devices='da1 da2'\ngeli_da1_flags='-k /root/da1.key'\ngeli_da2_flags='-p -k /k'  # a comment\n",
        );
        t.file("/boot/loader.conf", "geli_da1_keyfile0_name='/l.key'\n");
        let sys = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        let source = Source::read(&sys);
        let keys = |name: &str| keyfiles(&[name.to_string()], &[], &source.rc);
        assert_eq!(keys("da1"), (vec!["/root/da1.key".to_string()], false));
        assert_eq!(keys("da2"), (vec!["/k".to_string()], true));
        assert_eq!(source.loader[0].1, "'/l.key'");
    }

    /// OG4 C-NAMES, user item (cnames-3): FreeBSD's GEOM provider of GPT
    /// name `my "disk", 1` is gpt/my%20%22disk%22,%201 (glabel's
    /// `g_label_mangle_name`, see freebsd.rs), the name rc.conf's
    /// geli_devices and loader.conf's geli_X_keyfileN_type give it
    /// (rc.d/geli: no geli_X_flags can name it, so geli_default_flags
    /// apply; `g_eli_keyfiles_load`: "PROVIDER:geli_keyfileN" with the
    /// provider's name).  `names_of` gives that name, not gpt/ and the GPT
    /// name as it is (a name FreeBSD never has), so both find its keys.
    #[test]
    fn gpt_names_of_geli_providers_as_glabel_mangles_them() {
        let mut json = Obj::new();
        json.put("partlabel", "my \"disk\", 1");
        let f = Found {
            name: "vtbd0p3".into(),
            number: 3,
            start: 0,
            size: 0,
            json,
            contents: vec![],
        };
        let names = names_of(&f, None);
        assert!(
            names.iter().any(|x| x == "gpt/my%20%22disk%22,%201"),
            "{names:?}"
        );
        let rc = parse_conf(
            "geli_devices=\"gpt/my%20%22disk%22,%201\"\ngeli_default_flags=\"-p -k /etc/geli/d.key\"\n",
        );
        let loader = parse_conf(
            "geli_d_keyfile0_load=\"YES\"\ngeli_d_keyfile0_type=\"gpt/my%20%22disk%22,%201:geli_keyfile0\"\ngeli_d_keyfile0_name=\"/boot/keys/d.key\"\n",
        );
        assert_eq!(
            keyfiles(&names, &loader, &rc),
            (
                vec![
                    "/boot/keys/d.key".to_string(),
                    "/etc/geli/d.key".to_string()
                ],
                true
            )
        );
    }

    /// cnames-3: rc.d/geli's `eval "flags=\${geli_${provider_}_flags}"`,
    /// `provider_` being rc.subr's `ltr PROVIDER '/-' '_'`.
    #[test]
    fn rc_flags_vars_as_rc_d_geli_spells_them() {
        let v = |p: &str| rc_flags_var(p);
        let some = |s: &str| Some(s.to_string());
        assert_eq!(v("ada0p3"), some("geli_ada0p3_flags"));
        assert_eq!(v("gpt/backup-1"), some("geli_gpt_backup_1_flags"));
        // sh's field splitting: an empty field between two separators, none
        // after the last; ltr drops leading empty ones.
        assert_eq!(v("gpt/a--b"), some("geli_gpt_a__b_flags"));
        assert_eq!(v("gpt/a-"), some("geli_gpt_a_flags"));
        assert_eq!(v("gpt/a/-"), some("geli_gpt_a__flags"));
        assert_eq!(v("-/a"), some("geli_a_flags"));
        // '.' isn't turned to '_' (as `var_name` does for the loader): no
        // variable (sh's "Bad substitution", which ends rc.d/geli; None, a
        // simplification); a '%' or '#' expands the variable before it.
        assert_eq!(v("gpt/a.b"), None);
        assert_eq!(v("gpt/a,b"), None);
        assert_eq!(v("gpt/my%20%22disk%22,%201"), some("geli_gpt_my"));
        assert_eq!(v("gpt/x#y"), some("geli_gpt_x"));
    }

    /// cnames-3: what rc.d/geli reads, not what a provider's name would
    /// make with every '.' a '_' (gpt/a.b ends rc.d/geli on FreeBSD, see
    /// `rc_flags_var`; the default flags here, a simplification); an empty
    /// `geli_X_flags` is the default's
    /// (`[ -z "${flags}" ]`); `geli_devices`' /dev/X.eli is X
    /// (`geli_make_list`).
    #[test]
    fn rc_flags_as_rc_d_geli_reads_them() {
        let n = |v: &[&str]| v.iter().map(ToString::to_string).collect::<Vec<_>>();
        let rc = parse_conf(
            "geli_devices=\"gpt/a.b\"\ngeli_gpt_a_b_flags=\"-k /x\"\ngeli_default_flags=\"-k /d\"\n",
        );
        assert_eq!(
            keyfiles(&n(&["ada0p1", "gpt/a.b"]), &[], &rc),
            (n(&["/d"]), false)
        );
        let rc = parse_conf(
            "geli_devices=\"/dev/ada1.eli\"\ngeli_ada1_flags=\"\"\ngeli_default_flags=\"-p -k /d\"\n",
        );
        assert_eq!(keyfiles(&n(&["ada1"]), &[], &rc), (n(&["/d"]), true));
        let rc = parse_conf(
            "geli_devices=\"gpt/my%20disk\"\ngeli_gpt_my=\"-k /m\"\ngeli_default_flags=\"-k /d\"\n",
        );
        assert_eq!(
            keyfiles(&n(&["gpt/my%20disk"]), &[], &rc),
            (n(&["/m"]), false)
        );
    }

    /// BSD night Z's a50: GELI on a glabel (`geli init label/NAME`) has its
    /// metadata in the label's last sector, the partition's last but one,
    /// where the dump didn't look: a pool on it was "isn't a device the
    /// layout knows", and a UFS on it wasn't restored.
    #[test]
    fn geli_on_a_glabel_is_dumped_and_made_on_the_label() {
        let (t, r) = freebsd_ufs_on_geli();
        let mut img = std::fs::read(t.root().join("dev/vtbd0")).unwrap();
        // The metadata one sector down, and the label where it was.
        let last = 8150 * 512;
        let geli = probe::geli::sample::sector(7, 0x282, 22, 256, 0, 6102 * 512, 4096, 1, 3_031_038, 0);
        img[last - 512..last].copy_from_slice(&geli);
        let label = &mut img[last..last + 512];
        label.fill(0);
        label[..12].copy_from_slice(b"GEOM::LABEL\0");
        label[16] = 2;
        label[20..23].copy_from_slice(b"glr");
        label[36..44].copy_from_slice(&(6103 * 512u64).to_le_bytes());
        t.file("/dev/vtbd0", &img);
        t.file("/etc/fstab", "/dev/label/glr.eli\t/\tufs\trw\t1\t1\n");
        let r = r.with("mount -p", "/dev/vtbd0p3.eli\t/\tufs\trw\t1 1\n");
        let (v, b, lines) = freebsd::tests::dump_and_plan(&t, r);
        let p = v.at(&["storage", "disks", "0", "partitions", "2"]).unwrap();
        assert_eq!(p.get_str("glabel"), Some("glr"));
        assert_eq!(p.at(&["content", "type"]).and_then(Value::as_str), Some("geli"));
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let at = |w: &str| lines.iter().position(|l| l.starts_with(w)).unwrap_or_else(|| panic!("{w:?} not in {lines:#?}"));
        let label = at("Assemble: glabel label glr /dev/vtbd4p3");
        let init = lines.iter().position(|l| l.starts_with("Assemble: geli init ") && l.contains("-B none /dev/label/glr  #")).unwrap_or_else(|| panic!("{lines:#?}"));
        assert!(label < init, "{lines:#?}");
        assert!(lines.iter().any(|l| l.starts_with("Format: newfs ") && l.contains("/dev/label/glr.eli")), "{lines:#?}");
    }

    /// cnames-3: a GEOM label's name (glabel label) and a GPT name GEOM
    /// makes no node of, as `names_of` gives them.
    #[test]
    fn glabel_names_of_geli_providers() {
        let mut json = Obj::new();
        json.put("partlabel", "x".repeat(60));
        let f = Found {
            name: "vtbd0p3".into(),
            number: 3,
            start: 0,
            size: 0,
            json,
            contents: vec![],
        };
        assert_eq!(
            names_of(&f, Some(" my\tdisk ")),
            vec!["vtbd0p3".to_string(), "label/my%09disk".into()]
        );
    }

    // ---- dump, on a fake FreeBSD ------------------------------------------

    const ESP_T: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
    const SWAP_T: &str = "516e7cb5-6ecf-11d6-8ff8-00022d09712b";
    const UFS_T: &str = "516e7cb6-6ecf-11d6-8ff8-00022d09712b";

    /// A UEFI FreeBSD, 4 MiB: p1 the ESP, p2 onetime swap (vtbd0p2.eli in
    /// fstab), p3 GELI (the guest's metadata, with a salt and master keys
    /// of "SECRETKEY") holding UFS as / through vtbd0p3.eli.
    fn freebsd_ufs_on_geli() -> (crate::testutil::Tree, crate::sys::FakeRunner) {
        use crate::parttable::build::{GptSpec, write_gpt};
        let mut img = vec![0u8; 8192 * 512];
        write_gpt(
            &mut img,
            512,
            &GptSpec {
                disk_guid: "bc000000-0000-4000-8000-000000000001",
                parts: vec![
                    (
                        ESP_T,
                        "bc000000-0000-4000-8000-000000000002",
                        40,
                        99,
                        0,
                        "efiboot0",
                    ),
                    (
                        SWAP_T,
                        "bc000000-0000-4000-8000-000000000003",
                        100,
                        2047,
                        0,
                        "swap0",
                    ),
                    (
                        UFS_T,
                        "bc000000-0000-4000-8000-000000000004",
                        2048,
                        8150,
                        0,
                        "root0",
                    ),
                ],
            },
        );
        let mut sector =
            probe::geli::sample::sector(7, 0x282, 22, 256, 0, 6103 * 512, 4096, 1, 3_031_038, 0);
        for (i, b) in sector[47..].iter_mut().enumerate() {
            *b = b"SECRETKEY"[i % 9];
        }
        img[8150 * 512..8151 * 512].copy_from_slice(&sector);
        let t = crate::testutil::Tree::new("geli-dump");
        t.file("/dev/vtbd0", &img)
            .file("/dev/vtbd0p3.eli", probe::ufs::sample::image(""))
            .dir("/.snap");
        t.file("/etc/fstab", "# Device\tMountpoint\tFStype\tOptions\tDump\tPass#\n/dev/vtbd0p3.eli\t/\tufs\trw\t1\t1\n/dev/vtbd0p2.eli\tnone\tswap\tsw\t0\t0\n/dev/gpt/efiboot0\t/boot/efi\tmsdosfs\trw\t2\t2\n");
        t.file(
            "/boot/loader.conf",
            "aesni_load=\"YES\"\ngeom_eli_load=\"YES\"\n",
        );
        let r = crate::sys::FakeRunner::default()
            .with("sysctl -n kern.disks", "vtbd0")
            .with("sysctl -n machdep.bootmethod", "UEFI")
            .with("diskinfo -v vtbd0", "vtbd0\n\t512         \t# sectorsize\n\t4194304     \t# mediasize in bytes (4.0M)\n")
            .with("geli list", GUEST_LIST)
            .with("diskinfo /dev/vtbd0p3.eli", "/dev/vtbd0p3.eli\t4096\t131072\t32\n")
            .with("dumpfs -m /dev/vtbd0p3.eli", "# newfs command for /dev/vtbd0p3.eli (/dev/vtbd0p3.eli)\nnewfs -O 2 -U -a 32 -b 32768 -j -s 32 -t /dev/vtbd0p3.eli \n")
            .with_stderr("tunefs -p /dev/vtbd0p3.eli", "tunefs: POSIX.1e ACLs: (-a)                                disabled\ntunefs: volume label: (-L)                                 \n")
            .with("mount -p", "/dev/vtbd0p3.eli\t/\tufs\trw\t1 1\n/dev/gpt/efiboot0\t/boot/efi\tmsdosfs\trw\t2 2\n")
            .with("swapctl -l", "Device:       1024-blocks      Used:\n/dev/vtbd0p2.eli     971 0\n");
        (t, r)
    }

    /// A 4 MiB GPT disk with one partition (UFS labelled `ufs`, or none)
    /// named `label`.
    fn one_part_disk(label: &str, ufs: Option<&str>) -> Vec<u8> {
        use crate::parttable::build::{GptSpec, write_gpt};
        let mut img = vec![0u8; 8192 * 512];
        write_gpt(
            &mut img,
            512,
            &GptSpec {
                disk_guid: "bc000000-0000-4000-8000-0000000000f1",
                parts: vec![(
                    UFS_T,
                    "bc000000-0000-4000-8000-0000000000f2",
                    40,
                    8150,
                    0,
                    label,
                )],
            },
        );
        if let Some(l) = ufs {
            let u = probe::ufs::sample::image(l);
            img[40 * 512..40 * 512 + u.len()].copy_from_slice(&u);
        }
        img
    }

    #[test]
    fn only_disk_names_only_the_chosen_disk() {
        // BackShot1's FreeBSD backup: the lane drive (vtbd1, UFS at
        // /mnt/bs1-backup with a nullfs tree from it and a tmpfs below it)
        // and the stick (da0) attached; --only-disk vtbd0 leaves no trace
        // of either.
        let (t, r) = freebsd_ufs_on_geli();
        t.file("/dev/vtbd1", one_part_disk("bs1lane", Some("BS1LANE")))
            .file("/dev/da0", one_part_disk("bkostick", None));
        t.file("/etc/fstab", "/dev/vtbd0p3.eli\t/\tufs\trw\t1\t1\n/dev/vtbd0p2.eli\tnone\tswap\tsw\t0\t0\n/dev/ufs/BS1LANE\t/mnt/bs1-backup\tufs\trw,noauto\t0\t0\n");
        let disk = |n: &str| {
            format!(
                "{n}\n\t512         \t# sectorsize\n\t4194304     \t# mediasize in bytes (4.0M)\n"
            )
        };
        let r = r
            .with("sysctl -n kern.disks", "da0 vtbd1 vtbd0 cd0")
            .with("sysctl -n kern.geom.conftxt", "")
            .with("diskinfo -v vtbd1", &disk("vtbd1"))
            .with("diskinfo -v da0", &disk("da0"))
            .with_stderr("tunefs -p /dev/vtbd1p1", "tunefs: volume label: (-L)                                 BS1LANE\n")
            .with("dumpfs -m /dev/vtbd1p1", "newfs -O 2 -U /dev/vtbd1p1 \n")
            .with(
                "mount -p",
                concat!(
                    "/dev/vtbd0p3.eli\t/\tufs\trw\t1 1\n",
                    "/dev/gpt/efiboot0\t/boot/efi\tmsdosfs\trw\t2 2\n",
                    "/dev/gpt/bs1lane\t/mnt/bs1-backup\tufs\trw\t0 0\n",
                    "tmpfs\t/mnt/bs1-backup/tmp\ttmpfs\trw\t0 0\n",
                    "/mnt/bs1-backup/src\t/mnt/bs1-src\tnullfs\tro\t0 0\n",
                    "/\t/mnt/bs1-tree\tnullfs\tro\t0 0\n",
                ),
            )
            .with("swapctl -l", "Device:       1024-blocks      Used:\n/dev/vtbd0p2.eli     971 0\n/dev/da0p1     971 0\n");
        let sys = Sys::new(t.root(), Box::new(r), true);
        let fam = super::super::Family::FreeBsd;
        let marks = [
            "vtbd1",
            "da0",
            "bs1lane",
            "BS1LANE",
            "bkostick",
            "bs1-backup",
            "bs1-src",
        ];
        let all = freebsd::report(&sys, fam, None, "x").pretty();
        for m in marks {
            assert!(all.contains(m), "{m} without --only-disk");
        }
        let v = freebsd::report_only(&sys, fam, None, "x", &["vtbd0".to_string()]);
        let text = v.pretty();
        for m in marks {
            assert!(!text.contains(m), "{m}: {text}");
        }
        // The chosen disk's all there: the same as a dump of it alone.
        assert_eq!(
            v.at(&["storage", "disks"])
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(1)
        );
        assert!(text.contains("/mnt/bs1-tree") && text.contains("vtbd0p3"));
        assert_eq!(
            v.at(&["storage", "swaps"])
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(1)
        );
        assert_eq!(
            v.at(&["storage", "fstab"])
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(2)
        );
        assert_eq!(
            v.at(&["storage", "mounts"])
                .and_then(Value::as_array)
                .map(Vec::len),
            Some(3)
        );
        // --only-disk of a disk kern.disks doesn't list (or a CD).
        let only = |n: &[&str]| n.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
        assert_eq!(
            crate::report::unknown_freebsd_disk(&sys, &only(&["vtbd0", "da0"])),
            None
        );
        assert_eq!(
            crate::report::unknown_freebsd_disk(&sys, &only(&["vtbd0", "cd0"])).as_deref(),
            Some("cd0")
        );
        // --exclude-disk: the lane drive's is --only-disk of the others,
        // by name or /dev path; the stick has the active swap, so leaving
        // it out is refused by --exclude-disk (and not by --only-disk,
        // above); vtbd0 holds /, refused by either; a partition is no disk.
        let choose = |o: &[&str], x: &[&str]| freebsd::choose_disks(&sys, &only(o), &only(x)).map(|c| c.0);
        assert_eq!(choose(&[], &["vtbd1"]), Ok(only(&["da0", "vtbd0"])));
        assert_eq!(choose(&[], &["/dev/vtbd1"]), Ok(only(&["da0", "vtbd0"])));
        assert_eq!(choose(&["vtbd0"], &[]), Ok(only(&["vtbd0"])));
        assert_eq!(
            choose(&[], &["da0"]).unwrap_err(),
            "--exclude-disk da0: the system being dumped needs this disk (swap on da0p1 is active), so it can't be left out"
        );
        assert_eq!(
            choose(&[], &["vtbd0"]).unwrap_err(),
            "--exclude-disk vtbd0: the system being dumped needs this disk (/ is mounted from vtbd0p3), so it can't be left out"
        );
        assert_eq!(
            choose(&["vtbd1"], &[]).unwrap_err(),
            "--only-disk leaves out vtbd0, which the system being dumped needs (/ is mounted from vtbd0p3): name it too"
        );
        assert!(
            choose(&[], &["vtbd1p1"])
                .unwrap_err()
                .contains("names partition vtbd1p1; give its disk, vtbd1")
        );
    }

    #[test]
    fn only_disk_drops_the_left_out_pools() {
        let zfs = crate::json::parse(
            r#"{"pools_from_labels":[{"name":"zroot"},{"name":"lane"}],
                "zpool_cache":{"zroot":{},"lane":{},"laneX":{}},
                "tools":{"imported_pools":[{"name":"zroot"},{"name":"lane"}],
                         "datasets":[{"name":"zroot/ROOT"},{"name":"lane"},{"name":"lane/bk"},{"name":"laneX/a"}]}}"#,
        )
        .unwrap();
        let v = freebsd::drop_pools(zfs.clone(), &["lane".to_string()]);
        assert_eq!(
            v.compact(),
            r#"{"pools_from_labels":[{"name":"zroot"},{"name":"lane"}],"zpool_cache":{"zroot":{},"laneX":{}},"tools":{"imported_pools":[{"name":"zroot"}],"datasets":[{"name":"zroot/ROOT"},{"name":"laneX/a"}]}}"#
        );
        assert_eq!(freebsd::drop_pools(zfs.clone(), &[]), zfs);
    }

    /// `freebsd_ufs_on_geli` as a system on ZFS: its root pool, zroot (GUID
    /// 777), inside vtbd0p3.eli, with /usr/home in it.  vtbd1's one
    /// partition holds another zroot (GUID 700), an earlier install's.
    fn two_zroots() -> (crate::testutil::Tree, crate::sys::FakeRunner) {
        const COLS: &str = "zfs list -H -p -t filesystem,volume -o name,type,used,available,referenced,mountpoint,canmount,mounted,encryption,encryptionroot,keyformat,keylocation,keystatus,origin,compression,recordsize,volsize,volblocksize,acltype,xattr,dnodesize,normalization,utf8only,casesensitivity,atime,relatime,copies";
        let (t, r) = freebsd_ufs_on_geli();
        let vdev = |guid: u32, dev: &str, size: usize| {
            let cfg = crate::json::parse(&format!(
                r#"{{"version": 5000, "name": "zroot", "state": 0, "txg": 4, "pool_guid": {guid}, "hostname": "h", "top_guid": 1, "guid": 1,
                    "vdev_children": 1, "vdev_tree": {{"type": "disk", "id": 0, "guid": 1, "path": "/dev/{dev}", "whole_disk": 1, "ashift": 12}}}}"#
            ))
            .unwrap();
            probe::zfs::pack::vdev(size, &cfg)
        };
        t.file("/dev/vtbd0p3.eli", vdev(777, "vtbd0p3.eli", 2 << 20));
        let mut old = one_part_disk("zfs1", None);
        let label = vdev(700, "vtbd1p1", 8111 * 512);
        old[40 * 512..40 * 512 + label.len()].copy_from_slice(&label);
        t.file("/dev/vtbd1", old);
        t.file("/etc/fstab", "/dev/vtbd0p2.eli\tnone\tswap\tsw\t0\t0\n/dev/gpt/efiboot0\t/boot/efi\tmsdosfs\trw\t2\t2\n");
        let row = |name: &str, at: &str| {
            format!("{name}\tfilesystem\t1\t1000\t96\t{at}\ton\tyes\toff\t-\tnone\tnone\t-\t-\tlz4\t131072\t-\t-\tnfsv4\tsa\tlegacy\tnone\toff\tsensitive\ton\toff\t1\n")
        };
        let r = r
            .with("sysctl -n kern.disks", "vtbd1 vtbd0")
            .with("diskinfo -v vtbd1", "vtbd1\n\t512         \t# sectorsize\n\t4194304     \t# mediasize in bytes (4.0M)\n")
            .with("diskinfo /dev/vtbd0p3.eli", "/dev/vtbd0p3.eli\t4096\t2097152\t512\n")
            .with(
                "sysctl -n kern.geom.conftxt",
                "0 DISK vtbd0 4194304 512 hd 16 sc 63\n1 PART vtbd0p3 3124736 512 i 3 o 1048576 ty freebsd-ufs xs GPT\n2 ELI vtbd0p3.eli 3121152 4096\n0 DISK vtbd1 4194304 512 hd 16 sc 63\n1 PART vtbd1p1 4152832 512 i 1 o 20480 ty freebsd-ufs xs GPT\n",
            )
            .with("mount -p", "zroot/ROOT/default\t/\tzfs\trw\t0 0\n/dev/gpt/efiboot0\t/boot/efi\tmsdosfs\trw\t2 2\nzroot/usr/home\t/usr/home\tzfs\trw\t0 0\n")
            .with("zpool list -H -o name", "zroot\n")
            .with("zpool get -H -p -o property,value,source all zroot", "guid\t777\t-\n")
            .with("zpool status -j --json-int -P zroot", r#"{"pools": {"zroot": {"vdevs": {"zroot": {"vdevs": {}}}}}}"#)
            .with("zpool status -P", &zroot_on("vtbd0p3.eli"))
            .with(COLS, &(row("zroot", "none") + &row("zroot/ROOT/default", "/") + &row("zroot/usr/home", "/usr/home")))
            .with_zfs_props("zroot\tmountpoint\tnone\tlocal\nzroot/ROOT/default\tmountpoint\t/\tlocal\nzroot/usr/home\tmountpoint\t/usr/home\tlocal\n");
        (t, r)
    }

    /// `zpool status -P` of a pool zroot on device DEV.
    fn zroot_on(dev: &str) -> String {
        format!("  pool: zroot\n state: ONLINE\nconfig:\n\n\tNAME                STATE     READ WRITE CKSUM\n\tzroot               ONLINE       0     0     0\n\t  /dev/{dev}   ONLINE       0     0     0\n\nerrors: No known data errors\n")
    }

    /// What a dump of `two_zroots` with vtbd0 alone has of zroot: its
    /// mounts, the devices of its labels, how many imported pools and
    /// datasets; and the dump's warnings of it.
    fn zroot_kept(t: &crate::testutil::Tree, r: crate::sys::FakeRunner) -> (Vec<String>, Vec<String>, (usize, usize), Vec<String>) {
        let sys = Sys::new(t.root(), Box::new(r), true);
        let v = freebsd::report_only(&sys, super::super::Family::FreeBsd, None, "x", &["vtbd0".to_string()]);
        let strs = |a: &[Value], k: &str| a.iter().filter_map(|m| m.get_str(k)).map(str::to_string).collect::<Vec<_>>();
        let zfs = |p: &[&str]| v.arr_at(&[&["storage", "zfs"], p].concat()).to_vec();
        let labels = zfs(&["pools_from_labels"]);
        (
            strs(v.arr_at(&["storage", "mounts"]), "target"),
            labels.iter().flat_map(|l| l.arr_at(&["member_devices"])).filter_map(Value::as_str).map(str::to_string).collect(),
            (zfs(&["tools", "imported_pools"]).len(), zfs(&["tools", "datasets"]).len()),
            sys.warnings().into_iter().filter(|w| w.contains("zroot")).collect(),
        )
    }

    /// The root pool of the disk --only-disk keeps lies inside GELI, so the
    /// disk's own labels don't show it, and the disk left out holds a pool of
    /// the same name: the dump keeps the root pool and its mounts.
    #[test]
    fn a_pool_on_geli_is_kept_beside_a_left_out_namesake() {
        let (t, r) = two_zroots();
        let (mounts, labels, tools, warned) = zroot_kept(&t, r);
        assert_eq!(mounts, ["/", "/boot/efi", "/usr/home"]);
        assert_eq!(labels, ["vtbd0p3.eli"]);
        assert_eq!(tools, (1, 3));
        assert_eq!(warned, Vec::<String>::new());

        // zpool doesn't say where the mounted zroot is: kept, and said.
        let (t, mut r) = two_zroots();
        r.answers.remove("zpool status -P");
        let (mounts, labels, tools, warned) = zroot_kept(&t, r);
        assert_eq!(mounts, ["/", "/boot/efi", "/usr/home"]);
        assert_eq!((labels.len(), tools), (1, (1, 3)));
        assert!(warned.len() == 1 && warned[0].contains("a disk left out has the labels of a pool zroot"), "{warned:?}");
    }

    /// Neither pool of that name is imported: the one inside GELI on the disk
    /// that stays is in the dump, which says that load refuses it, as with
    /// the other disk's pool gone or of another name.
    #[test]
    fn a_pool_not_imported_on_geli_is_said_beside_a_left_out_namesake() {
        let (t, r) = two_zroots();
        let r = r
            .with("mount -p", "/dev/gpt/efiboot0\t/boot/efi\tmsdosfs\trw\t2 2\n")
            .with("zpool list -H -o name", "")
            .with("zpool status -P", "no pools available\n");
        let (_, labels, tools, warned) = zroot_kept(&t, r);
        assert_eq!((labels, tools), (vec!["vtbd0p3.eli".to_string()], (0, 0)));
        assert!(
            warned.len() == 1 && warned[0].contains("the ZFS pool zroot (GUID 777) on vtbd0p3.eli of disk vtbd0 isn't imported: nothing in it is in the backup"),
            "{warned:?}"
        );
    }

    /// The zroot imported is the left-out disk's; the one inside GELI on the
    /// disk that stays is an old one.  Load doesn't refuse the dump for that,
    /// as it doesn't with both disks in it, and the dump says it isn't in the
    /// backup.
    #[test]
    fn an_old_namesake_on_geli_of_an_imported_left_out_pool_is_said() {
        let (t, r) = two_zroots();
        let r = r
            .with("mount -p", "/dev/vtbd0p2\t/\tufs\trw\t1 1\nzroot/usr/home\t/usr/home\tzfs\trw\t0 0\n")
            .with("zpool get -H -p -o property,value,source all zroot", "guid\t700\t-\n")
            .with("zpool status -P", &zroot_on("vtbd1p1"));
        let (mounts, labels, tools, warned) = zroot_kept(&t, r);
        assert_eq!(mounts, ["/"]);
        assert_eq!((labels, tools), (vec![], (0, 0)));
        assert!(warned.len() == 1 && warned[0].contains("vtbd0p3.eli has the labels of a pool zroot (GUID 777)"), "{warned:?}");
        assert!(!warned[0].contains("refuses"), "{warned:?}");
    }

    /// The pool of that name is the left-out disk's: left out as before, with
    /// its mounts and without a word, also with a cache, log or special device
    /// on the disk that stays, or half a mirror on a disk that is failing
    /// (vtbd2: diskinfo has no answer), which is none of the dump's either.
    #[test]
    fn a_left_out_pool_stays_out() {
        let on = zroot_on("vtbd1p1");
        let with = |class: &str| on.replace("\n\nerrors", &format!("\n\t{class}\n\t  /dev/vtbd0p2   ONLINE       0     0     0\n\nerrors"));
        let failing = on.replace("\n\nerrors", "\n\t  /dev/vtbd2p1   FAULTED      0     0     0\n\nerrors");
        for status in [on.clone(), with("cache"), with("logs"), with("special"), failing] {
            let (t, r) = two_zroots();
            t.file("/dev/vtbd0p3.eli", probe::ufs::sample::image(""));
            let geom = r.answers["sysctl -n kern.geom.conftxt"].clone() + "0 DISK vtbd2 4194304 512 hd 16 sc 63\n1 PART vtbd2p1 4152832 512 i 1 o 20480 ty freebsd-zfs xs GPT\n";
            let r = r
                .with("sysctl -n kern.disks", "vtbd2 vtbd1 vtbd0")
                .with("sysctl -n kern.geom.conftxt", &geom)
                .with("diskinfo /dev/vtbd0p3.eli", "/dev/vtbd0p3.eli\t4096\t131072\t32\n")
                .with("mount -p", "/dev/vtbd0p3.eli\t/\tufs\trw\t1 1\nzroot/usr/home\t/usr/home\tzfs\trw\t0 0\n")
                .with("zpool status -P", &status);
            let (mounts, labels, tools, warned) = zroot_kept(&t, r);
            assert_eq!(mounts, ["/"], "{status}");
            assert_eq!((labels.len(), tools), (0, (0, 0)));
            assert_eq!(warned, Vec::<String>::new());
        }
    }

    /// A pool with devices both on a disk of the dump and on one left out:
    /// load refuses it for those the dump doesn't have, and the dump says so,
    /// by load's own word: a pool in GELI there or on a plain partition, a
    /// mirror's half or a log.  Nothing is said where load has them all: with
    /// both disks in the dump, or the pool exported and all its disks left out.
    #[test]
    fn a_pool_partly_on_a_left_out_disk_is_said() {
        let vdev = |path: &str| format!(r#""{path}": {{"name": "{path}", "vdev_type": "disk", "path": "{path}"}}"#);
        // The pool's data on DATA, its log on LOG; imported or not.
        let dump = |data: &[&str], log: &[&str], imported: bool, only: &[&str]| {
            let (t, r) = two_zroots();
            let join = |d: &[&str]| d.iter().map(|p| vdev(p)).collect::<Vec<_>>().join(", ");
            let json = format!(r#"{{"pools": {{"zroot": {{"vdevs": {{"zroot": {{"vdevs": {{{}}}}}}}, "logs": {{{}}}}}}}}}"#, join(data), join(log));
            let lines = |d: &[&str]| d.iter().map(|p| format!("\t  {p}   ONLINE  0 0 0\n")).collect::<String>();
            let text = format!("  pool: zroot\n state: ONLINE\nconfig:\n\n\tNAME STATE READ WRITE CKSUM\n\tzroot ONLINE 0 0 0\n{}\tlogs\n{}\nerrors: No known data errors\n", lines(data), lines(log));
            let mut r = r
                .with("mount -p", "/dev/vtbd0p2\t/\tufs\trw\t1 1\nzroot/usr/home\t/usr/home\tzfs\trw\t0 0\n")
                .with("zpool status -j --json-int -P zroot", &json)
                .with("zpool status -P", &text);
            if !imported {
                r = r
                    .with("mount -p", "/dev/vtbd0p2\t/\tufs\trw\t1 1\n")
                    .with("zpool list -H -o name", "")
                    .with("zpool status -P", "no pools available\n");
            }
            let sys = Sys::new(t.root(), Box::new(r), true);
            let os = crate::osrel::parse("ID=freebsd\nVERSION_ID=\"15.1\"\n");
            let only: Vec<String> = only.iter().map(ToString::to_string).collect();
            let v = freebsd::report_only(&sys, super::super::Family::FreeBsd, Some(&os), "x", &only);
            let marks: Vec<String> = v.arr_at(&["restore_refused"]).iter().filter_map(|m| m.get_str("text")).filter(|m| m.contains("left out of this dump")).map(str::to_string).collect();
            let l = crate::load::layout::Layout::from_json(v).unwrap();
            let Ok(crate::load::Parsed::Run(o)) = crate::load::parse_args(&["l.json".to_string()]) else { unreachable!() };
            let pairs = l.disks.iter().map(|d| (d.name.clone(), d.name.clone())).collect();
            let b = crate::load::commands::build(&l, &o, &crate::load::target::Mapping { pairs, ..Default::default() });
            let refused: Vec<String> = b.problems.into_iter().filter(|p| p.starts_with("ZFS vdev ")).collect();
            (marks, refused)
        };
        let (eli, p1) = ("/dev/vtbd0p3.eli", "/dev/vtbd1p1");
        let said = |vdev: &str, disk: &str| {
            (
                vec![format!("ZFS: the pool zroot is in this dump, but its {vdev} is on {disk}, left out of this dump: bko-holt load refuses this layout; dump with {disk} too, or, if the system can do without the pool, export it (`zpool export zroot`) and leave out every disk it is on (it isn't in the backup then); then back up again")],
                vec![format!("ZFS vdev {vdev} isn't a device the layout knows")],
            )
        };
        assert_eq!(dump(&[eli, p1], &[], true, &["vtbd0"]), said(p1, "vtbd1"));
        assert_eq!(dump(&[eli], &[p1], true, &["vtbd0"]), said(p1, "vtbd1"));
        // Its label on a plain partition of the disk kept.
        assert_eq!(dump(&[eli, p1], &[], true, &["vtbd1"]), said(eli, "vtbd0"));
        // All of it on the disk left out, inside GELI.
        assert_eq!(dump(&[eli], &[], true, &["vtbd1"]), said(eli, "vtbd0"));
        let none = (vec![], vec![]);
        assert_eq!(dump(&[eli, p1], &[], true, &[]), none);
        assert_eq!(dump(&[eli, p1], &[], true, &["vtbd0", "vtbd1"]), none);
        assert_eq!(dump(&[eli], &[], true, &["vtbd0"]), none);
        assert_eq!(dump(&[eli], &[], false, &["vtbd1"]), none);
    }

    /// BSD night Z, 2026-12-28: a pool with a device missing or a kind of
    /// device load doesn't make is said by the dump, while something can be
    /// done about it: refused (raidz, special), or made without (a mirror).
    #[test]
    fn a_pool_load_refuses_or_makes_smaller_is_said_by_the_dump() {
        let dump = |vdevs: &str, special: &str| {
            let (t, r) = two_zroots();
            let json = format!(r#"{{"pools": {{"zroot": {{"vdevs": {{"zroot": {{"vdevs": {{{vdevs}}}}}}}{special}}}}}}}"#);
            let r = r
                .with("mount -p", "/dev/vtbd0p2\t/\tufs\trw\t1 1\nzroot/usr/home\t/usr/home\tzfs\trw\t0 0\n")
                .with("zpool status -j --json-int -P zroot", &json);
            let sys = Sys::new(t.root(), Box::new(r), true);
            let os = crate::osrel::parse("ID=freebsd\nVERSION_ID=\"15.1\"\n");
            let v = freebsd::report_only(&sys, super::super::Family::FreeBsd, Some(&os), "x", &[]);
            let refused: Vec<String> = v.arr_at(&["restore_refused"]).iter().filter_map(|m| m.get_str("text")).filter(|m| m.contains("for its pool zroot")).map(str::to_string).collect();
            let without = sys.warnings().into_iter().filter(|w| w.contains("a restore makes")).collect::<Vec<_>>();
            (refused, without)
        };
        let here = r#""/dev/vtbd1p1": {"name": "/dev/vtbd1p1", "vdev_type": "disk", "path": "/dev/vtbd1p1"}"#;
        let gone = r#""5990407340329938835": {"name": "5990407340329938835", "vdev_type": "disk", "path": "5990407340329938835"}"#;
        let group = |ty: &str| format!(r#""{ty}-0": {{"name": "{ty}-0", "vdev_type": "{ty}", "vdevs": {{{here}, {gone}}}}}"#);
        assert_eq!(dump(here, ""), (vec![], vec![]));
        let (refused, without) = dump(&group("mirror"), "");
        assert_eq!(refused, Vec::<String>::new());
        assert!(without.len() == 1 && without[0].contains("5990407340329938835 of its mirror-0 was gone or empty"), "{without:?}");
        let (refused, without) = dump(&group("raidz"), "");
        assert_eq!(without, Vec::<String>::new());
        assert!(refused.len() == 1 && refused[0].starts_with("ZFS: bko-holt load refuses this layout, before it erases anything, for its pool zroot: ZFS vdev 5990407340329938835 isn't"), "{refused:?}");
        let (refused, _) = dump(here, r#", "special": {"/dev/vtbd0p3.eli": {"name": "/dev/vtbd0p3.eli", "vdev_type": "disk", "path": "/dev/vtbd0p3.eli"}}"#);
        assert!(refused.len() == 1 && refused[0].contains("ZFS pool zroot has special vdevs"), "{refused:?}");
    }

    /// The pool of a disk left out has no say in whether load refuses the
    /// dump, which has nothing of it (F5 of 904f1d11's review): an encrypted
    /// clone outside its encryption root, a `zpool status` or `zpool get`
    /// that fails.  With the disk in the dump, each is marked.
    #[test]
    fn a_left_out_pools_troubles_arent_marked() {
        const COLS: &str = "zfs list -H -p -t filesystem,volume -o name,type,used,available,referenced,mountpoint,canmount,mounted,encryption,encryptionroot,keyformat,keylocation,keystatus,origin,compression,recordsize,volsize,volblocksize,acltype,xattr,dnodesize,normalization,utf8only,casesensitivity,atime,relatime,copies";
        let report = |healthy: bool, only: &[&str]| {
            let (t, r) = freebsd_ufs_on_geli();
            let cfg = crate::json::parse(r#"{"name": "lane", "pool_guid": 700, "guid": 9, "state": 0}"#).unwrap();
            let mut img = vec![0u8; 8192 * 512];
            let vdev = probe::zfs::pack::vdev(img.len(), &cfg);
            img[..vdev.len()].copy_from_slice(&vdev);
            t.file("/dev/vtbd1", img);
            let row = |name: &str, root: &str| {
                format!("{name}\tfilesystem\t1\t1000\t96\tnone\ton\tno\taes-256-gcm\t{root}\tpassphrase\tprompt\tavailable\t-\tlz4\t131072\t-\t-\tposix\tsa\tauto\tnone\toff\tsensitive\ton\ton\t1\n")
            };
            let list = row("lane", "lane") + &row("lane/a", "lane/a") + &row("lane/clone", "lane/a");
            let mut r = r
                .with("sysctl -n kern.disks", "vtbd1 vtbd0")
                .with("diskinfo -v vtbd1", "vtbd1\n\t512         \t# sectorsize\n\t4194304     \t# mediasize in bytes (4.0M)\n")
                .with("zpool list -H -o name", "lane\n")
                .with(COLS, &list)
                .with_zfs_props("lane\tmountpoint\tnone\tlocal\n");
            if healthy {
                r = r
                    .with("zpool get -H -p -o property,value,source all lane", "guid\t700\t-\n")
                    .with("zpool status -j --json-int -P lane", r#"{"pools": {"lane": {"vdevs": {"lane": {"vdevs": {}}}}}}"#);
            }
            let sys = Sys::new(t.root(), Box::new(r), true);
            let only: Vec<String> = only.iter().map(ToString::to_string).collect();
            let v = freebsd::report_only(&sys, super::super::Family::FreeBsd, None, "x", &only);
            let zfs = |k: &str| v.arr_at(&["storage", "zfs", "tools", k]).len();
            let marks: Vec<String> =
                v.arr_at(&["restore_refused"]).iter().filter_map(|m| m.get_str("text")).filter(|m| m.contains("lane")).map(str::to_string).collect();
            let error = v.at(&["storage", "zfs", "tools", "error"]).is_some();
            (marks, (zfs("imported_pools"), zfs("datasets"), error))
        };
        let (marks, has) = report(true, &[]);
        assert!(marks.len() == 1 && marks[0].contains("lane/clone is encrypted with the key of lane/a"), "{marks:?}");
        assert_eq!(has, (1, 3, false));
        let (marks, has) = report(false, &[]);
        assert!(marks.len() == 3 && marks[0].contains("none of pool lane's settings") && marks[1].starts_with("zpool status lane failed"), "{marks:?}");
        assert_eq!(has, (1, 3, true));
        for healthy in [true, false] {
            assert_eq!(report(healthy, &["vtbd0"]), (vec![], (0, 0, false)), "healthy: {healthy}");
        }
    }

    /// cnames-3, end to end: a dump's fstab entries that name a partition
    /// by its /dev/gpt/ and /dev/ufs/ nodes as GEOM mangles them (GPT name
    /// ` my "lane" `, UFS volume name `my lane`) resolve to it; one
    /// with the white space GEOM trims doesn't.
    #[test]
    fn dump_resolves_glabel_mangled_fstab_specs() {
        let (t, r) = freebsd_ufs_on_geli();
        t.file(
            "/dev/vtbd1",
            one_part_disk(" my \"lane\" ", Some("my lane")),
        );
        t.file("/etc/fstab", "/dev/vtbd0p3.eli\t/\tufs\trw\t1\t1\n/dev/gpt/my%20%22lane%22\t/mnt/a\tufs\trw,noauto\t0\t0\n/dev/ufs/my%20lane\t/mnt/b\tufs\trw,noauto\t0\t0\n/dev/gpt/%20my%20%22lane%22%20\t/mnt/c\tufs\trw,noauto\t0\t0\n");
        let r = r.with("sysctl -n kern.disks", "vtbd1 vtbd0").with(
            "diskinfo -v vtbd1",
            "vtbd1\n\t512         \t# sectorsize\n\t4194304     \t# mediasize in bytes (4.0M)\n",
        );
        let sys = Sys::new(t.root(), Box::new(r), true);
        let v = freebsd::report(&sys, super::super::Family::FreeBsd, None, "x");
        let Some(Value::Arr(fstab)) = v.at(&["storage", "fstab"]) else {
            panic!("no fstab: {}", v.pretty());
        };
        let to = |file: &str| {
            fstab
                .iter()
                .find(|e| e.get("file").and_then(Value::as_str) == Some(file))
                .and_then(|e| e.get("resolves_to"))
                .and_then(Value::as_str)
                .map(str::to_string)
        };
        assert_eq!(to("/mnt/a").as_deref(), Some("vtbd1p1"), "{}", v.pretty());
        assert_eq!(to("/mnt/b").as_deref(), Some("vtbd1p1"));
        assert_eq!(to("/mnt/c"), None);
    }

    /// A FreeBSD whose `tunefs -p DEV` answers as the real one does: each
    /// line of its report is a warnx (sbin/tunefs/tunefs.c, `printfs`), so
    /// on stderr, and it exits 0.  The child runs through `RealRunner`, with
    /// the pipes the dump's own commands get.  /dev/vtbd0p3.eli has POSIX.1e
    /// ACLs on, any other device `NFSv4` ACLs (FreeBSD 15.1's lines).  The
    /// rest is the table's.
    struct TunefsOnStderr(crate::sys::FakeRunner);

    impl TunefsOnStderr {
        fn script(args: &[&str]) -> String {
            let (a, n) = if args.last() == Some(&"/dev/vtbd0p3.eli") {
                ("enabled", "disabled")
            } else {
                ("disabled", "enabled")
            };
            format!(
                "printf '%s\\n' \
                 'tunefs: POSIX.1e ACLs: (-a)                                {a}' \
                 'tunefs: NFSv4 ACLs: (-N)                                   {n}' \
                 'tunefs: MAC multilabel: (-l)                               disabled' \
                 'tunefs: soft updates: (-n)                                 enabled' \
                 'tunefs: volume label: (-L)                                 ' >&2"
            )
        }

        fn real() -> crate::sys::RealRunner {
            crate::sys::RealRunner {
                timeout: crate::sys::TIME_LIMIT,
            }
        }
    }

    impl crate::sys::Runner for TunefsOnStderr {
        fn run(&self, prog: &str, args: &[&str]) -> Option<String> {
            if prog != "tunefs" {
                return self.0.run(prog, args);
            }
            Self::real().run("sh", &["-c", &Self::script(args)])
        }

        fn run_both(&self, prog: &str, args: &[&str]) -> Option<(String, String)> {
            if prog != "tunefs" {
                return self.0.run_both(prog, args);
            }
            Self::real().run_both("sh", &["-c", &Self::script(args)])
        }
    }

    /// `freebsd_ufs_on_geli` with a second disk, vtbd1, whose one partition
    /// is a plain UFS.
    fn with_plain_ufs() -> (crate::testutil::Tree, crate::sys::FakeRunner) {
        let (t, r) = freebsd_ufs_on_geli();
        t.file("/dev/vtbd1", one_part_disk("data", Some("data")));
        let r = r.with("sysctl -n kern.disks", "vtbd1 vtbd0").with(
            "diskinfo -v vtbd1",
            "vtbd1\n\t512         \t# sectorsize\n\t4194304     \t# mediasize in bytes (4.0M)\n",
        );
        (t, r)
    }

    /// The `tunefs` records of a dump of `with_plain_ufs`: vtbd1p1's own,
    /// and vtbd0p3's in its geli record.
    fn tunefs_records(v: &Value) -> [Option<&Value>; 2] {
        let part = |name: &str| {
            v.at(&["storage", "disks"])
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|d| d.get("partitions").and_then(Value::as_array))
                .flatten()
                .find(|p| p.get("name").and_then(Value::as_str) == Some(name))
                .unwrap_or_else(|| panic!("no {name}: {}", v.pretty()))
        };
        [part("vtbd1p1").get("tunefs"), part("vtbd0p3").at(&["geli", "tunefs"])]
    }

    /// r2errors-1: UFS with ACLs turned on by tunefs, plain and inside GELI,
    /// is dumped with them on.  `load` replays `tunefs -a|-N enable` from
    /// these fields alone, and newfs has no option for either.
    #[test]
    fn audit_r2errors1_tunefs_acls_are_dumped() {
        let (t, r) = with_plain_ufs();
        let sys = Sys::new(t.root(), Box::new(TunefsOnStderr(r)), true);
        let v = freebsd::report(&sys, super::super::Family::FreeBsd, None, "x");
        let [plain, geli] = tunefs_records(&v).map(|r| r.map(Value::compact));
        assert_eq!(
            plain.as_deref(),
            Some(r#"{"-a":"disabled","-N":"enabled","-l":"disabled","-n":"enabled","-L":""}"#),
            "warnings {:?}",
            v.get("warnings")
        );
        assert_eq!(
            geli.as_deref(),
            Some(r#"{"-a":"enabled","-N":"disabled","-l":"disabled","-n":"enabled","-L":""}"#),
            "warnings {:?}",
            v.get("warnings")
        );
    }

    /// A tunefs that says it on standard output is read too.  One that says
    /// nothing readable, or fails, leaves no record, not an empty one that
    /// looks like an answer, and the dump warns.  Where no command runs
    /// there is nothing to warn of.
    #[test]
    fn a_tunefs_that_says_nothing_leaves_no_record() {
        let dump = |change: &dyn Fn(crate::sys::FakeRunner) -> crate::sys::FakeRunner| {
            let (t, r) = with_plain_ufs();
            let sys = Sys::new(t.root(), Box::new(change(r)), true);
            let v = freebsd::report(&sys, super::super::Family::FreeBsd, None, "x");
            let plain = tunefs_records(&v)[0].map(Value::compact);
            let warned: Vec<String> = sys
                .warnings()
                .into_iter()
                .filter(|w| w.contains("tunefs"))
                .collect();
            (plain, warned)
        };
        let cmd = "tunefs -p /dev/vtbd1p1";
        let line = "tunefs: NFSv4 ACLs: (-N)                                   enabled\n";
        assert_eq!(
            dump(&|r| r.with(cmd, line)),
            (Some(r#"{"-N":"enabled"}"#.to_string()), vec![])
        );
        let said = "/dev/vtbd1p1: `tunefs -p` gives nothing bko-holt can read: this UFS's settings aren't in the dump (whether ACLs are on, load then takes from its mount options, if it is mounted)";
        for (out, err) in [("", ""), ("", "tunefs: something else\n")] {
            assert_eq!(
                dump(&|r| r.with_stderr(cmd, err).with(cmd, out)),
                (None, vec![said.to_string()]),
                "{err:?}"
            );
        }
        for fails in [&(|r| r) as &dyn Fn(_) -> _, &|r: crate::sys::FakeRunner| {
            r.without("tunefs")
        }] {
            let (none, warned) = dump(fails);
            // (Without tunefs at all, the UFS on GELI's is said too.)
            assert!(none.is_none() && warned.contains(&said.to_string()), "{warned:?}");
        }
        let t = crate::testutil::Tree::new("tunefs-sysroot");
        let sys = Sys::sysroot(t.root(), true);
        assert_eq!(freebsd::tunefs_of(&sys, "/dev/vtbd1p1"), None);
        assert!(sys.warnings().is_empty(), "{:?}", sys.warnings());
    }

    /// `load` turns on the ACLs the dump has on, right after newfs, so before
    /// the mount and the restore: a plain UFS's (hardenedbsd15) and those of
    /// two on GELI.  None that are off.  A dump that doesn't say (the
    /// corpus's `"tunefs": {}`, or no record) goes by the options each was
    /// mounted with, and one that wasn't mounted gets a note.
    #[test]
    fn load_turns_ufs_acls_on_again() {
        use crate::load::Stage;
        const HARD: &str = include_str!("../../tests/corpus/hardenedbsd15/src.json");
        const GELI: &str = include_str!("../../tests/corpus/freebsd15-geli-ufs/src.json");
        const REPO: [&str; 6] = [
            "--repo",
            "/root/repo",
            "--password-file",
            "/root/pw",
            "--archiver",
            "/root/rustic-bko",
        ];
        let geli_args = [
            &[
                "--key-file",
                "vtbd0p3=/k/geli.pass",
                "--key-file",
                "vtbd0p3:1=/k/geli1.pass",
            ][..],
            &REPO,
        ]
        .concat();
        // The dump, its UFS's partitions with where their record is, and the
        // nodes load makes them on.
        type Case<'a> = (&'a str, &'a [&'a str], &'a [(&'a str, &'a [&'a str], &'a str)]);
        let cases: [Case<'_>; 2] = [
            (HARD, &REPO, &[("2", &[], "/dev/vtbd1p3")]),
            (
                GELI,
                &geli_args,
                &[
                    ("2", &["geli"], "/dev/vtbd1p3.eli"),
                    ("3", &["geli"], "/dev/vtbd1p4.eli"),
                ],
            ),
        ];
        // What load does with every UFS's record TUNEFS: the tunefs lines
        // on each node, and the notes about ACLs.
        let load_with = |(text, args, parts): Case<'_>, tunefs: Option<&str>, change: &dyn Fn(&mut Vec<Value>)| {
            let mut v = j(text);
            let Value::Arr(mounts) = at_mut(&mut v, &["storage", "mounts"]) else {
                unreachable!()
            };
            change(mounts);
            for (n, inside, _) in parts {
                let path = [&["storage", "disks", "0", "partitions", n][..], inside].concat();
                let rec = at_mut(&mut v, &path);
                match (tunefs, &mut *rec) {
                    (Some(t), rec) => put(rec, "tunefs", j(t)),
                    (None, Value::Obj(o)) => o.retain(|(k, _)| k != "tunefs"),
                    _ => unreachable!(),
                }
            }
            let b = plan(v, args);
            assert!(b.problems.is_empty(), "{:?}", b.problems);
            let format = stage(&b, Stage::Format);
            for s in [Stage::Partition, Stage::Assemble, Stage::Mount, Stage::Restore, Stage::Boot] {
                assert!(!stage(&b, s).iter().any(|c| c.contains("tunefs -")), "{s:?}");
            }
            let did: Vec<Vec<String>> = parts
                .iter()
                .map(|(_, _, dev)| {
                    let at = format
                        .iter()
                        .position(|c| c.starts_with("newfs ") && c.ends_with(&format!(" {dev}")))
                        .unwrap_or_else(|| panic!("no newfs of {dev}: {format:#?}"));
                    let after: Vec<String> = format[at + 1..]
                        .iter()
                        .take_while(|c| c.starts_with("tunefs "))
                        .cloned()
                        .collect();
                    // All of its tunefs lines are the ones right after newfs.
                    let all = format.iter().filter(|c| c.starts_with("tunefs ") && c.ends_with(dev));
                    assert_eq!(all.count(), after.len(), "{format:#?}");
                    after
                })
                .collect();
            let notes: Vec<String> = b.notes.into_iter().filter(|n| n.contains("ACLs")).collect();
            (did, notes)
        };
        let load = |case: Case<'_>, tunefs: Option<&str>| load_with(case, tunefs, &|_| {});
        let is_ufs = |m: &Value| m.str_at(&["fstype"]) == Some("ufs");
        let options = |o: &'static str| {
            move |mounts: &mut Vec<Value>| {
                for m in mounts.iter_mut().filter(|m| is_ufs(m)) {
                    put(m, "options", Value::from(o));
                }
            }
        };
        for case in cases {
            let devs: Vec<&str> = case.2.iter().map(|p| p.2).collect();
            let each = |cmd: &str| -> Vec<Vec<String>> {
                devs.iter().map(|d| vec![format!("{cmd} {d}")]).collect()
            };
            assert_eq!(
                load(case, Some(r#"{"-a": "enabled", "-N": "disabled", "-L": ""}"#)),
                (each("tunefs -a enable"), vec![])
            );
            assert_eq!(
                load(case, Some(r#"{"-a": "disabled", "-N": "enabled", "-L": ""}"#)),
                (each("tunefs -N enable"), vec![])
            );
            let none: Vec<Vec<String>> = vec![vec![]; devs.len()];
            assert_eq!(
                load(case, Some(r#"{"-a": "disabled", "-N": "disabled", "-L": ""}"#)),
                (none.clone(), vec![])
            );
            // What the dump's tunefs has wins over the mount options.
            for o in ["rw,acls", "rw,nfsv4acls"] {
                let off = r#"{"-a": "disabled", "-N": "disabled"}"#;
                assert_eq!(load_with(case, Some(off), &options(o)), (none.clone(), vec![]));
            }
            assert_eq!(
                load_with(case, Some(r#"{"-a": "enabled", "-N": "disabled"}"#), &options("rw,nfsv4acls")),
                (each("tunefs -a enable"), vec![])
            );
            for unknown in [Some("{}"), None] {
                // Mounted: its options say it (as FreeBSD 15.1 prints them).
                assert_eq!(load(case, unknown), (none.clone(), vec![]));
                assert_eq!(
                    load_with(case, unknown, &options("rw,acls")),
                    (each("tunefs -a enable"), vec![])
                );
                assert_eq!(
                    load_with(case, unknown, &options("rw,multilabel,nfsv4acls")),
                    (each("tunefs -N enable"), vec![])
                );
                // Listed twice, and shown by a nullfs, whose options aren't
                // the UFS's.
                let twice = |mounts: &mut Vec<Value>| {
                    for mut m in mounts.clone().into_iter().filter(is_ufs) {
                        put(&mut m, "target", Value::from("/again"));
                        put(&mut m, "options", Value::from("ro,acls"));
                        mounts.push(m.clone());
                        put(&mut m, "fstype", Value::from("nullfs"));
                        put(&mut m, "options", Value::from("ro,nfsv4acls"));
                        mounts.push(m);
                    }
                };
                assert_eq!(
                    load_with(case, unknown, &twice),
                    (each("tunefs -a enable"), vec![])
                );
                // Not mounted (a nullfs alone says nothing), or with both
                // kinds, which no UFS has: a note.
                for change in [
                    &(|m: &mut Vec<Value>| m.retain(|m| !is_ufs(m))) as &dyn Fn(&mut Vec<Value>),
                    &|mounts| {
                        for m in mounts.iter_mut().filter(|m| is_ufs(m)) {
                            put(m, "fstype", Value::from("nullfs"));
                            put(m, "options", Value::from("rw,acls"));
                        }
                    },
                    &options("rw,acls,nfsv4acls"),
                ] {
                    let (did, notes) = load_with(case, unknown, change);
                    assert_eq!((&did, notes.len()), (&none, devs.len()), "{notes:?}");
                    for (n, d) in notes.iter().zip(&devs) {
                        assert!(
                            n.contains("--through format")
                                && n.contains(&format!("`tunefs -a enable {d}`"))
                                && n.contains(&format!("`tunefs -N enable {d}`")),
                            "{n}"
                        );
                    }
                }
            }
        }
        // The one that is on, of two: each goes by its own mount.  The step
        // says where it comes from.
        let data_on = |mounts: &mut Vec<Value>| {
            let m = mounts.iter_mut().find(|m| m.str_at(&["target"]) == Some("/data"));
            put(m.unwrap(), "options", Value::from("rw,acls"));
        };
        assert_eq!(
            load_with(cases[1], Some("{}"), &data_on),
            (vec![vec![], vec!["tunefs -a enable /dev/vtbd1p4.eli".to_string()]], vec![])
        );
        let mut v = j(GELI);
        let Value::Arr(mounts) = at_mut(&mut v, &["storage", "mounts"]) else {
            unreachable!()
        };
        data_on(mounts);
        let b = plan(v, &geli_args);
        let whys: Vec<&str> = b
            .stage(Stage::Format)
            .iter()
            .filter(|c| c.argv.first().is_some_and(|a| a == "tunefs"))
            .filter_map(|c| c.why.as_deref())
            .collect();
        assert_eq!(whys, ["vtbd0p4.eli: POSIX.1e ACLs, which the options it was mounted with show (the dump has no tunefs settings)"]);
        // MAC multilabel and a volume label: newfs's words have both, and
        // tunefs says them again, which changes nothing.
        let said = r#""newfs": "newfs -O 2 -U "#;
        let labelled = HARD.replace(said, r#""newfs": "newfs -L x -O 2 -l -U "#);
        assert_ne!(labelled, HARD);
        let case = (labelled.as_str(), cases[0].1, cases[0].2);
        assert_eq!(
            load(case, Some(r#"{"-a": "disabled", "-N": "disabled", "-l": "enabled", "-L": "x"}"#)),
            (
                vec![vec![
                    "tunefs -l enable /dev/vtbd1p3".to_string(),
                    "tunefs -L x /dev/vtbd1p3".to_string(),
                ]],
                vec![]
            )
        );
        // An fstab line that turns them on itself, which load mounts with:
        // no tunefs and no note for its UFS, however it was mounted.
        for opt in ["acls", "nfsv4acls"] {
            let with_opt = |text: &str, file: &str| {
                let mut v = j(text);
                let Value::Arr(fstab) = at_mut(&mut v, &["storage", "fstab"]) else {
                    unreachable!()
                };
                let e = fstab.iter_mut().find(|e| e.str_at(&["file"]) == Some(file));
                put(e.unwrap(), "options", Value::from(format!("rw,{opt}").as_str()));
                let Value::Arr(mounts) = at_mut(&mut v, &["storage", "mounts"]) else {
                    unreachable!()
                };
                let m = mounts.iter_mut().find(|m| m.str_at(&["target"]) == Some(file));
                put(m.unwrap(), "options", Value::from(format!("rw,{opt}").as_str()));
                v
            };
            let quiet = |b: &crate::load::commands::Built| {
                assert!(!b.notes.iter().any(|n| n.contains("ACLs")), "{:?}", b.notes);
                let f = stage(b, Stage::Format);
                assert!(!f.iter().any(|c| c.starts_with("tunefs ")), "{f:?}");
            };
            let b = plan(with_opt(HARD, "/"), &REPO);
            quiet(&b);
            let mount = stage(&b, Stage::Mount);
            let with = format!("mount -t ufs -o rw,{opt} /dev/vtbd1p3 /mnt/bko-target");
            assert!(mount.contains(&with), "{mount:?}");
            quiet(&plan(with_opt(GELI, "/data"), &geli_args));
        }
    }

    #[test]
    fn dump_records_a_ufs_root_on_geli() {
        let (t, r) = freebsd_ufs_on_geli();
        let sys = Sys::new(t.root(), Box::new(r), true);
        let os = crate::osrel::parse("ID=freebsd\nVERSION_ID=\"15.1\"\n");
        let v = freebsd::report(
            &sys,
            super::super::Family::FreeBsd,
            Some(&os),
            "2026-11-14T00:00:00Z",
        );
        let p3 = v.at(&["storage", "disks", "0", "partitions", "2"]).unwrap();
        assert_eq!(
            p3.at(&["content", "type"]).and_then(Value::as_str),
            Some("geli")
        );
        let g = p3.get("geli").unwrap();
        assert_eq!(
            g.at(&["content", "type"]).and_then(Value::as_str),
            Some("ufs")
        );
        let mut rest = g.clone();
        if let Value::Obj(o) = &mut rest {
            o.retain(|(k, _)| k != "content");
        }
        assert_eq!(
            rest.compact(),
            concat!(
                r#"{"version":7,"flags":["BOOT","GELIBOOT","AUTORESIZE"],"flags_raw":"0x282","ealgo":"AES-XTS","ealgo_id":22,"keylen":256,"aalgo":null,"aalgo_id":0,"provsize":3124736,"sectorsize":4096,"keys":[0],"iterations":3031038,"#,
                r#""provider":"vtbd0p3.eli","attached":true,"onetime":false,"keyed_by":"passphrase","keyfiles":[],"newfs":"newfs -O 2 -U -a 32 -b 32768 -j -s 32 -t DEVICE","tunefs":{"-a":"disabled","-L":""}}"#
            )
        );
        assert_eq!(p3.get("snap_dir"), Some(&Value::Bool(true)));
        assert_eq!(p3.get("mounted_at"), Some(&Value::from(vec!["/"])));
        // fstab, mounts and swaps name the partition, marked eli; the swap
        // is onetime (its partition has no metadata).
        let fstab = v
            .at(&["storage", "fstab"])
            .and_then(Value::as_array)
            .unwrap();
        assert_eq!(
            fstab[0].get("resolves_to").and_then(Value::as_str),
            Some("vtbd0p3")
        );
        assert_eq!(fstab[0].get("eli"), Some(&Value::Bool(true)));
        assert_eq!(
            fstab[1].get("resolves_to").and_then(Value::as_str),
            Some("vtbd0p2")
        );
        assert_eq!(fstab[2].get("eli"), None);
        assert_eq!(
            v.at(&["storage", "mounts", "0", "device"])
                .and_then(Value::as_str),
            Some("vtbd0p3")
        );
        let sw = v.at(&["storage", "swaps", "0"]).unwrap();
        assert_eq!(
            (sw.get("device").and_then(Value::as_str), sw.get("onetime")),
            (Some("vtbd0p2"), Some(&Value::Bool(true)))
        );
        // No salt or master key bytes anywhere in it, and it plans.
        let text = v.pretty();
        assert!(
            !text.contains("SECRET") && !text.contains("ECRETK"),
            "{text}"
        );
        let l = Layout::from_json(v.clone()).unwrap();
        assert_eq!(
            l.content("vtbd0p3.eli")
                .and_then(|c| c.get("type"))
                .and_then(Value::as_str),
            Some("ufs")
        );
        // A key file in loader.conf: keyed by both; -P on rc.d/geli's flags: by the key file.
        t.file("/boot/loader.conf", "geli_vtbd0p3_keyfile0_load=\"YES\"\ngeli_vtbd0p3_keyfile0_type=\"vtbd0p3:geli_keyfile0\"\ngeli_vtbd0p3_keyfile0_name=\"/boot/keys/root.key\"\n");
        let (_, r) = freebsd_ufs_on_geli();
        let v = freebsd::report(
            &Sys::new(t.root(), Box::new(r), true),
            super::super::Family::FreeBsd,
            Some(&os),
            "2026-11-14T00:00:00Z",
        );
        let g = v
            .at(&["storage", "disks", "0", "partitions", "2", "geli"])
            .unwrap();
        assert_eq!(g.get("keyed_by").and_then(Value::as_str), Some("both"));
        assert_eq!(
            g.get("keyfiles"),
            Some(&Value::from(vec!["/boot/keys/root.key"]))
        );
        // Redacted for a bug report, the key file's path goes too, and it
        // still plans the same.
        let (rv, _) = crate::redact::redact(&v);
        assert!(!rv.compact().contains("root.key"), "{}", rv.compact());
        if let Err(e) = crate::bugreport::check_plan(&v.pretty()) {
            panic!("redaction: {e}");
        }
        // Not attached: the provider's name, and nothing inside.
        let (_, r) = freebsd_ufs_on_geli();
        let r = r.with("geli list", "");
        let v = freebsd::report(
            &Sys::new(t.root(), Box::new(r), true),
            super::super::Family::FreeBsd,
            None,
            "x",
        );
        let g = v
            .at(&["storage", "disks", "0", "partitions", "2", "geli"])
            .unwrap();
        assert_eq!(
            (
                g.get("attached"),
                g.get("content"),
                g.get("provider").and_then(Value::as_str)
            ),
            (
                Some(&Value::Bool(false)),
                Some(&Value::Null),
                Some("vtbd0p3.eli")
            )
        );
    }

    /// The same root and a labelled swap on a disk with 4096-byte sectors:
    /// GELI's metadata and the GEOM label start the last of those, not the
    /// last 512 bytes.  Both are found, and it plans.
    #[test]
    fn a_4kn_disk_is_dumped_as_a_512_byte_one_is() {
        use crate::parttable::build::{GptSpec, write_gpt};
        const SS: usize = 4096;
        let guid: Vec<String> = (1..=4)
            .map(|n| format!("bc000000-0000-4000-8000-00000000001{n}"))
            .collect();
        let mut img = vec![0u8; 2048 * SS];
        write_gpt(
            &mut img,
            SS,
            &GptSpec {
                disk_guid: &guid[0],
                parts: vec![
                    (ESP_T, &guid[1], 6, 99, 0, "efiboot0"),
                    (SWAP_T, &guid[2], 100, 255, 0, "swap"),
                    (UFS_T, &guid[3], 256, 2039, 0, "root0"),
                ],
            },
        );
        let label = &mut img[255 * SS..256 * SS];
        label[..12].copy_from_slice(b"GEOM::LABEL\0");
        label[16] = 2;
        label[20..25].copy_from_slice(b"swap0");
        label[36..44].copy_from_slice(&(156 * SS as u64).to_le_bytes());
        let provsize = 1784 * SS as u64;
        let sector =
            probe::geli::sample::sector(7, 0x282, 22, 256, 0, provsize, 4096, 1, 3_031_038, 0);
        img[2039 * SS..2039 * SS + 512].copy_from_slice(&sector);
        let (t, r) = freebsd_ufs_on_geli();
        t.file("/dev/vtbd0", &img);
        t.file(
            "/etc/fstab",
            "/dev/vtbd0p3.eli\t/\tufs\trw\t1\t1\n/dev/label/swap0\tnone\tswap\tsw\t0\t0\n",
        );
        let r = r
            .with("diskinfo -v vtbd0", "vtbd0\n\t4096        \t# sectorsize\n\t8388608     \t# mediasize in bytes (8.0M)\n")
            .with("mount -p", "/dev/vtbd0p3.eli\t/\tufs\trw\t1 1\n")
            .with("swapctl -l", "Device:       1024-blocks      Used:\n/dev/label/swap0     620 0\n");
        let (v, b, lines) = freebsd::tests::dump_and_plan(&t, r);
        let p = |n: &str| v.at(&["storage", "disks", "0", "partitions", n]).unwrap();
        assert_eq!(p("1").get("glabel").and_then(Value::as_str), Some("swap0"));
        assert_eq!(
            p("2").at(&["content", "type"]).and_then(Value::as_str),
            Some("geli")
        );
        let g = p("2").get("geli").expect("a geli record");
        assert_eq!(g.get("provsize").and_then(Value::as_u64), Some(provsize));
        assert_eq!(
            g.at(&["content", "type"]).and_then(Value::as_str),
            Some("ufs")
        );
        for (list, i) in [("fstab", "1"), ("swaps", "0")] {
            let e = v.at(&["storage", list, i]).unwrap();
            assert_eq!(
                e.get("resolves_to")
                    .or_else(|| e.get("device"))
                    .and_then(Value::as_str),
                Some("vtbd0p2"),
                "{list}: {}",
                e.compact()
            );
        }
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        for want in [
            "Assemble: geli init -b -g -e AES-XTS -l 256 -s 4096 ",
            "Format: newfs -O 2 -U -a 32 -b 32768 -j -s 4 -t /dev/vtbd4p3.eli ",
            "Format: glabel label swap0 /dev/vtbd4p2 ",
        ] {
            assert!(
                lines.iter().any(|l| l.starts_with(want)),
                "{want:?} not in {lines:#?}"
            );
        }
    }

    /// An ESP that isn't mounted (GhostBSD's pc-sysinstall puts none in
    /// fstab) is kept as its bytes (`esp_image`), as the other systems'
    /// dumps keep theirs, so load writes it back with the table; a mounted
    /// one (bsdinstall's /boot/efi, in the backup) isn't, its record as
    /// before.
    #[test]
    fn dump_images_an_unmounted_esp_only() {
        // A FAT that fits p1's 60 sectors: one sector per FAT, 16 root
        // entries (so FAT12, as the probe counts its clusters).
        let mut fat = probe::fat::sample::fat16(60, 0x1a2b_3c4d, "EFISYS");
        fat[17..19].copy_from_slice(&16u16.to_le_bytes());
        fat[22..24].copy_from_slice(&1u16.to_le_bytes());
        for mounted in [true, false] {
            let (t, r) = freebsd_ufs_on_geli();
            // p1, the ESP: LBA 40-99.
            let mut img = std::fs::read(t.p("/dev/vtbd0")).unwrap();
            img[40 * 512..100 * 512].copy_from_slice(&fat);
            t.file("/dev/vtbd0", &img);
            let r = if mounted {
                r
            } else {
                t.file("/etc/fstab", "/dev/vtbd0p3.eli\t/\tufs\trw\t1\t1\n/dev/vtbd0p2.eli\tnone\tswap\tsw\t0\t0\n");
                r.with("mount -p", "/dev/vtbd0p3.eli\t/\tufs\trw\t1 1\n")
            };
            let sys = Sys::new(t.root(), Box::new(r), true);
            let v = freebsd::report(&sys, super::super::Family::FreeBsd, None, "x");
            let p = |i: &str| {
                v.at(&["storage", "disks", "0", "partitions", i])
                    .cloned()
                    .unwrap()
            };
            let p1 = p("0");
            assert_eq!(
                p1.at(&["content", "type"]).and_then(Value::as_str),
                Some("vfat")
            );
            for i in ["1", "2"] {
                assert!(p(i).get("esp_image").is_none(), "{i}");
            }
            if mounted {
                assert!(!v.pretty().contains("esp_image"), "{}", v.pretty());
                assert_eq!(
                    p1.get("mounted_at").and_then(Value::as_array).map(Vec::len),
                    Some(1)
                );
                continue;
            }
            assert_eq!(p1.get("esp_image_too_big"), None);
            let Some(Value::Arr(chunks)) = p1.get("esp_image") else {
                panic!("no esp_image: {}", p1.pretty());
            };
            // The chunks, where they were, are the partition's bytes.
            let mut back = vec![0u8; fat.len()];
            for c in chunks {
                let off = usize::try_from(c.get("offset").and_then(Value::as_u64).unwrap()).unwrap();
                let b = crate::bytes::unbase64(c.get("b64").and_then(Value::as_str).unwrap()).unwrap();
                back[off..off + b.len()].copy_from_slice(&b);
            }
            assert!(back == fat);
        }
    }

    /// A freebsd-boot partition whose read falls short (its last sectors are
    /// past the end of the image) is "unread", with why and no bytes, not
    /// the "empty" its zeros so far would make it.
    #[test]
    fn a_boot_partition_read_short_is_unread_not_empty() {
        use crate::parttable::build::{GptSpec, write_gpt};
        for (sectors, kind) in [(8192usize, "empty"), (8154, "unread")] {
            let (t, r) = freebsd_ufs_on_geli();
            let mut img = std::fs::read(t.p("/dev/vtbd0")).unwrap();
            write_gpt(
                &mut img,
                512,
                &GptSpec {
                    disk_guid: "bc000000-0000-4000-8000-000000000001",
                    parts: vec![
                        (ESP_T, "bc000000-0000-4000-8000-000000000002", 40, 99, 0, "efiboot0"),
                        (SWAP_T, "bc000000-0000-4000-8000-000000000003", 100, 2047, 0, "swap0"),
                        (UFS_T, "bc000000-0000-4000-8000-000000000004", 2048, 8150, 0, "root0"),
                        (freebsd::FREEBSD_BOOT, "bc000000-0000-4000-8000-000000000005", 8151, 8158, 0, "boot0"),
                    ],
                },
            );
            t.file("/dev/vtbd0", &img[..sectors * 512]);
            let sys = Sys::new(t.root(), Box::new(r), true);
            let v = freebsd::report(&sys, super::super::Family::FreeBsd, None, "x");
            let code = v
                .at(&["storage", "disks", "0", "partitions", "3", "boot_code"])
                .unwrap();
            assert_eq!(code.str_at(&["kind"]), Some(kind));
            assert_eq!(
                code.str_at(&["error"]),
                (kind == "unread").then_some("reading stopped at byte 1536 of 4096")
            );
            let warned = v
                .get("warnings")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .any(|w| w.starts_with("vtbd0p4: the dump has no copy of this partition's boot code"));
            assert_eq!(warned, kind == "unread", "{:?}", v.get("warnings"));
        }
    }

    /// Load of a FreeBSD dump whose ESP was kept as its bytes: the
    /// partition stage writes them with the table (write-table reads the
    /// layout's `esp_image`, its why says so, the ESP zeroed whole first),
    /// so the format stage makes no FAT there (a newfs_msdos would leave it
    /// empty) and nothing mounts it; the same dump with the ESP mounted
    /// formats and mounts it as before, its write-table no ESP's.
    #[test]
    fn an_imaged_esp_is_written_not_formatted() {
        use crate::load::Stage;
        let text = std::fs::read_to_string(format!(
            "{}/tests/corpus/freebsd15-geli/src.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let k = [
            "--key-file",
            "vtbd0p3=/k/geli.pass",
            "--repo",
            "/root/repo",
            "--password-file",
            "/root/pw",
            "--archiver",
            "/root/rustic-bko",
        ];
        let esp_fmt = |f: &[String]| {
            f.iter()
                .any(|x| x.starts_with("newfs_msdos") && x.contains("/dev/vtbd1p1"))
        };
        // write-table's why, in the partition stage: whether it writes an
        // imaged ESP (other/load.rs's imaged_esps).
        let table_why = |b: &crate::load::commands::Built| -> String {
            let w: Vec<&str> = b
                .stage(Stage::Partition)
                .iter()
                .filter(|c| c.argv.iter().any(|a| a.contains(" write-table ")))
                .filter_map(|c| c.why.as_deref())
                .collect();
            assert_eq!(w.len(), 1, "{w:?}");
            w[0].to_string()
        };
        let b = plan(j(&text), &k);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert!(esp_fmt(&stage(&b, Stage::Format)), "{:?}", stage(&b, Stage::Format));
        assert!(stage(&b, Stage::Mount).iter().any(|x| x.ends_with(" /mnt/bko-target/boot/efi")));
        let w = table_why(&b);
        assert!(!w.contains("ESP"), "{w}");
        // The ESP not mounted: not in mounts or fstab, imaged.
        let mut v = j(&text);
        let p1 = at_mut(&mut v, &["storage", "disks", "0", "partitions", "0"]);
        put(p1, "mounted_at", Value::Arr(vec![]));
        put(
            p1,
            "esp_image",
            j(r#"[{"offset": 0, "b64": "6zyQ"}, {"offset": 4096, "b64": "QlRY"}]"#),
        );
        for k in ["mounts", "fstab"] {
            let Value::Arr(a) = at_mut(&mut v, &["storage", k]) else {
                unreachable!()
            };
            let n = a.len();
            a.retain(|m| {
                m.get("target").or_else(|| m.get("file")).and_then(Value::as_str)
                    != Some("/boot/efi")
            });
            assert_eq!(a.len(), n - 1, "{k}");
        }
        let b = plan(v, &k);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let f = stage(&b, Stage::Format);
        assert!(!esp_fmt(&f), "{f:?}");
        assert!(!f.iter().any(|x| x.contains("vtbd1p1")), "{f:?}");
        assert!(
            b.notes
                .iter()
                .any(|n| n == "vtbd0p1: the ESP, written as the source's with the partition table"),
            "{:?}",
            b.notes
        );
        let m = stage(&b, Stage::Mount);
        assert!(!m.iter().any(|x| x.contains("boot/efi")), "{m:?}");
        assert_eq!(
            table_why(&b),
            "vtbd0 -> /dev/vtbd1: the source's table, GUIDs and boot code exactly, and the ESP vtbd0p1 as the source's bytes (zeroed whole, then its non-zero runs)"
        );
    }

    #[test]
    fn a_pool_on_geli_is_the_providers() {
        // The guest's pool: its vdev is vtbd0p3.eli, a member under that
        // name, and its record's content the label's.
        let (t, r) = freebsd_ufs_on_geli();
        let cfg = crate::json::parse(
            r#"{"version": 5000, "name": "zroot", "state": 0, "txg": 4, "pool_guid": 777, "hostname": "h", "top_guid": 1, "guid": 1,
                "vdev_children": 1, "vdev_tree": {"type": "disk", "id": 0, "guid": 1, "path": "/dev/vtbd0p3.eli", "whole_disk": 1, "ashift": 12}}"#,
        )
        .unwrap();
        t.file("/dev/vtbd0p3.eli", probe::zfs::pack::vdev(2 << 20, &cfg));
        let r = r.with(
            "diskinfo /dev/vtbd0p3.eli",
            "/dev/vtbd0p3.eli\t4096\t2097152\t512\n",
        );
        let v = freebsd::report(
            &Sys::new(t.root(), Box::new(r), true),
            super::super::Family::FreeBsd,
            None,
            "x",
        );
        assert_eq!(
            v.at(&["storage", "zfs", "pools_from_labels", "0", "member_devices"]),
            Some(&Value::from(vec!["vtbd0p3.eli"]))
        );
        assert_eq!(
            v.at(&[
                "storage",
                "disks",
                "0",
                "partitions",
                "2",
                "geli",
                "content",
                "type"
            ])
            .and_then(Value::as_str),
            Some("zfs_member")
        );
        assert_eq!(
            v.at(&[
                "storage",
                "disks",
                "0",
                "partitions",
                "2",
                "content",
                "type"
            ])
            .and_then(Value::as_str),
            Some("geli")
        );
    }

    /// `freebsd_ufs_on_geli` with a second disk, vtbd1 (`disk`, its image):
    /// GELI on `consumer` (all of it, or a partition), attached, with a UFS
    /// in the provider, which fstab mounts on /data.
    fn with_geli_data(
        t: &crate::testutil::Tree,
        r: crate::sys::FakeRunner,
        disk: Vec<u8>,
        consumer: &str,
    ) -> crate::sys::FakeRunner {
        let eli = format!("/dev/{consumer}.eli");
        t.file("/dev/vtbd1", disk)
            .file(&eli, probe::ufs::sample::image(""));
        // The fake's ESP holds no FAT: left unmounted here, so that the plan
        // has no problem but what the second disk brings.
        let without_esp = |text: &str| -> String {
            text.lines()
                .filter(|l| !l.contains("/boot/efi"))
                .map(|l| format!("{l}\n"))
                .collect()
        };
        let fstab = without_esp(&std::fs::read_to_string(t.p("/etc/fstab")).unwrap());
        t.file(
            "/etc/fstab",
            format!("{fstab}{eli}\t/data\tufs\trw\t2\t2\n"),
        );
        let list = format!(
            "{GUEST_LIST}\nGeom name: {consumer}.eli\nState: ACTIVE\nFlags: AUTORESIZE\nProviders:\n1. Name: {consumer}.eli\nConsumers:\n1. Name: {consumer}\n"
        );
        let mount = format!(
            "{}{eli}\t/data\tufs\trw\t2 2\n",
            without_esp(&r.answers["mount -p"])
        );
        r.with("sysctl -n kern.disks", "vtbd1 vtbd0")
            .with(
                "diskinfo -v vtbd1",
                "vtbd1\n\t512         \t# sectorsize\n\t4194304     \t# mediasize in bytes (4.0M)\n",
            )
            .with("geli list", &list)
            .with(&format!("diskinfo {eli}"), &format!("{eli}\t4096\t131072\t32\n"))
            .with(
                &format!("dumpfs -m {eli}"),
                &format!("# newfs command for {eli} ({eli})\nnewfs -O 2 -U -j -t {eli} \n"),
            )
            .with("mount -p", &mount)
    }

    /// The GELI metadata `geli init` leaves in the last of `bytes`.
    fn data_metadata(bytes: u64) -> Vec<u8> {
        probe::geli::sample::sector(7, 0x200, 22, 256, 0, bytes, 4096, 1, 3_031_038, 0)
    }

    /// Audit other-3: rc.d/geli's list is fstab's .eli lines (not swap, not
    /// noauto) and then `geli_devices` (rc.subr's `geli_make_list`), so a
    /// provider only fstab names is attached with its `geli_X_flags`' -k
    /// too: the dump records that key file, and load sets it.
    #[test]
    fn key_files_of_a_provider_only_fstab_lists() {
        let (t, r) = freebsd_ufs_on_geli();
        t.file("/etc/rc.conf", "geli_vtbd1p1_flags=\"-k /root/data.key\"\n");
        let mut disk = one_part_disk("", None);
        disk[8150 * 512..8151 * 512].copy_from_slice(&data_metadata(8111 * 512));
        let r = with_geli_data(&t, r, disk, "vtbd1p1");
        let (v, b, lines) = freebsd::tests::dump_and_plan(&t, r);
        let g = v
            .at(&["storage", "disks", "1", "partitions", "0", "geli"])
            .unwrap();
        // The fixture: attached, its UFS read.
        assert_eq!(g.get("attached"), Some(&Value::Bool(true)));
        assert_eq!(
            g.at(&["content", "type"]).and_then(Value::as_str),
            Some("ufs")
        );
        let setkey: Vec<&String> = lines.iter().filter(|l| l.contains("geli setkey")).collect();
        assert!(
            g.get("keyfiles") == Some(&Value::from(vec!["/root/data.key"]))
                && setkey
                    .iter()
                    .any(|l| l.contains("key-path /mnt/bko-target /root/data.key")),
            "rc.d/geli attaches vtbd1p1 with -k /root/data.key, but the dump says keyed_by {:?}, keyfiles {:?}, and load sets {setkey:?}; plan problems {:?}",
            g.get("keyed_by"),
            g.get("keyfiles"),
            b.problems
        );
    }

    /// Audit other-5: GELI on a whole disk (the handbook's `geli init
    /// /dev/ada1`; `newfs /dev/ada1.eli`) is recorded as a partition's is, so
    /// load makes the file system inside it, mounts that and sets the key
    /// file back.
    #[test]
    fn geli_on_a_whole_disk_is_recorded_and_remade() {
        let (t, r) = freebsd_ufs_on_geli();
        t.file(
            "/etc/rc.conf",
            "geli_devices=\"vtbd1\"\ngeli_vtbd1_flags=\"-k /root/ada1.key\"\n",
        );
        let mut disk = vec![0u8; 8192 * 512];
        disk[8191 * 512..].copy_from_slice(&data_metadata(8192 * 512));
        let r = with_geli_data(&t, r, disk, "vtbd1");
        let (v, b, lines) = freebsd::tests::dump_and_plan(&t, r);
        // The fixture: the disk is GELI's, with no partition table.
        assert_eq!(
            v.at(&["storage", "disks", "1", "content", "type"])
                .and_then(Value::as_str),
            Some("geli")
        );
        let has = |stage: &str, words: &[&str]| {
            lines
                .iter()
                .any(|l| l.starts_with(stage) && words.iter().all(|w| l.contains(w)))
        };
        let missing: Vec<&str> = [
            (
                "the disk's geli record",
                v.at(&["storage", "disks", "1", "geli"]).is_some(),
            ),
            (
                "newfs on the provider",
                has("Format: newfs ", &["/dev/vtbd5.eli"]),
            ),
            (
                "/data mounted from the provider",
                has("Mount: ", &["/dev/vtbd5.eli", "/mnt/bko-target/data"]),
            ),
            (
                "the key file set back",
                has("Boot: sh -c ", &["geli setkey", "key-path /mnt/bko-target /root/ada1.key"]),
            ),
        ]
        .into_iter()
        .filter_map(|(what, there)| (!there).then_some(what))
        .collect();
        let on_disk: Vec<&String> = lines.iter().filter(|l| l.contains("vtbd5")).collect();
        assert!(
            missing.is_empty(),
            "GELI on the whole of vtbd1 lacks {missing:?}; plan problems {:?}, notes {:?}, commands on the new disk {on_disk:#?}",
            b.problems,
            b.notes
        );
    }

    /// A dump by a bko-holt from before that, of the same system: what comes
    /// back empty is said before the wipe.
    #[test]
    fn an_older_dump_of_geli_on_a_whole_disk() {
        let (t, r) = freebsd_ufs_on_geli();
        let mut disk = vec![0u8; 8192 * 512];
        disk[8191 * 512..].copy_from_slice(&data_metadata(8192 * 512));
        let r = with_geli_data(&t, r, disk, "vtbd1");
        let (mut v, _, _) = freebsd::tests::dump_and_plan(&t, r);
        let Some(Value::Obj(d)) = v.at_mut(&["storage", "disks", "1"]) else {
            unreachable!()
        };
        d.retain(|(k, _)| k != "geli");
        let (b, _) = freebsd::tests::plan_of(&v, &[]);
        assert_eq!(b.problems.len(), 1, "{:#?}", b.problems);
        let said = &b.problems[0];
        assert!(said.starts_with("vtbd1: the dump is by an older bko-holt, which didn't tell what is in GELI on a whole disk, but"), "{said}");
        // Left out when asked: nothing is mounted at /data.
        let (b, lines) = freebsd::tests::plan_of(&v, &["--accept-empty", "vtbd1"]);
        assert!(b.problems.is_empty(), "{:#?}", b.problems);
        let on = |l: &&String| l.starts_with("Mount: ") && l.contains("/data");
        assert_eq!(lines.iter().filter(on).count(), 0, "{lines:#?}");
        assert!(b.notes.iter().any(|n| n.starts_with("--accept-empty: vtbd1 gets no filesystem")), "{:#?}", b.notes);
    }

    /// Bsd-night U, e02: fstab names the UFS inside GELI by its label
    /// (/dev/ufs/private): load mounted the provider's disk, not the
    /// provider, after the wipe.
    #[test]
    fn a_ufs_inside_geli_by_its_label() {
        let (t, r) = freebsd_ufs_on_geli();
        let mut disk = vec![0u8; 8192 * 512];
        disk[8191 * 512..].copy_from_slice(&data_metadata(8192 * 512));
        let r = with_geli_data(&t, r, disk, "vtbd1");
        let by_label = |s: &str| s.replace("/dev/vtbd1.eli\t/data", "/dev/ufs/private\t/data");
        let fstab = by_label(&std::fs::read_to_string(t.p("/etc/fstab")).unwrap());
        t.file("/etc/fstab", fstab);
        let mount = by_label(&r.answers["mount -p"]);
        let tree = concat!(
            "0 DISK vtbd1 4194304 512 hd 16 sc 63\n",
            "1 ELI vtbd1.eli 4190208 4096\n",
            "2 LABEL ufs/private 4190208 4096 i 0 o 0\n",
        );
        let r = r
            .with("mount -p", &mount)
            .with("sysctl -n kern.geom.conftxt", tree);
        let (v, _, lines) = freebsd::tests::dump_and_plan(&t, r);
        let want = "/dev/vtbd5.eli /mnt/bko-target/data";
        assert!(
            lines.iter().any(|l| l.contains("mount -t ufs") && l.contains(want)),
            "{lines:#?}"
        );
        assert_eq!(
            v.at(&["storage", "disks", "1", "geli", "content", "type"])
                .and_then(Value::as_str),
            Some("ufs")
        );
    }

    /// A UFS root on GELI and a swap mounted by the NVMe disk's other name
    /// (/dev/nvd0p3.eli for nda0p3.eli): the same dump as by its own, with
    /// .snap, and the swap on a partition with GELI metadata isn't onetime.
    #[test]
    fn a_geli_root_by_an_nvme_disks_other_name() {
        let (t, r) = freebsd_ufs_on_geli();
        for n in ["vtbd0", "vtbd0p3.eli"] {
            let dev = t.root().join("dev");
            std::fs::rename(dev.join(n), dev.join(n.replace("vtbd", "nda"))).unwrap();
        }
        for p in ["p2", "p3"] {
            t.symlink(&format!("/dev/nvd0{p}"), &format!("nda0{p}"));
        }
        let own = |s: &str| s.replace("vtbd", "nda");
        let mut fake = crate::sys::FakeRunner::default();
        for (k, v) in &r.answers {
            fake.answers.insert(own(k), own(v));
        }
        for (k, v) in &r.errs {
            fake.errs.insert(own(k), own(v));
        }
        let fake = fake
            .with("mount -p", "/dev/nvd0p3.eli\t/\tufs\trw\t1 1\n")
            .with("swapctl -l", "Device:       1024-blocks      Used:\n/dev/nvd0p2.eli     971 0\n/dev/nvd0p3.eli     971 0\n");
        let sys = Sys::new(t.root(), Box::new(fake), true);
        let v = freebsd::report(&sys, super::super::Family::FreeBsd, None, "x");
        let p3 = v.at(&["storage", "disks", "0", "partitions", "2"]).unwrap();
        assert_eq!(p3.get("mounted_at"), Some(&Value::from(vec!["/"])));
        assert_eq!(p3.get("snap_dir"), Some(&Value::Bool(true)));
        let swaps: Vec<_> = v.arr_at(&["storage", "swaps"]).iter().collect();
        let of = |k: &str| swaps.iter().map(|s| s.get(k).cloned()).collect::<Vec<_>>();
        assert_eq!(of("device"), [Some("nda0p2".into()), Some("nda0p3".into())]);
        assert_eq!(of("onetime"), [Some(Value::Bool(true)), Some(Value::Bool(false))]);
    }

    #[test]
    fn resolve_eli_names() {
        let (t, r) = freebsd_ufs_on_geli();
        let sys = Sys::new(t.root(), Box::new(r), true);
        let d = freebsd::disks(&sys);
        let src = super::super::open(&sys, &d[0]).unwrap();
        let (_, found) =
            super::super::read_disk(&src, &d[0], &|n, t| freebsd::part_name("vtbd0", n, t));
        let seen = vec![(d[0].clone(), found, vec![])];
        for (spec, want) in [
            ("/dev/vtbd0p3.eli", Some("vtbd0p3")),
            ("/dev/gpt/root0.eli", Some("vtbd0p3")),
            ("/dev/gpt/swap0.eli", Some("vtbd0p2")),
            ("/dev/vtbd0p2.eli", Some("vtbd0p2")),
            ("/dev/vtbd0p9.eli", None),
            ("vtbd0p3.eli", None),
        ] {
            assert_eq!(freebsd::resolve(spec, &seen).as_deref(), want, "{spec}");
        }
        let sw = mark_swap(Obj::new().build(), "/dev/vtbd0p3.eli", &seen);
        assert_eq!(sw.get("onetime"), Some(&Value::Bool(false)));
        assert_eq!(mark(Obj::new().build(), "/dev/vtbd0p3").get("eli"), None);
    }

    /// machdep.bootmethod says UEFI or BIOS; without its answer (no such
    /// sysctl, or no sysctl) the firmware is unknown, with a warning, never
    /// bios (`other::firmware_unknown`).
    #[test]
    fn firmware_unknown_without_bootmethod() {
        let mode = |r: crate::sys::FakeRunner| {
            let (t, _) = freebsd_ufs_on_geli();
            let v = freebsd::report(
                &Sys::new(t.root(), Box::new(r), true),
                super::super::Family::FreeBsd,
                None,
                "x",
            );
            let w: Vec<String> = v
                .get("warnings")
                .and_then(Value::as_array)
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .filter(|w| w.contains("firmware"))
                .map(str::to_string)
                .collect();
            (
                v.at(&["firmware", "mode"])
                    .and_then(Value::as_str)
                    .unwrap()
                    .to_string(),
                v.at(&["boot", "loader", "firmware"])
                    .and_then(Value::as_str)
                    .unwrap()
                    .to_string(),
                w,
            )
        };
        assert_eq!(
            mode(freebsd_ufs_on_geli().1),
            ("uefi".into(), "uefi".into(), vec![])
        );
        assert_eq!(
            mode(
                freebsd_ufs_on_geli()
                    .1
                    .with("sysctl -n machdep.bootmethod", "BIOS\n")
            ),
            ("bios".into(), "bios".into(), vec![])
        );
        let mut r = freebsd_ufs_on_geli().1;
        r.answers.remove("sysctl -n machdep.bootmethod");
        let unknown = |why: &str| {
            (
                "unknown".to_string(),
                "unknown".to_string(),
                vec![format!(
                    "the firmware mode (UEFI or BIOS) can't be told: {why}; the dump says unknown, and bko-holt load refuses it"
                )],
            )
        };
        assert_eq!(mode(r), unknown("`sysctl -n machdep.bootmethod` failed"));
        assert_eq!(
            mode(freebsd_ufs_on_geli().1.without("sysctl")),
            unknown("sysctl isn't installed")
        );
        assert_eq!(
            mode(
                freebsd_ufs_on_geli()
                    .1
                    .with("sysctl -n machdep.bootmethod", "OpenFirmware\n")
            ),
            unknown("`sysctl -n machdep.bootmethod` says \"openfirmware\"")
        );
    }

    // ---- load: plans of FreeBSD layouts on GELI --------------------------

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

    pub(crate) fn put(v: &mut Value, key: &str, x: Value) {
        let Value::Obj(o) = v else {
            panic!("not an object")
        };
        match o.iter_mut().find(|(k, _)| k == key) {
            Some(slot) => slot.1 = x,
            None => o.push((key.to_string(), x)),
        }
    }

    fn j(t: &str) -> Value {
        crate::json::parse(t).unwrap()
    }

    /// The probe's content of the freebsd15-geli guest's provider.
    const GUEST_CONTENT: &str = r#"{"type":"geli","usage":"crypto","uuid":null,"label":null,"version":"7","flags":["BOOT","GELIBOOT","AUTORESIZE"],"flags_raw":"0x282","ealgo":"AES-XTS","ealgo_id":22,"keylen":256,"aalgo":null,"aalgo_id":0,"provsize":14757658624,"sectorsize":4096,"keys":[0],"iterations":3031038}"#;

    /// freebsd15's dump made the freebsd15-geli guest's: its pool on
    /// vtbd0p3.eli, with `change` made to vtbd0p3's geli record.
    fn zfs_on_geli(change: impl Fn(&mut Value)) -> Value {
        let text = std::fs::read_to_string(format!(
            "{}/tests/corpus/freebsd15/src.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let mut v = j(&text.replace("\"/dev/vtbd0p3\"", "\"/dev/vtbd0p3.eli\""));
        let p3 = at_mut(&mut v, &["storage", "disks", "0", "partitions", "2"]);
        let zfs = p3.get("content").cloned().unwrap();
        let mut rec = j(GUEST_CONTENT);
        let Value::Obj(o) = &mut rec else {
            unreachable!()
        };
        o.retain(|(k, _)| !["type", "usage", "uuid", "label"].contains(&k.as_str()));
        put(&mut rec, "version", Value::from(7u64));
        for (k, x) in [
            ("provider", Value::from("vtbd0p3.eli")),
            ("attached", Value::Bool(true)),
            ("onetime", Value::Bool(false)),
            ("content", zfs),
            ("keyed_by", Value::from("passphrase")),
            ("keyfiles", Value::Arr(vec![])),
        ] {
            put(&mut rec, k, x);
        }
        change(&mut rec);
        put(p3, "content", j(GUEST_CONTENT));
        put(p3, "geli", rec);
        v
    }

    /// The same disk with UFS as / on vtbd0p3.eli (no pool), and fstab's
    /// swap onetime on vtbd0p2.eli.
    pub(crate) fn ufs_on_geli(change: impl Fn(&mut Value)) -> Value {
        let mut v = zfs_on_geli(|r| {
            put(
                r,
                "content",
                j(
                    r#"{"type":"ufs","usage":"filesystem","uuid":"6a1b2c3d01020304","label":null,"version":"2"}"#,
                ),
            );
            put(r, "newfs", Value::from("newfs -O 2 -U -j -t DEVICE"));
            change(r);
        });
        put(
            at_mut(&mut v, &["storage"]),
            "zfs",
            j(r#"{"pools_from_labels": [], "zpool_cache": null, "tools": null}"#),
        );
        put(
            at_mut(&mut v, &["storage"]),
            "fstab",
            j(
                r#"[{"spec": "/dev/vtbd0p3.eli", "file": "/", "type": "ufs", "options": "rw", "freq": 1, "passno": 1, "resolves_to": "vtbd0p3", "eli": true},
                 {"spec": "/dev/vtbd0p2.eli", "file": "none", "type": "swap", "options": "sw", "freq": 0, "passno": 0, "resolves_to": "vtbd0p2", "eli": true}]"#,
            ),
        );
        v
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
                pairs: vec![("vtbd0".into(), "vtbd1".into())],
                ..Mapping::default()
            },
        )
    }

    fn stage(b: &crate::load::commands::Built, s: crate::load::Stage) -> Vec<String> {
        b.stage(s)
            .iter()
            .filter(|c| !c.is_note())
            .map(|c| {
                c.argv
                    .iter()
                    .map(|a| crate::load::shell_quote(a))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect()
    }

    /// The boot stage's setkey step: its index among the stage's commands
    /// that aren't notes (as `stage` lists them), and its script.
    fn setkey_script(b: &crate::load::commands::Built) -> (usize, String) {
        let cmds: Vec<&Cmd> = b
            .stage(crate::load::Stage::Boot)
            .iter()
            .filter(|c| !c.is_note())
            .collect();
        let i = cmds
            .iter()
            .position(|c| c.argv.get(2).is_some_and(|a| a.contains("geli setkey")))
            .unwrap_or_else(|| panic!("no setkey step: {cmds:#?}"));
        assert!(cmds[i].key_step, "{:?}", cmds[i]);
        assert_eq!(&cmds[i].argv[..2], ["sh", "-c"]);
        (i, cmds[i].argv[2].clone())
    }

    /// SCRIPT (`setkey_script`) resolves each of KEYS inside the target
    /// with `bko-holt key-path`, in order, then runs SETKEY with them.
    fn assert_setkey(script: &str, keys: &[&str], setkey: &str) {
        let mut at = 0;
        for (n, k) in keys.iter().enumerate() {
            let call = format!(
                "k{}=$(\"${{BKO_HOLT:-bko-holt}}\" key-path /mnt/bko-target {k}) || {{ s=$?; case $s in 3) echo ",
                n + 1
            );
            let i = script[at..]
                .find(&call)
                .unwrap_or_else(|| panic!("{call}: {script}"));
            at += i + call.len();
        }
        assert!(
            script.ends_with(&format!("exit $s; }}; {setkey}")),
            "{setkey}: {script}"
        );
    }

    #[test]
    fn root_pool_on_geli_attended() {
        use crate::load::Stage;
        let b = plan(zfs_on_geli(|_| {}), &[]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let a = stage(&b, Stage::Assemble);
        let pass = format!("{RUN_DIR}/keys/vtbd0p3.pass");
        assert!(
            a[0].starts_with("sh -c 'umask 077; mkdir -p ")
                && a[0].contains("stty -echo </dev/tty")
                && a[0].ends_with(&format!("> {pass}'")),
            "{}",
            a[0]
        );
        assert_eq!(
            a[1],
            format!(
                "geli init -b -g -e AES-XTS -l 256 -s 4096 -i 3031038 -V 7 -J {pass} -B none /dev/vtbd1p3"
            )
        );
        assert_eq!(a[2], format!("geli attach -j {pass} /dev/vtbd1p3"));
        assert_eq!(a[3], format!("rm -f {pass}"));
        assert!(a[4].contains(" zroot /dev/vtbd1p3.eli;"), "{}", a[4]);
        assert!(
            b.stage(Stage::Assemble)[0]
                .why
                .as_deref()
                .unwrap()
                .starts_with("GELI on vtbd0p3: asks for the new passphrase, once")
        );
        assert!(
            b.notes
                .contains(&"GELI on vtbd0p3: --key-file takes vtbd0p3, gpt/zfs0".to_string()),
            "{:?}",
            b.notes
        );
        assert!(
            b.made
                .contains(&("vtbd0p3.eli".to_string(), "/dev/vtbd1p3.eli".to_string()))
        );
        // Close: the pool's export, then the provider's detach.
        let c = stage(&b, Stage::Close);
        let (e, d) = (
            // (Each asks first whether it's there: close after a restart.)
            c.iter()
                .position(|x| x.contains("zpool list -H -o name zroot ") && x.ends_with("; zpool export zroot'"))
                .unwrap(),
            c.iter()
                .position(|x| x.contains("test -c /dev/vtbd1p3.eli ") && x.ends_with("; geli detach /dev/vtbd1p3.eli'"))
                .unwrap(),
        );
        assert!(e < d, "{c:?}");
        assert!(c.contains(&format!("rm -f {pass}")));
        // Boot: the metadata backup again for the new provider (D5).
        let bt = stage(&b, Stage::Boot);
        let bk = bt.iter().find(|x| x.contains("geli backup")).unwrap();
        for want in [
            "t=$(cd -P /mnt/bko-target && pwd -P) || exit 1; b=$(cd -P \"$t\"/var/backups 2>/dev/null && pwd -P) || ",
            // Its new name the source backup's GPT name, else the device's.
            "n0=vtbd1p3; ",
            "! ours \"$b\"/'\\''gpt_zfs0.eli'\\'' || n0='\\''gpt_zfs0'\\''; ",
            // Its old names, and its new one, which the source can't have had.
            "; do away \"$x\"; done; each 0 /dev/vtbd1p3 \"$s0\" \"$n0\" vtbd0p3 ",
            " . vtbd1p3; done; say; trap ",
        ] {
            assert!(bk.contains(want), "{want}: {bk}");
        }
        assert!(!bt.iter().any(|x| x.contains("setkey")));
    }

    /// Under --json nothing prompts (holt-json.md): no /dev/tty question
    /// is built, and the passphrase nobody gave is `key_needed`; the question
    /// is in the plan's keys either way.  Text mode asks as before.
    #[test]
    fn json_asks_no_passphrase_on_the_terminal() {
        use crate::load::Stage;
        use crate::load::codes::ProblemCode;
        let b = plan(zfs_on_geli(|_| {}), &["--json"]);
        let p = b.coded_problems();
        let k = p
            .iter()
            .find(|x| x.code == ProblemCode::KeyNeeded)
            .unwrap_or_else(|| panic!("{p:?}"));
        assert_eq!(
            k.text,
            "vtbd0p3: give its new GELI passphrase with --key-file vtbd0p3=FILE"
        );
        assert_eq!(
            (
                k.str_field("name"),
                k.str_field("group"),
                k.str_field("kind")
            ),
            (Some("vtbd0p3"), Some("vtbd0p3"), Some("geli"))
        );
        let a = stage(&b, Stage::Assemble);
        assert!(!a.iter().any(|x| x.contains("/dev/tty")), "{a:?}");
        assert_eq!(b.keys.len(), 1);
        let q = &b.keys[0];
        assert_eq!(
            (q.kind, q.unlock, q.given, q.max_bytes),
            ("geli", "passphrase", false, 255)
        );
        assert_eq!(
            (q.names.clone(), q.devices.clone(), q.provides.clone()),
            (
                vec!["vtbd0p3".to_string(), "gpt/zfs0".into()],
                vec!["vtbd0p3".to_string()],
                vec!["vtbd0p3.eli".to_string()]
            )
        );
        // Given, no problem; and text mode as before, the question asked.
        let b = plan(
            zfs_on_geli(|_| {}),
            &["--json", "--key-file", "gpt/zfs0=/k/0"],
        );
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert!(b.keys[0].given);
        let b = plan(zfs_on_geli(|_| {}), &[]);
        assert!(
            b.problems.is_empty() && stage(&b, Stage::Assemble)[0].contains("/dev/tty"),
            "{:?}",
            b.problems
        );
        assert_eq!(b.keys[0].unlock, "passphrase");
    }

    #[test]
    fn key_file_names_the_passphrase() {
        use crate::load::Stage;
        for name in ["vtbd0p3", "gpt/zfs0"] {
            let b = plan(
                zfs_on_geli(|_| {}),
                &["--key-file", &format!("{name}=/media/k/pass")],
            );
            assert!(b.problems.is_empty(), "{:?}", b.problems);
            let a = stage(&b, Stage::Assemble);
            assert_eq!(
                a[0],
                "geli init -b -g -e AES-XTS -l 256 -s 4096 -i 3031038 -V 7 -J /media/k/pass -B none /dev/vtbd1p3"
            );
            assert_eq!(a[1], "geli attach -j /media/k/pass /dev/vtbd1p3");
            assert!(
                !a.iter()
                    .any(|x| x.contains("/dev/tty") || x.contains(".pass")),
                "{a:?}"
            );
        }
    }

    #[test]
    fn key_slot_1_needs_its_key_file() {
        use crate::load::Stage;
        let two = |r: &mut Value| put(r, "keys", Value::from(vec![0u64, 1]));
        let b = plan(zfs_on_geli(two), &["--key-file", "vtbd0p3=/k0"]);
        assert_eq!(
            b.problems,
            vec![
                "vtbd0p3: the source's GELI key slot 1 is in use; give its passphrase with --key-file vtbd0p3:1=FILE, or the restored system loses that way in"
            ]
        );
        assert!(
            !stage(&b, Stage::Assemble)
                .iter()
                .any(|x| x.starts_with("geli"))
        );
        let b = plan(
            zfs_on_geli(two),
            &["--key-file", "vtbd0p3=/k0", "--key-file", "gpt/zfs0:1=/k1"],
        );
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let a = stage(&b, Stage::Assemble);
        assert_eq!(a[2], "geli setkey -n 1 -J /k1 /dev/vtbd1p3");
        assert!(
            b.notes
                .iter()
                .any(|n| n.ends_with("; key slot 1: vtbd0p3:1, gpt/zfs0:1")),
            "{:?}",
            b.notes
        );
        // Slot 1 alone: slot 0 goes once slot 1 is in.
        let b = plan(
            zfs_on_geli(|r| put(r, "keys", Value::from(vec![1u64]))),
            &["--key-file", "vtbd0p3:1=/k1"],
        );
        let a = stage(&b, Stage::Assemble);
        let i = a
            .iter()
            .position(|x| x == "geli setkey -n 1 -J /k1 /dev/vtbd1p3")
            .unwrap();
        assert_eq!(a[i + 1], "geli delkey -n 0 /dev/vtbd1p3");
    }

    #[test]
    fn authenticated_provider_is_written_through() {
        use crate::load::Stage;
        let b = plan(
            zfs_on_geli(|r| {
                put(r, "flags_raw", Value::from("0x52"));
                put(r, "aalgo_id", Value::from(18u64));
                put(r, "sectorsize", Value::from(512u64));
            }),
            &["--key-file", "vtbd0p3=/k"],
        );
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let a = stage(&b, Stage::Assemble);
        assert_eq!(
            a[0],
            "geli init -b -T -R -a HMAC/SHA256 -e AES-XTS -l 256 -s 512 -i 3031038 -V 7 -J /k -B none /dev/vtbd1p3"
        );
        assert!(
            a[2].starts_with("sh -c 'n=$(diskinfo /dev/vtbd1p3.eli | cut -f3);")
                && a[2].contains("dd if=/dev/zero of=/dev/vtbd1p3.eli bs=1m count=$m"),
            "{}",
            a[2]
        );
        let why = b.stage(Stage::Assemble)[2].why.clone().unwrap();
        assert!(why.starts_with("/dev/vtbd1p3.eli is authenticated (HMAC/SHA256): every sector's checksum is written once, all 14 GiB of it (about 2 min"), "{why}");
    }

    /// og2 2c5b84305ce2573f: a layout partition whose sectors in bytes don't
    /// fit in 64 bits overflowed in `providers`: a panic with overflow
    /// checks, and in a release build a wrapped size in the plan's text.
    /// Such a layout is refused before anything is worked out from it
    /// (layout.rs `impossible_numbers`), with the partition and the field
    /// named; one of 2^49 bytes is a provider of that size.
    #[test]
    fn og2_2c5b84305ce2573f_a_provider_size_past_u64() {
        let sized = |sectors: u64| {
            let mut v = zfs_on_geli(|r| {
                put(r, "flags_raw", Value::from("0x52"));
                put(r, "aalgo_id", Value::from(18u64));
                put(r, "sectorsize", Value::from(512u64));
            });
            let p3 = at_mut(&mut v, &["storage", "disks", "0", "partitions", "2"]);
            let end = p3.get_u64("start_lba").unwrap() + sectors - 1;
            put(p3, "sectors", Value::from(sectors));
            if sectors <= 1 << 40 {
                put(p3, "end_lba", Value::from(end));
            }
            Layout::from_json(v)
        };
        let why = sized(1 << 55).err().unwrap();
        assert!(
            why.starts_with("vtbd0p3: the layout gives sectors 36028797018963968, more than any device has"),
            "{why}"
        );
        assert_eq!(providers(&sized(1 << 40).unwrap())[0].size, 1 << 49);
    }

    #[test]
    fn what_this_rescue_geli_cannot_make_is_refused() {
        let cases: Vec<(Box<dyn Fn(&mut Value)>, &str)> = vec![
            (
                Box::new(|r| put(r, "version", Value::from(8u64))),
                "vtbd0p3: GELI metadata version 8; this rescue system's geli makes 7 and older",
            ),
            (
                Box::new(|r| put(r, "ealgo_id", Value::from(3u64))),
                "vtbd0p3: GELI encryption Blowfish-CBC (3) isn't one this rescue system's geli makes",
            ),
            (
                Box::new(|r| {
                    put(r, "flags_raw", Value::from("0x292"));
                    put(r, "aalgo_id", Value::from(6u64));
                }),
                "vtbd0p3: GELI authentication HMAC/MD5 (6) isn't one this rescue system's geli makes",
            ),
            (
                Box::new(|r| put(r, "sectorsize", Value::from(256u64))),
                "vtbd0p3: GELI's 256-byte sectors don't fit the target's 512-byte ones",
            ),
            (
                Box::new(|r| {
                    put(r, "keyed_by", Value::from("keyfile"));
                    put(r, "iterations", Value::from(-1i64));
                }),
                "vtbd0p3: a GELI key file unlocks it, and the dump doesn't say which (loader.conf, rc.conf); give it with --key-file vtbd0p3=FILE",
            ),
            // A keyed_by this holt doesn't know: refused, not made with a
            // temporary key that nothing replaces.
            (
                Box::new(|r| put(r, "keyed_by", Value::from("Both"))),
                "vtbd0p3: GELI keyed by \"Both\", which this bko-holt doesn't know (passphrase, keyfile, both), so it can't tell what unlocks the restored provider",
            ),
        ];
        for (change, want) in cases {
            let b = plan(zfs_on_geli(change), &[]);
            assert_eq!(b.problems, vec![want.to_string()]);
        }
    }

    /// The open stage (J14): each provider read back, then attached with
    /// the key assemble made it with, unless its .eli node is there; never
    /// `geli init`.  The pool on it is imported after.
    #[test]
    fn open_attaches_with_the_key_it_was_made_with() {
        use crate::load::Stage;
        let attach = |b: &crate::load::commands::Built| {
            let o = b.stage(Stage::Open);
            assert_eq!(
                o[0].check.as_ref().map(|(d, v)| (d.as_str(), v.get("type").and_then(Value::as_str))),
                Some(("/dev/vtbd1p3", Some("geli"))),
                "{o:?}"
            );
            let all: Vec<String> = o.iter().map(|c| c.argv.join(" ")).collect();
            assert!(!all.iter().any(|x| x.contains("geli init")), "{all:?}");
            let i = all.iter().position(|x| x.contains("geli attach")).unwrap();
            assert!(all.iter().position(|x| x.contains("zpool import")).unwrap() > i, "{all:?}");
            all[i].clone()
        };
        let b = plan(zfs_on_geli(|_| {}), &["--key-file", "vtbd0p3=/media/k/pass"]);
        assert_eq!(
            attach(&b),
            "sh -c [ -e /dev/vtbd1p3.eli ] || geli attach -j /media/k/pass /dev/vtbd1p3"
        );
        // Attended: geli asks on the terminal (text mode; --json needs the
        // key, key_needed).
        let b = plan(zfs_on_geli(|_| {}), &[]);
        assert_eq!(attach(&b), "sh -c [ -e /dev/vtbd1p3.eli ] || geli attach /dev/vtbd1p3");
        // A key file alone: load's temporary key, which a reboot loses
        // (status's key_lost).
        let b = plan(
            zfs_on_geli(|r: &mut Value| {
                put(r, "keyed_by", Value::from("keyfile"));
                put(r, "keyfiles", Value::from(vec!["/boot/keys/root.key"]));
                put(r, "iterations", Value::from(-1i64));
            }),
            &[],
        );
        let tmp = format!("{RUN_DIR}/keys/vtbd0p3.key");
        assert_eq!(
            attach(&b),
            format!("sh -c [ -e /dev/vtbd1p3.eli ] || geli attach -p -k {tmp} /dev/vtbd1p3")
        );
    }

    #[test]
    fn key_file_providers_get_the_restored_key_file() {
        use crate::load::Stage;
        let kf = |both: bool| {
            move |r: &mut Value| {
                put(
                    r,
                    "keyed_by",
                    Value::from(if both { "both" } else { "keyfile" }),
                );
                put(r, "keyfiles", Value::from(vec!["/boot/keys/root.key"]));
                if !both {
                    put(r, "iterations", Value::from(-1i64));
                }
            }
        };
        let tmp = format!("{RUN_DIR}/keys/vtbd0p3.key");
        // A key file alone: a temporary key until the restored one is in.
        let b = plan(ufs_on_geli(kf(false)), &[]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let a = stage(&b, Stage::Assemble);
        assert_eq!(
            a[1],
            format!("dd if=/dev/urandom of={tmp} bs=64 count=1 status=none")
        );
        assert_eq!(
            a[2],
            format!(
                "geli init -b -g -e AES-XTS -l 256 -s 4096 -V 7 -P -K {tmp} -B none /dev/vtbd1p3"
            )
        );
        assert_eq!(a[3], format!("geli attach -p -k {tmp} /dev/vtbd1p3"));
        let bt = stage(&b, Stage::Boot);
        let (i, script) = setkey_script(&b);
        assert_setkey(
            &script,
            &["/boot/keys/root.key"],
            "geli setkey -n 0 -K \"$k1\" -P /dev/vtbd1p3",
        );
        assert_eq!(bt[i + 1], format!("rm -f {tmp}"));
        // The key steps, then RUN_DIR/keys wiped (holt-json.md's open
        // question 25), then the rest: the metadata backup after it.
        assert_eq!(bt[i + 2], format!("rm -rf {RUN_DIR}/keys"));
        let backup = bt.iter().position(|x| x.contains("geli backup")).unwrap();
        assert!(i + 2 < backup, "{bt:?}");
        let cmds = b.stage(Stage::Boot);
        let wipe = cmds.iter().position(|c| c.wipes_keys).unwrap();
        assert!(cmds[..wipe].iter().filter(|c| !c.is_note()).all(|c| c.key_step), "{bt:?}");
        assert!(cmds[wipe + 1..].iter().all(|c| !c.key_step), "{bt:?}");
        // --key-file: the key file itself, and nothing to replace.
        let b = plan(
            ufs_on_geli(kf(false)),
            &["--key-file", "vtbd0p3=/media/root.key"],
        );
        let a = stage(&b, Stage::Assemble);
        assert_eq!(
            a[0],
            "geli init -b -g -e AES-XTS -l 256 -s 4096 -V 7 -P -K /media/root.key -B none /dev/vtbd1p3"
        );
        assert!(!stage(&b, Stage::Boot).iter().any(|x| x.contains("setkey")));
        // Both: the passphrase asked for in boot, with the source's cost.
        let b = plan(ufs_on_geli(kf(true)), &[]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert!(stage(&b, Stage::Assemble).contains(&format!(
            "geli init -b -g -e AES-XTS -l 256 -s 4096 -V 7 -P -K {tmp} -B none /dev/vtbd1p3"
        )));
        let bt = stage(&b, Stage::Boot);
        let (i, script) = setkey_script(&b);
        assert!(bt[i - 1].contains("stty -echo"), "{bt:?}");
        let pass = format!("{RUN_DIR}/keys/vtbd0p3.pass");
        assert_setkey(
            &script,
            &["/boot/keys/root.key"],
            &format!("geli setkey -n 0 -K \"$k1\" -i 3031038 -J {pass} /dev/vtbd1p3"),
        );
        assert_eq!(bt[i + 2], format!("rm -f {pass}"));
        let b = plan(ufs_on_geli(kf(true)), &["--key-file", "gpt/zfs0=/p"]);
        assert_setkey(
            &setkey_script(&b).1,
            &["/boot/keys/root.key"],
            "geli setkey -n 0 -K \"$k1\" -i 3031038 -J /p /dev/vtbd1p3",
        );
        assert_eq!((b.keys[0].unlock, b.keys[0].given), ("passphrase", true));
        // Both under --json: the passphrase is a question (keys, and
        // key_needed without --key-file), and no /dev/tty prompt is built.
        let b = plan(ufs_on_geli(kf(true)), &["--json"]);
        assert_eq!((b.keys[0].unlock, b.keys[0].given), ("passphrase", false));
        let p = b.coded_problems();
        assert_eq!(
            p.iter().map(|x| x.code).collect::<Vec<_>>(),
            [crate::load::codes::ProblemCode::KeyNeeded],
            "{p:?}"
        );
        let all: Vec<String> = [Stage::Assemble, Stage::Boot]
            .iter()
            .flat_map(|s| stage(&b, *s))
            .collect();
        assert!(!all.iter().any(|x| x.contains("/dev/tty")), "{all:?}");
        assert_setkey(
            &setkey_script(&b).1,
            &["/boot/keys/root.key"],
            &format!("geli setkey -n 0 -K \"$k1\" -i 3031038 -J {pass} /dev/vtbd1p3"),
        );
        let b = plan(
            ufs_on_geli(kf(true)),
            &["--json", "--key-file", "gpt/zfs0=/p"],
        );
        assert!(b.coded_problems().is_empty(), "{:?}", b.problems);
        assert_setkey(
            &setkey_script(&b).1,
            &["/boot/keys/root.key"],
            "geli setkey -n 0 -K \"$k1\" -i 3031038 -J /p /dev/vtbd1p3",
        );
        // A key file alone: nothing to ask, a temporary key.
        assert_eq!(
            plan(ufs_on_geli(kf(false)), &["--json"]).keys[0].unlock,
            "temporary"
        );
    }

    /// docs/design/geli-zfs-key-link.md: the boot stage's setkey step run
    /// by sh, with a fake bko-holt (`BKO_HOLT`, as exec gives a key step)
    /// and geli.  Each key file is resolved inside the target, in order,
    /// and setkey gets what `key-path` printed.  A refusal (3: no link on
    /// the path; 4: a link) or a `key-path` that can't run fails the step
    /// before setkey, saying why, what still opens the provider and how to
    /// go on; the temporary key's removal is the next step, so it stays.
    #[test]
    fn setkey_resolves_the_key_files_inside_the_target_under_sh() {
        let two = |both: bool| {
            move |r: &mut Value| {
                put(r, "keyed_by", Value::from(if both { "both" } else { "keyfile" }));
                put(r, "keyfiles", Value::from(vec!["/boot/keys/a.key", "/boot/keys/b.key"]));
                if !both {
                    put(r, "iterations", Value::from(-1i64));
                }
            }
        };
        let d = crate::testutil::TempDir::new("geli-setkey-sh");
        let bin = d.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let log = d.path().join("log");
        let fake = |name: &str, body: String| {
            let f = bin.join(name);
            std::fs::write(&f, format!("#!/bin/sh\n{body}\n")).unwrap();
            crate::testutil::executable(&f);
        };
        fake("geli", format!("echo \"geli $*\" >> {}", log.display()));
        // key-path T K: refuses B.key with $CODE, else prints T/r/K.
        fake(
            "holt",
            "[ \"$1\" = key-path ] || exit 9; case \"$3\" in /boot/keys/b.key) [ \"$CODE\" = 0 ] || { echo \"bko-holt key-path: $3: why\" >&2; exit \"$CODE\"; } ;; esac; echo \"$2/r$3\"".into(),
        );
        let run = |script: &str, holt: &str, code: u8| {
            let _ = std::fs::remove_file(&log);
            let o = std::process::Command::new("/bin/sh")
                .args(["-c", script])
                .env("BKO_HOLT", holt)
                .env("CODE", code.to_string())
                .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
                .output()
                .unwrap();
            (
                o.status.code(),
                String::from_utf8_lossy(&o.stderr).into_owned(),
                std::fs::read_to_string(&log).unwrap_or_default(),
            )
        };
        let holt = bin.join("holt").display().to_string();
        let tmp = format!("{RUN_DIR}/keys/vtbd0p3.key");
        for both in [false, true] {
            let given: &[&str] = if both { &["--key-file", "vtbd0p3=/p"] } else { &[] };
            let b = plan(ufs_on_geli(two(both)), given);
            assert!(b.problems.is_empty(), "{:?}", b.problems);
            let (i, script) = setkey_script(&b);
            let rest = if both { "-i 3031038 -J /p" } else { "-P" };
            assert_setkey(
                &script,
                &["/boot/keys/a.key", "/boot/keys/b.key"],
                &format!("geli setkey -n 0 -K \"$k1\" -K \"$k2\" {rest} /dev/vtbd1p3"),
            );
            // The temporary key goes only in the step after it.
            assert_eq!(stage(&b, crate::load::Stage::Boot)[i + 1], format!("rm -f {tmp}"));
            // Resolved: setkey takes the files key-path printed.
            let (code, err, geli) = run(&script, &holt, 0);
            assert_eq!(code, Some(0), "{err}");
            assert_eq!(
                geli,
                format!("geli setkey -n 0 -K /mnt/bko-target/r/boot/keys/a.key -K /mnt/bko-target/r/boot/keys/b.key {rest} /dev/vtbd1p3\n")
            );
            // Refused, no link (3) and a link (4): no setkey, and the text.
            for code in [3u8, 4] {
                let (c, err, geli) = run(&script, &holt, code);
                assert_eq!((c, geli.as_str()), (Some(i32::from(code)), ""), "{err}");
                assert!(
                    err.starts_with("bko-holt key-path: /boot/keys/b.key: why\nvtbd0p3: GELI key slot 0 not set: bko-holt key-path refused the restored key file /boot/keys/b.key (above). Nothing was changed: the provider still opens only with the temporary key ")
                        && err.contains(&tmp),
                    "{both} {code}: {err}"
                );
                let go_on = match (code, both) {
                    (3, _) => "To go on, put /boot/keys/b.key back in the restored tree",
                    (_, true) => "--key-file gives a provider keyed by a passphrase and key files only its passphrase",
                    _ => "or start again from the format stage with --key-file vtbd0p3=FILE",
                };
                assert!(err.contains(go_on), "{both} {code}: {err}");
                // --key-file is a way on for a provider keyed by key files
                // alone, missing key file or link; never for one keyed by
                // both (it would give only the passphrase).
                assert_eq!(
                    err.contains("or start again from the format stage with --key-file vtbd0p3=FILE"),
                    !both,
                    "{both} {code}: {err}"
                );
                assert!(!err.contains("warning"), "{err}");
            }
            // key-path can't run (no bko-holt): that, with its status.
            let (c, err, geli) = run(&script, "/nonexistent/bko-holt", 0);
            assert_eq!((c, geli.as_str()), (Some(127), ""), "{err}");
            assert!(
                err.ends_with("vtbd0p3: bko-holt key-path (BKO_HOLT, else the bko-holt on PATH) could not be run, so GELI key slot 0 was not set and nothing was changed; exit status 127\n"),
                "{err}"
            );
        }
    }

    /// docs/design/geli-zfs-key-link.md: `key-path` reads a GELI key file
    /// as the restored loader and rc.d/geli do, a chroot at the target's
    /// root, never through the rescue system: bsdinstall's relative /boot
    /// -> bootpool/boot is followed into the target's boot pool, an
    /// absolute link from the target's root, `..` past / stays at it; a
    /// link into /dev (a raw key device the rescuer's /dev would answer)
    /// and a loop are refused with `REFUSED_LINK`.
    #[test]
    fn key_path_reads_geli_key_files_inside_the_target() {
        use crate::keylink::resolve;
        let t = crate::testutil::Tree::new("geli-key-path");
        let root = t.root().display().to_string();
        let at = |k: &str| {
            let p = resolve(&root, k, None).unwrap_or_else(|e| panic!("{k}: {e:?}"));
            format!("/{}", p.strip_prefix(t.root()).unwrap().display())
        };
        t.file("/bootpool/boot/encryption.key", "k")
            .symlink("/boot", "bootpool/boot");
        assert_eq!(at("/boot/encryption.key"), "/bootpool/boot/encryption.key");
        t.file("/root/geli.key", "k")
            .symlink("/etc/geli/abs.key", "/root/geli.key");
        assert_eq!(at("/etc/geli/abs.key"), "/root/geli.key");
        t.symlink("/etc/geli/up.key", "../../../../../root/geli.key");
        assert_eq!(at("/etc/geli/up.key"), "/root/geli.key");
        // The restored tree's /dev: an empty directory (the restore
        // doesn't bring back what is below it).
        t.dir("/dev");
        for (k, to, why) in [
            ("/etc/geli/dev.key", "/dev/da1", "under /dev, /proc, /sys or /run"),
            ("/etc/geli/loop.key", "/etc/geli/loop.key", "loops"),
        ] {
            t.symlink(k, to);
            let e = resolve(&root, k, None).unwrap_err();
            assert!(e.linked && e.text.contains(why), "{k}: {e:?}");
        }
        // A `:` is a name's, not crypttab's path:device.
        t.file("/etc/geli/a:b.key", "k");
        assert_eq!(at("/etc/geli/a:b.key"), "/etc/geli/a:b.key");
    }

    /// docs/design/geli-zfs-key-link.md: the dump records where a key
    /// file's link leads (`keyfile_links`, only for one with a link), and
    /// load refuses one the restore can't set key slot 0 from at plan
    /// time, before `geli init`: a link into /run, dangling, a loop, and a
    /// key file under /dev; not one into the target's own tree (bsdinstall's
    /// /boot), nor any with --key-file for a provider keyed by key files
    /// alone (no restored key file is used).
    #[test]
    fn a_geli_key_files_link_is_recorded_and_refused_in_the_plan() {
        let (t, r) = freebsd_ufs_on_geli();
        t.file("/boot/loader.conf", "geli_vtbd0p3_keyfile0_load=\"YES\"\ngeli_vtbd0p3_keyfile0_type=\"vtbd0p3:geli_keyfile0\"\ngeli_vtbd0p3_keyfile0_name=\"/boot/keys/root.key\"\ngeli_vtbd0p3_keyfile1_load=\"YES\"\ngeli_vtbd0p3_keyfile1_type=\"vtbd0p3:geli_keyfile1\"\ngeli_vtbd0p3_keyfile1_name=\"/boot/run.key\"\ngeli_vtbd0p3_keyfile2_load=\"YES\"\ngeli_vtbd0p3_keyfile2_type=\"vtbd0p3:geli_keyfile2\"\ngeli_vtbd0p3_keyfile2_name=\"/boot/plain.key\"\n");
        t.file("/bootpool/keys/root.key", "k")
            .symlink("/boot/keys", "../bootpool/keys")
            .symlink("/boot/run.key", "/run/geli/k")
            .file("/run/geli/k", "the dump system's")
            .file("/boot/plain.key", "k");
        let os = crate::osrel::parse("ID=freebsd\nVERSION_ID=\"15.1\"\n");
        let v = freebsd::report(
            &Sys::new(t.root(), Box::new(r), true),
            super::super::Family::FreeBsd,
            Some(&os),
            "x",
        );
        let g = v
            .at(&["storage", "disks", "0", "partitions", "2", "geli"])
            .unwrap()
            .clone();
        assert_eq!(
            g.get("keyfile_links").map(Value::compact).as_deref(),
            Some(
                r#"[{"key_file":"/boot/keys/root.key","key_file_resolved":"/bootpool/keys/root.key","key_file_regular":true},{"key_file":"/boot/run.key","key_file_resolved":"/run/geli/k","key_file_regular":false}]"#
            )
        );
        // Redacted for a bug report, the paths go too.
        let (rv, _) = crate::redact::redact(&v);
        assert!(!rv.compact().contains("root.key"), "{}", rv.compact());
        // The plan: the link into /run refused, nothing else.
        let refusal = |b: &crate::load::commands::Built| -> Vec<String> {
            b.problems
                .iter()
                .filter(|p| p.contains("GELI key file"))
                .cloned()
                .collect()
        };
        let b = plan(v.clone(), &[]);
        assert_eq!(
            refusal(&b),
            ["vtbd0p3: GELI key file /boot/run.key is a symbolic link to /run/geli/k, under /dev, /proc, /sys or /run, which the restore doesn't bring back: the restore can't set the provider's key slot 0 from it; --key-file gives a provider keyed by a passphrase and key files only its passphrase, so none covers it"]
        );
        // A dump made before keyfile_links: the boot stage refuses it.
        let mut old = v.clone();
        let Value::Obj(o) = at_mut(&mut old, &["storage", "disks", "0", "partitions", "2", "geli"]) else {
            unreachable!()
        };
        o.retain(|(k, _)| k != "keyfile_links");
        assert_eq!(refusal(&plan(old, &[])), Vec::<String>::new());
        // Keyed by key files alone: the same, else --key-file.
        let keyfile = |links: Value, keyfiles: Vec<&str>| {
            ufs_on_geli(move |r| {
                put(r, "keyed_by", Value::from("keyfile"));
                put(r, "iterations", Value::from(-1i64));
                put(r, "keyfiles", Value::from(keyfiles.clone()));
                put(r, "keyfile_links", links.clone());
            })
        };
        for (k, link, why) in [
            ("/etc/geli/k", r#"{"key_file":"/etc/geli/k","key_file_resolved":"/etc/geli/gone","key_file_regular":false}"#, "/etc/geli/k is a symbolic link to /etc/geli/gone, which wasn't a regular file when the dump was made (a dangling link, or a directory, FIFO or device)"),
            ("/etc/geli/k", r#"{"key_file":"/etc/geli/k","key_file_resolved":null,"key_file_regular":false}"#, "/etc/geli/k is a symbolic link that loops"),
            ("/dev/da1", "null", "/dev/da1 is under /dev, /proc, /sys or /run, which the restore doesn't bring back"),
        ] {
            let links = if link == "null" { Value::Arr(vec![]) } else { Value::Arr(vec![j(link)]) };
            let b = plan(keyfile(links.clone(), vec![k]), &[]);
            assert_eq!(
                refusal(&b),
                [format!("vtbd0p3: GELI key file {why}: the restore can't set the provider's key slot 0 from it; give --key-file vtbd0p3=FILE (the key the source's key file held)")]
            );
            // --key-file covers it: its key is the one asked for.
            let b = plan(keyfile(links, vec![k]), &["--key-file", "vtbd0p3=/media/k"]);
            assert!(b.problems.is_empty(), "{:?}", b.problems);
            assert_eq!((b.keys[0].unlock, b.keys[0].given), ("key_file_elsewhere", true), "{k}");
            assert!(!stage(&b, crate::load::Stage::Boot).iter().any(|x| x.contains("setkey")));
        }
        // A link into the target's own tree plans as a plain key file.
        let b = plan(
            keyfile(
                Value::Arr(vec![j(r#"{"key_file":"/boot/encryption.key","key_file_resolved":"/bootpool/boot/encryption.key","key_file_regular":true}"#)]),
                vec!["/boot/encryption.key"],
            ),
            &[],
        );
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert_eq!(b.keys[0].unlock, "temporary");
        assert_setkey(
            &setkey_script(&b).1,
            &["/boot/encryption.key"],
            "geli setkey -n 0 -K \"$k1\" -P /dev/vtbd1p3",
        );
    }

    /// `RustAudit1` HD3-01: a root pool on a provider keyed by both a
    /// passphrase and a key file (geli init -K /boot/geli.key), loaded under
    /// --json with no --key-file.  Its passphrase is a question (unlock
    /// "passphrase", `key_needed`), so the plan is refused before anything is
    /// written, and no stage builds a /dev/tty prompt: never a full restore
    /// whose boot can't ask, with the temporary key the provider's only one.
    #[test]
    fn json_both_needs_its_passphrase_before_anything_is_written() {
        use crate::load::Stage;
        use crate::load::codes::ProblemCode;
        let both = |r: &mut Value| {
            put(r, "keyed_by", Value::from("both"));
            put(r, "keyfiles", Value::from(vec!["/boot/geli.key"]));
        };
        let tty = |b: &crate::load::commands::Built| -> Vec<String> {
            Stage::ALL
                .iter()
                .flat_map(|s| stage(b, *s))
                .filter(|x| x.contains("/dev/tty"))
                .collect()
        };
        let tmp = format!("{RUN_DIR}/keys/vtbd0p3.key");
        let b = plan(zfs_on_geli(both), &["--json"]);
        assert_eq!(
            (b.keys[0].kind, b.keys[0].unlock, b.keys[0].given),
            ("geli", "passphrase", false),
            "{:?}",
            b.keys
        );
        let p = b.coded_problems();
        let k = p
            .iter()
            .find(|x| x.code == ProblemCode::KeyNeeded)
            .unwrap_or_else(|| panic!("{p:?}"));
        assert_eq!(
            k.text,
            "vtbd0p3: give its new GELI passphrase with --key-file vtbd0p3=FILE"
        );
        assert_eq!(
            (k.str_field("name"), k.str_field("kind")),
            (Some("vtbd0p3"), Some("geli"))
        );
        // A plan with problems runs no stage (exec): the temporary key is
        // never made, so never removed.
        assert!(!b.problems.is_empty());
        assert_eq!(tty(&b), Vec::<String>::new());
        // Given: no problem, and setkey takes it with the restored key file;
        // the temporary key goes only after that setkey.
        let b = plan(
            zfs_on_geli(both),
            &["--json", "--key-file", "vtbd0p3=/k/geli.pass"],
        );
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert_eq!((b.keys[0].unlock, b.keys[0].given), ("passphrase", true));
        assert_eq!(tty(&b), Vec::<String>::new());
        assert!(
            !stage(&b, Stage::Assemble)
                .iter()
                .any(|x| x.starts_with("rm") && x.contains(&tmp)),
            "{:?}",
            stage(&b, Stage::Assemble)
        );
        let bt = stage(&b, Stage::Boot);
        let (i, script) = setkey_script(&b);
        assert_setkey(
            &script,
            &["/boot/geli.key"],
            "geli setkey -n 0 -K \"$k1\" -i 3031038 -J /k/geli.pass /dev/vtbd1p3",
        );
        assert_eq!(bt[i + 1], format!("rm -f {tmp}"));
        // Text mode: attended, boot asks for it on the terminal, before setkey.
        let b = plan(zfs_on_geli(both), &[]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert_eq!(b.keys[0].unlock, "passphrase");
        let bt = stage(&b, Stage::Boot);
        let (i, script) = setkey_script(&b);
        assert!(bt[i - 1].contains("stty -echo </dev/tty"), "{bt:?}");
        assert_setkey(
            &script,
            &["/boot/geli.key"],
            &format!(
                "geli setkey -n 0 -K \"$k1\" -i 3031038 -J {RUN_DIR}/keys/vtbd0p3.pass /dev/vtbd1p3"
            ),
        );
    }

    /// geli.md load step 5 for bsdinstall's boot-pool layout (F11): the
    /// provider made with `geli init -B /boot/PROV.eli` and keyed by both,
    /// /boot a link into the boot pool.  The boot stage writes /boot's
    /// metadata backup again for the new provider, after setkey (the backup
    /// holds the key slots), through the link, removes the stale one, and
    /// never writes where /boot leads outside the target.
    #[test]
    fn boot_pool_layouts_boot_backup_is_written_again_after_setkey() {
        use crate::load::Stage;
        use std::os::unix::fs::PermissionsExt;
        let b = plan(
            zfs_on_geli(|r| {
                put(r, "keyed_by", Value::from("both"));
                put(r, "keyfiles", Value::from(vec!["/boot/encryption.key"]));
            }),
            &["--key-file", "vtbd0p3=/k/geli.pass"],
        );
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let bt = stage(&b, Stage::Boot);
        let (setkey, script) = setkey_script(&b);
        assert_setkey(
            &script,
            &["/boot/encryption.key"],
            "geli setkey -n 0 -K \"$k1\" -i 3031038 -J /k/geli.pass /dev/vtbd1p3",
        );
        let var = bt
            .iter()
            .position(|x| x.contains("/var/backups"))
            .unwrap_or_else(|| panic!("{bt:?}"));
        let boot = bt
            .iter()
            .position(|x| x.contains("\"$t\"/boot 2>/dev/null"))
            .unwrap_or_else(|| panic!("{bt:?}"));
        assert!(setkey < var && var < boot, "{bt:?}");
        // The script itself, run with a geli that writes its arguments.
        let script = b
            .stage(Stage::Boot)
            .iter()
            .find(|c| c.argv.get(2).is_some_and(|a| a.contains("\"$t\"/boot 2>/dev/null")))
            .map(|c| c.argv[2].clone())
            .unwrap();
        let tmp = crate::testutil::TempDir::new("geli-boot-backup");
        let bin = tmp.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("geli"), format!("#!/bin/sh\n{}", crate::other::flags::tests::GELI)).unwrap();
        crate::testutil::executable(bin.join("geli"));
        std::fs::write(bin.join("stat"), "#!/bin/sh\n[ \"$1 $2\" != \"-f %z\" ] || exec /usr/bin/stat -c %s \"$3\"\necho 0\n").unwrap();
        crate::testutil::executable(bin.join("stat"));
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
        let meta = tmp.path().join("run").display().to_string();
        let run = |t: &std::path::Path| {
            std::process::Command::new("sh")
                .arg("-c")
                .arg(
                    script
                        .replace("/mnt/bko-target", &t.display().to_string())
                        .replace(RUN_DIR, &meta),
                )
                .env("PATH", &path)
                .output()
                .unwrap()
        };
        // /boot a relative link into the boot pool, the stale backup there.
        let t = tmp.path().join("t");
        std::fs::create_dir_all(t.join("bootpool/boot")).unwrap();
        std::os::unix::fs::symlink("bootpool/boot", t.join("boot")).unwrap();
        std::fs::write(t.join("bootpool/boot/vtbd0p3.eli"), "old").unwrap();
        std::fs::set_permissions(t.join("bootpool/boot/vtbd0p3.eli"), std::fs::Permissions::from_mode(0o640)).unwrap();
        std::fs::write(t.join("bootpool/boot/other.eli"), "kept").unwrap();
        let o = run(&t);
        assert!(o.status.success(), "{o:?}");
        assert!(!t.join("bootpool/boot/vtbd0p3.eli").exists());
        let new = t.join("bootpool/boot/vtbd1p3.eli");
        assert_eq!(
            std::fs::read_to_string(&new).unwrap(),
            "/dev/vtbd1p3\n"
        );
        assert_eq!(std::fs::metadata(&new).unwrap().permissions().mode() & 0o777, 0o640);
        assert_eq!(std::fs::read_to_string(t.join("bootpool/boot/other.eli")).unwrap(), "kept");
        assert_eq!(std::fs::read_dir(t.join("bootpool/boot")).unwrap().count(), 2);
        // The source's backup under the partition's GPT name (geli init -B
        // on /dev/gpt/zfs0): rewritten under that name, nothing else.
        let t4 = tmp.path().join("t4");
        std::fs::create_dir_all(t4.join("bootpool/boot")).unwrap();
        std::os::unix::fs::symlink("bootpool/boot", t4.join("boot")).unwrap();
        std::fs::write(t4.join("bootpool/boot/gpt_zfs0.eli"), "old").unwrap();
        let o = run(&t4);
        assert!(o.status.success(), "{o:?}");
        assert_eq!(
            std::fs::read_to_string(t4.join("bootpool/boot/gpt_zfs0.eli")).unwrap(),
            "/dev/vtbd1p3\n"
        );
        assert_eq!(std::fs::read_dir(t4.join("bootpool/boot")).unwrap().count(), 1);
        // No backup of the source's there: nothing written.
        let t2 = tmp.path().join("t2");
        std::fs::create_dir_all(t2.join("boot")).unwrap();
        let o = run(&t2);
        assert!(o.status.success(), "{o:?}");
        assert_eq!(std::fs::read_dir(t2.join("boot")).unwrap().count(), 0);
        // /boot leading outside the target: left alone, said so.
        let t3 = tmp.path().join("t3");
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(&t3).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(outside.join("vtbd0p3.eli"), "rescuer's").unwrap();
        std::os::unix::fs::symlink(&outside, t3.join("boot")).unwrap();
        let o = run(&t3);
        assert!(o.status.success(), "{o:?}");
        assert!(String::from_utf8_lossy(&o.stderr).contains("warning: /boot is reached by a link that leads out of the restored system"), "{o:?}");
        assert_eq!(std::fs::read_to_string(outside.join("vtbd0p3.eli")).unwrap(), "rescuer's");
        assert!(!outside.join("vtbd1p3.eli").exists());
    }

    /// A mirror's backups, written again together: one provider's new
    /// name another's old one (names shifted by the rescuer's disk, or
    /// swapped), each provider still ends with its own fresh backup and
    /// no old one is left; a provider with none on the source gets none;
    /// when one provider's backup fails, every name stays as it was and
    /// the script fails.  The boot stage runs again (a rescue reboot, a
    /// retry): every case ends the same after a second run, and a failed
    /// run's retry ends as a run that never failed, also one stopped while
    /// writing a name over another provider's old one, or a failed run
    /// after that; a name kept leaves the directory's times alone.
    #[test]
    fn a_mirrors_backups_survive_shifted_and_swapped_names() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = crate::testutil::TempDir::new("geli-mirror-backup");
        let bin = tmp.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        // A geli that writes its device into the backup (a provider's
        // metadata as it is now), failing for the device $FAIL names.
        std::fs::write(
            bin.join("geli"),
            &format!("#!/bin/sh\n[ \"$1 $2\" != \"backup $FAIL\" ] || exit 1\n{}", crate::other::flags::tests::GELI),
        )
        .unwrap();
        crate::testutil::executable(bin.join("geli"));
        std::fs::write(bin.join("stat"), "#!/bin/sh\n[ \"$1 $2\" != \"-f %z\" ] || exec /usr/bin/stat -c %s \"$3\"\necho 0\n").unwrap();
        crate::testutil::executable(bin.join("stat"));
        // A dd that fails with $FAIL "dd" (a full disk).
        std::fs::write(
            bin.join("dd"),
            "#!/bin/sh\n[ \"$FAIL\" != dd ] || exit 1\nexec /usr/bin/dd \"$@\"\n",
        )
        .unwrap();
        crate::testutil::executable(bin.join("dd"));
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
        let meta = tmp.path().join("meta").display().to_string();
        let bk = |src: &str, dev: &str| Backup {
            src: src.into(),
            dev: format!("/dev/{dev}"),
            tgt: dev.into(),
            cands: vec![src.into()],
            labels: vec![],
        };
        // The script run once per entry of `fails` (each the device whose
        // backup fails in that run, or ""), in one directory.
        let runs = |name: &str, bs: &[Backup], have: &[&str], fails: &[&str]| {
            let d = tmp.path().join(name);
            std::fs::create_dir_all(&d).unwrap();
            // As geli init -B leaves them (a backup written over one
            // keeps its mode).
            for h in have {
                let x = d.join(format!("{h}.eli"));
                std::fs::write(&x, "old").unwrap();
                std::fs::set_permissions(&x, std::fs::Permissions::from_mode(0o600)).unwrap();
            }
            let mut ok = Vec::new();
            for fail in fails {
                let o = std::process::Command::new("sh")
                    .arg("-c")
                    .arg(format!("t={}; b={}; {}", d.parent().unwrap().display(), d.display(), backup_script(bs, &meta)))
                    .env("PATH", &path)
                    .env("FAIL", fail)
                    .output()
                    .unwrap();
                ok.push(o.status.success());
                // load's scratch directory never outlives a run.
                assert!(!std::path::Path::new(&meta).exists(), "{name}");
            }
            let mut l: Vec<(String, String)> = std::fs::read_dir(&d)
                .unwrap()
                .map(|e| {
                    let e = e.unwrap();
                    let m = e.metadata().unwrap().permissions().mode() & 0o777;
                    let c = std::fs::read_to_string(e.path()).unwrap();
                    (
                        e.file_name().to_string_lossy().to_string(),
                        format!("{} {m:o}", c.trim()),
                    )
                })
                .collect();
            l.sort();
            (ok, l)
        };
        let f = |v: &[(&str, &str)]| -> Vec<(String, String)> {
            v.iter().map(|(a, b)| ((*a).to_string(), (*b).to_string())).collect()
        };
        // Shifted: the rescuer is vtbd0, so vtbd0p4 -> vtbd1p4 -> vtbd2p4.
        let shift = [bk("vtbd0p4", "vtbd1p4"), bk("vtbd1p4", "vtbd2p4")];
        let both = f(&[
            ("other.eli", "old 600"),
            ("vtbd1p4.eli", "/dev/vtbd1p4 600"),
            ("vtbd2p4.eli", "/dev/vtbd2p4 600"),
        ]);
        let have = ["vtbd0p4", "vtbd1p4", "other"];
        assert_eq!(runs("shift", &shift, &have, &[""]), (vec![true], both.clone()));
        // Run again: vtbd1p4.eli is the first provider's new backup now,
        // not the second's old one.
        assert_eq!(runs("shift2", &shift, &have, &["", ""]), (vec![true, true], both.clone()));
        // The second provider's backup fails: nothing changes; the retry
        // ends as one run would have.
        assert_eq!(
            runs("shiftbad", &shift, &have, &["/dev/vtbd2p4"]),
            (
                vec![false],
                f(&[("other.eli", "old 600"), ("vtbd0p4.eli", "old 600"), ("vtbd1p4.eli", "old 600")])
            )
        );
        assert_eq!(
            runs("shiftretry", &shift, &have, &["/dev/vtbd2p4", "", ""]),
            (vec![false, true, true], both)
        );
        // Swapped: ada0p4 <-> ada1p4.
        let swap = [bk("ada0p4", "ada1p4"), bk("ada1p4", "ada0p4")];
        let swapped = f(&[("ada0p4.eli", "/dev/ada0p4 600"), ("ada1p4.eli", "/dev/ada1p4 600")]);
        assert_eq!(
            runs("swap", &swap, &["ada0p4", "ada1p4"], &["", ""]),
            (vec![true, true], swapped)
        );
        // The second provider had no backup on the source: still none,
        // also after a second run.
        assert_eq!(
            runs("one", &shift, &["vtbd0p4"], &["", ""]),
            (vec![true, true], f(&[("vtbd1p4.eli", "/dev/vtbd1p4 600")]))
        );
        // Only the second had one: vtbd1p4.eli is its old backup, the
        // first provider's new name.
        assert_eq!(
            runs("second", &shift, &["vtbd1p4"], &["", ""]),
            (vec![true, true], f(&[("vtbd2p4.eli", "/dev/vtbd2p4 600")]))
        );
        // No backups there at all: nothing written.
        assert_eq!(runs("none", &shift, &[], &["", ""]), (vec![true, true], vec![]));
        // A name kept (the source's device and the new one the same).
        let same = [bk("vtbd0p4", "vtbd0p4")];
        assert_eq!(
            runs("same", &same, &["vtbd0p4"], &["", ""]),
            (vec![true, true], f(&[("vtbd0p4.eli", "/dev/vtbd0p4 600")]))
        );
        // A run stopped between its renames (power lost): the first
        // provider's backup has the second's old name, the second's not
        // yet its new one.  The next run still knows the second had one.
        let d = tmp.path().join("stopped");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("vtbd1p4.eli"), "/dev/vtbd1p4\n").unwrap();
        std::fs::write(d.join(".bko-vtbd2p4012345678.eli"), "/dev/vtbd2p4\n").unwrap();
        std::fs::write(d.join(".bko-had"), "vtbd1p4012345678 0\nvtbd2p4012345678 0\n.vtbd1p4012345678 0\n").unwrap();
        for p in std::fs::read_dir(&d).unwrap() {
            std::fs::set_permissions(p.unwrap().path(), std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        assert_eq!(
            runs("stopped", &shift, &[], &[""]),
            (
                vec![true],
                f(&[("vtbd1p4.eli", "/dev/vtbd1p4 600"), ("vtbd2p4.eli", "/dev/vtbd2p4 600")])
            )
        );
        // The first write stopped part-way over a name the second provider
        // never had (vtbd1p4.eli left empty): the retry still gives it none.
        let one = f(&[("vtbd1p4.eli", "/dev/vtbd1p4 600")]);
        assert_eq!(runs("cutone", &shift, &["vtbd0p4"], &["dd", ""]), (vec![false, true], one.clone()));
        assert_eq!(runs("cutone2", &shift, &["vtbd0p4"], &["dd", "", ""]), (vec![false, true, true], one));
        // The same over the second's old backup, then a run whose backup
        // fails, then the retry: the second keeps its backup.
        let both = f(&[("vtbd1p4.eli", "/dev/vtbd1p4 600"), ("vtbd2p4.eli", "/dev/vtbd2p4 600")]);
        assert_eq!(
            runs("cutbad", &shift, &["vtbd0p4", "vtbd1p4"], &["dd", "/dev/vtbd2p4", ""]),
            (vec![false, false, true], both)
        );
        assert_eq!(
            runs("cutswap", &swap, &["ada0p4", "ada1p4"], &["dd", "/dev/ada0p4", "", ""]),
            (
                vec![false, false, true, true],
                f(&[("ada0p4.eli", "/dev/ada0p4 600"), ("ada1p4.eli", "/dev/ada1p4 600")])
            )
        );
        // A name kept: written over in place, the directory's times as the
        // restore set them.
        let d = tmp.path().join("kept");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("vtbd0p4.eli"), "old").unwrap();
        let st = std::process::Command::new("touch")
            .args(["-t", "200101010000"])
            .arg(&d)
            .status()
            .unwrap();
        assert!(st.success());
        let before = std::fs::metadata(&d).unwrap().modified().unwrap();
        let o = std::process::Command::new("sh")
            .arg("-c")
            .arg(format!("t={}; b={}; {}", d.parent().unwrap().display(), d.display(), backup_script(&same, &meta)))
            .env("PATH", &path)
            .output()
            .unwrap();
        assert!(o.status.success(), "{o:?}");
        assert_eq!(std::fs::read_to_string(d.join("vtbd0p4.eli")).unwrap(), "/dev/vtbd0p4\n");
        assert_eq!(std::fs::metadata(&d).unwrap().modified().unwrap(), before);
    }

    /// Tester U, 2026-12-29: a backup, or its folder, with the flag schg (or uchg, sappnd,
    /// uappnd) stopped load after the erase; and an old name that had it stayed, without
    /// a word.  Now each is written or deleted, and has the source's flags after it.
    #[test]
    fn a_flag_on_a_backup_or_its_folder_stops_nothing() {
        use crate::other::flags::tests::{Rig, SIGNALS, STOPS, mtime};
        let r = Rig::new("geli-backup-flags");
        let (d, meta) = (r.root.join("b"), r.root.join("meta").display().to_string());
        let root = r.root.to_str().unwrap();
        let bk = |src: &str, dev: &str| Backup {
            src: src.into(),
            dev: format!("/dev/{dev}"),
            tgt: dev.into(),
            cands: vec![src.into()],
            labels: vec![],
        };
        let at = |n: &str| d.join(format!("{n}.eli"));
        // The folder with flags DIR and a backup of each of HAVE with its flags: its time.
        let new = |dir: &str, have: &[(&str, &str)]| {
            let _ = r.run("chmod -R u+w \"$1\"; /bin/rm -rf \"$1\" \"$FLAGS\"/*", &[&d.display().to_string()], &[]);
            std::fs::create_dir(&d).unwrap();
            for (n, of) in have {
                std::fs::write(at(n), "old\n").unwrap();
                r.flag(&at(n), of);
            }
            let old = std::process::Command::new("touch").args(["-t", "200101010000"]).arg(&d).status().unwrap();
            assert!(old.success());
            r.flag(&d, dir);
            r.calls();
            mtime(&d)
        };
        let go = |bs: &[Backup], env: &[(&str, &str)]| r.run(&format!("t={}; b={}; {}", d.parent().unwrap().display(), d.display(), backup_script(bs, &meta)), &[], env);
        // Each backup's contents and flags.
        let now = || {
            let mut all: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().path()).collect();
            all.sort();
            let one = |p: &std::path::PathBuf| format!("{} {} {}", p.file_name().unwrap().to_str().unwrap(), std::fs::read_to_string(p).unwrap().trim(), r.flags(p));
            all.iter().map(one).collect::<Vec<_>>()
        };
        let good = (true, String::new());
        let (same, moved) = ([bk("ada0p4", "ada0p4")], [bk("ada0p4", "ada1p4")]);
        for of in STOPS {
            // The same name: written in place.  The folder's go for the record of the file's.
            let time = new(of, &[("ada0p4", of)]);
            // (The second time only the folder's go, as nothing is written.)
            for calls in [4, 2] {
                assert_eq!((go(&same, &[]), r.calls()), (good.clone(), calls), "{of}");
                assert_eq!((now(), r.flags(&d).as_str(), mtime(&d)), (vec![format!("ada0p4.eli /dev/ada0p4 {of}")], of, time));
            }
            // Another name, in a folder with the flag: the old one goes, and only it.
            let time = new(of, &[("ada0p4", "0"), ("other", of)]);
            for _ in 0..2 {
                assert_eq!(go(&moved, &[]), good, "{of}");
                assert_eq!(now(), ["ada1p4.eli /dev/ada1p4 0".to_string(), format!("other.eli old {of}")]);
                assert_eq!((r.flags(&d).as_str(), mtime(&d)), (of, time), "{of}");
            }
            // The old one has it: it goes, and the new one has it then.
            new("0", &[("ada0p4", of)]);
            for _ in 0..2 {
                assert_eq!((go(&moved, &[]), now()), (good.clone(), vec![format!("ada1p4.eli /dev/ada1p4 {of}")]));
            }
        }
        // The new one can't be given them: a warning has the command, for the restored
        // system (load has unmounted the target by then).
        new("0", &[("ada0p4", "400000")]);
        let (ok, said) = go(&moved, &[("REFUSE", "set")]);
        assert!(ok && said.contains("warning: /b/ada1p4.eli couldn't be given its flags from the source. On the restored system, run: chflags 400000 /b/ada1p4.eli\n"), "{said}");
        assert!(!said.contains(&format!("chflags 400000 {root}")), "{said}");
        // A GPT name is kept, and with it the file and its flags.
        let gpt = [Backup { labels: vec!["gpt_a".into()], ..bk("ada0p4", "ada1p4") }];
        new("0", &[("ada0p4", "2"), ("gpt_a", "400000")]);
        assert_eq!((go(&gpt, &[]), now()), (good.clone(), vec!["gpt_a.eli /dev/ada1p4 400000".to_string()]));
        new("0", &[("ada0p4", "2")]);
        assert_eq!((go(&gpt, &[]), now()), (good.clone(), vec!["ada1p4.eli /dev/ada1p4 2".to_string()]));
        // Names shared by two (`.bko-had`), all of it immutable.
        let shift = [bk("vtbd0p4", "vtbd1p4"), bk("vtbd1p4", "vtbd2p4")];
        let time = new("400000", &[("vtbd0p4", "0"), ("vtbd1p4", "400000")]);
        for _ in 0..2 {
            assert_eq!(go(&shift, &[]), good);
            // Each has those of its own old one, not of the file that it is written over.
            assert_eq!(now(), ["vtbd1p4.eli /dev/vtbd1p4 0", "vtbd2p4.eli /dev/vtbd2p4 400000"]);
            assert_eq!((r.flags(&d).as_str(), mtime(&d)), ("400000", time));
        }
        // Cut in the first write, with that file's flag off: `.bko-had` still knows them.
        new("0", &[("vtbd0p4", "2"), ("vtbd1p4", "400000")]);
        assert!(!go(&shift, &[("DD", "case $1 in */0) kill -9 $PPID; exit 1 ;; esac")]).0);
        assert_eq!(std::fs::read_to_string(d.join(".bko-had")).unwrap(), "vtbd1p4012345678 2\n-vtbd1p4\nvtbd2p4012345678 400000\n-vtbd2p4\n-vtbd0p4\n-vtbd1p4\n.vtbd1p4012345678 0\n");
        assert_eq!((go(&shift, &[]), now()), (good.clone(), vec!["vtbd1p4.eli /dev/vtbd1p4 2".to_string(), "vtbd2p4.eli /dev/vtbd2p4 400000".to_string()]));
        // An empty one with another's new name: that one's, never the second's old one; as
        // that had one there, it is given one.
        for have in [&[("vtbd0p4", "0"), ("vtbd1p4", "0")][..], &[("vtbd1p4", "0")]] {
            new("0", have);
            std::fs::write(at("vtbd1p4"), "").unwrap();
            for _ in 0..2 {
                assert_eq!((go(&shift, &[]), now()), (good.clone(), vec!["vtbd1p4.eli /dev/vtbd1p4 0".to_string(), "vtbd2p4.eli /dev/vtbd2p4 0".to_string()]));
            }
        }
        // No flag, or uarch, which ZFS sets by itself: chflags isn't run.
        new("4000", &[("ada0p4", "4000")]);
        assert_eq!((go(&moved, &[]), r.calls()), (good.clone(), 0));
        // A write that fails: an error, and the flags are back.  Run again.
        new("400000", &[("ada0p4", "2")]);
        assert!(!go(&same, &[("DD", "exit 1")]).0);
        assert_eq!((now(), r.flags(&d).as_str()), (vec![".bko-had ada0p40123456789 2\n-ada0p4\n.ada0p40123456789 400000 0".to_string(), "ada0p4.eli old 2".to_string()], "400000"));
        assert_eq!((go(&same, &[]), now()), (good.clone(), vec!["ada0p4.eli /dev/ada0p4 2".to_string()]));
        // The signals of a terminal and of load, in the write and in the deletion.
        new("400000", &[("ada0p4", "0")]);
        assert_eq!(go(&moved, &[("DD", SIGNALS), ("MV", "for s in HUP INT QUIT TERM; do kill -$s $PPID; done")]), good);
        assert_eq!((now(), r.flags(&d).as_str()), (vec!["ada1p4.eli /dev/ada1p4 0".to_string()], "400000"));
        // An old one that can't be deleted is named (before: exit 0, without a word).
        new("0", &[("ada0p4", "400000")]);
        let (ok, said) = go(&moved, &[("REFUSE", "clear")]);
        assert!(ok && said.contains("warning: /b/ada0p4.eli is the old provider's GELI metadata backup, and couldn't be deleted (Operation not permitted)."), "{said}");
        // (rm alone would fail there too.)
        let off = "chflags noschg,nouchg,nosappnd,nouappnd,nosunlnk,nouunlnk";
        assert!(said.contains(&format!("on the restored system: {off} /b/ada0p4.eli && rm -f /b/ada0p4.eli (in single-user mode, if")), "{said}");
        assert!(!said.contains("cleared") && !said.contains(&format!("rm -f {root}")), "{said}");
        // The folder's flag stops it: that goes for the moment, and comes back.
        new("400000", &[("ada0p4", "0"), ("ada1p4", "0")]);
        let (ok, said) = go(&moved, &[("RM", "case $* in *ada0p4*) exit 1 ;; esac")]);
        assert!(ok && said.contains(&format!(": {off} /b && rm -f /b/ada0p4.eli; chflags 400000 /b (in single")), "{said}");
        assert_eq!(r.flags(&d), "400000");
        // Where that can't go, nothing is touched, as nothing could be noted for another run.
        let time = new("400000", &[("ada0p4", "0"), ("ada1p4", "2")]);
        let (ok, said) = go(&moved, &[("REFUSE", "clear")]);
        assert!(!ok && said.starts_with(&format!("chflags: {}: Operation not permitted\n", d.display())), "{said}");
        assert_eq!((now(), r.flags(&d).as_str(), mtime(&d)), (vec!["ada0p4.eli old 0".to_string(), "ada1p4.eli old 2".to_string()], "400000", time));
        // By another reason, rm alone will do.
        new("0", &[("ada0p4", "0")]);
        let (ok, said) = go(&moved, &[("MV", "case $* in *ada0p4*) exit 1 ;; esac"), ("RM", "case $* in *ada0p4*) echo 'rm: x: Input/output error' >&2; exit 1 ;; esac")]);
        assert!(ok && said.ends_with("(Input/output error). Never give it to geli restore: the new provider would be lost. Delete it on the restored system: rm -f /b/ada0p4.eli\n"), "{said}");
        // kern.securelevel is why no flag goes: that is said, and the way out.
        new("0", &[("ada0p4", "400000")]);
        let (ok, said) = go(&same, &[("REFUSE", "clear"), ("LEVEL", "1")]);
        assert!(!ok && said.contains("No flag of /b/ada0p4.eli can be cleared: kern.securelevel was raised above 0 in this rescue system after the restore began"), "{said}");
        // Flags that can't be set again are named.
        new("0", &[("ada0p4", "400000")]);
        let (ok, said) = go(&same, &[("REFUSE", "set")]);
        assert!(ok && said.ends_with("warning: /b/ada0p4.eli couldn't be given its flags from the source. On the restored system, run: chflags 400000 /b/ada0p4.eli\n"), "{said}");
        let _ = r.run("chmod -R u+w \"$1\"", &[&d.display().to_string()], &[]);
    }

    /// Its name, the providers, the files (`cuts` has the form), what is there in the end,
    /// and how the one warning starts.
    struct Case<'a>(&'a str, Vec<Backup>, Vec<(&'a str, &'a str)>, Vec<&'a str>, &'a str);

    fn bk(cands: &[&str], dev: &str, labels: &[&str]) -> Backup {
        Backup {
            src: cands[0].into(),
            dev: format!("/dev/{dev}"),
            tgt: dev.into(),
            cands: cands.iter().map(ToString::to_string).collect(),
            labels: labels.iter().map(ToString::to_string).collect(),
        }
    }

    /// Second review, 2026-12-29: a cut once the old file's flags were off, and before it
    /// was gone, and the next run took them off the new file too, without a word.  So here
    /// the step is killed before and after each command that it runs, and run again.
    ///
    /// And whole restores of that day: a renamed backup was a new file (mode 600, root's, no
    /// ACL), and a link was a file then.  It is the same inode here, so it has all of that.
    ///
    /// `BKO_CUTS=all` tries every kill in each folder, which takes half an hour; without it
    /// each case runs uncut, and two with a few kills.
    #[test]
    fn a_cut_anywhere_loses_nothing_of_a_backup() {
        let two = |a: &str| vec![bk(&["a0", "b0"], a, &[])];
        let shift = || vec![bk(&["a0"], "a1", &[]), bk(&["a1"], "a2", &[])];
        let swap = || vec![bk(&["a0"], "a1", &[]), bk(&["a1"], "a0", &[])];
        let gpt = || vec![bk(&["a0"], "a1", &["gpt_x"]), bk(&["a1"], "a2", &["it's b"])];
        let one = || vec![bk(&["a0"], "a1", &[])];
        let kept = || vec![bk(&["a0"], "a0", &[])];
        // How the warning about what a link led to starts, and one about another name.
        let led = "warning: /b/a0.eli, an old provider's GELI metadata backup, was a link to /far/k, and the new one is a file of its own. Unless load writes that file again too, ";
        let cases = [
            // A note that a restore left on the source says nothing: its salts are others.
            Case("stale note", two("a1"), vec![("a0", "2"), ("b0", "0")], vec!["a1.eli /dev/a1 2 a0:640"], ""),
            Case("kept", kept(), vec![("a0", "400000"), ("x", "2")], vec!["a0.eli /dev/a0 400000 a0:640", "x.eli old x 2 x:604"], ""),
            Case("kept, no flag", kept(), vec![("a0", "0")], vec!["a0.eli /dev/a0 0 a0:640"], ""),
            Case("kept, a link", kept(), vec![("a0->../far/k", "400000")], vec!["a0.eli->../far/k /dev/a0 400000 a0:640", "k /dev/a0 400000 a0:640"], ""),
            Case("changed", one(), vec![("a0", "400000"), ("x", "0")], vec!["a1.eli /dev/a1 400000 a0:640", "x.eli old x 0 x:604"], ""),
            Case("changed, sunlnk", one(), vec![("a0", "4000000")], vec!["a1.eli /dev/a1 4000000 a0:640"], ""),
            // A link isn't renamed, and the file that it led to isn't written.
            Case("changed, a link", one(), vec![("a0->../far/k", "400000")], vec!["a1.eli /dev/a1 0 new:600", "k old a0 400000 a0:640"], led),
            Case("changed, two names", one(), vec![("a0&h", "400000")], vec!["a1.eli /dev/a1 400000 a0:640", "h /dev/a1 400000 a0:640"], ""),
            Case("shifted", shift(), vec![("a0", "2"), ("a1", "400000")], vec!["a1.eli /dev/a1 2 a0:640", "a2.eli /dev/a2 400000 a1:604"], ""),
            // (Third review: that name is another's, who had none, so nothing is written there.)
            Case("shifted, the first had none", shift(), vec![("a1", "2")], vec!["a2.eli /dev/a2 2 a1:640"], ""),
            // Links to another provider's backup: that one had it, and each has its own then.
            Case("shifted, a link to the other", shift(), vec![("a1", "2"), ("a0->a1.eli", "link")], vec!["a1.eli /dev/a1 0 new:600", "a2.eli /dev/a2 2 a1:640"], ""),
            Case("swapped, a link to the other", swap(), vec![("a0", "2"), ("a1->a0.eli", "link")], vec!["a0.eli /dev/a0 0 new:600", "a1.eli /dev/a1 2 a0:640"], ""),
            Case("a kept link to the other", vec![bk(&["a0"], "a0", &[]), bk(&["a1"], "a2", &[])], vec![("a1", "0"), ("a0->a1.eli", "link")], vec!["a0.eli /dev/a0 0 new:600", "a2.eli /dev/a2 0 a1:640"], "warning: /b/a0.eli is a new file (mode 600). It was a link to a backup that has another name now. "),
            Case("shifted, a link", shift(), vec![("a0->../far/k", "2"), ("a1", "0")], vec!["a1.eli /dev/a1 0 new:600", "a2.eli /dev/a2 0 a1:604", "k old a0 2 a0:640"], led),
            Case("swapped", swap(), vec![("a0", "1000000"), ("a1", "0")], vec!["a0.eli /dev/a0 0 a1:604", "a1.eli /dev/a1 1000000 a0:640"], ""),
            // Two old files for one new name: one of them, with its own flags.
            Case("two", two("a1"), vec![("a0", "400000"), ("b0", "4")], vec!["a1.eli /dev/a1 400000 a0:640"], ""),
            Case("two, the new name there", one(), vec![("a0", "0"), ("a1", "400000")], vec!["a1.eli /dev/a1 0 a0:640"], ""),
            Case("two, one kept", vec![bk(&["a0", "a1"], "a1", &[])], vec![("a0", "4000000"), ("a1", "2")], vec!["a1.eli /dev/a1 2 a1:604"], ""),
            Case("two, one has another name", two("a1"), vec![("a0", "0"), ("b0&h", "2")], vec!["a1.eli /dev/a1 0 a0:640", "h old b0 0 b0:604"], "warning: /b/b0.eli, an old provider's GELI metadata backup, has another name too (inode "),
            Case("two, one a link", two("a1"), vec![("a0->../far/k", "2"), ("b0", "0")], vec!["a1.eli /dev/a1 0 b0:604", "k old a0 2 a0:640"], led),
            Case("two, one a link to the other", two("a1"), vec![("b0", "2"), ("a0->b0.eli", "link")], vec!["a1.eli /dev/a1 2 b0:640"], ""),
            Case("the kept name a link to the other", vec![bk(&["a0", "b0"], "a0", &[])], vec![("b0", "2"), ("a0->b0.eli", "link")], vec!["a0.eli /dev/a0 2 b0:640"], ""),
            Case("the new name a link to the old", one(), vec![("a0", "2"), ("a1->a0.eli", "link")], vec!["a1.eli /dev/a1 2 a0:640"], ""),
            // GPT names: one provider keeps its own, the other's name is its device's.
            Case("GPT names", gpt(), vec![("a0", "2"), ("a1", "400000"), ("gpt_x", "400000")], vec!["a2.eli /dev/a2 400000 a1:604", "gpt_x.eli /dev/a1 400000 gpt_x:644"], ""),
            Case("GPT, shifted", gpt(), vec![("a0", "2"), ("a1", "400000")], vec!["a1.eli /dev/a1 2 a0:640", "a2.eli /dev/a2 400000 a1:604"], ""),
            Case("GPT, two", vec![bk(&["a0"], "a1", &["gpt_x", "it's b"])], vec![("gpt_x", "2"), ("it's b", "400000")], vec!["gpt_x.eli /dev/a1 2 gpt_x:640"], ""),
            // (Its name stays, so it is written through.)
            Case("GPT, a link", vec![bk(&["a0"], "a1", &["it's b"])], vec![("it's b->../far/k", "2"), ("a0", "0")], vec!["it's b.eli->../far/k /dev/a1 2 it's b:640", "k /dev/a1 2 it's b:640"], ""),
        ];
        let whole = std::env::var("BKO_CUTS").is_ok_and(|v| v == "all");
        // Each in a folder without a flag or with one, and either order of the providers.
        let all: Vec<_> = cases.iter().enumerate().flat_map(|(i, c)| [(c, ("0", false), i % 2 == 0), (c, ("400000", true), i % 2 == 1)]).filter(|(_, _, one)| whole || *one).collect();
        let next = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..std::thread::available_parallelism().map_or(8, |n| n.get().min(16)) {
                s.spawn(|| {
                    while let Some((case, how, _)) = all.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                        cuts(case, *how, whole);
                    }
                });
            }
        });
    }

    const NEVER: usize = 999_999;

    /// Runs a script, killed at command N (`before` or `after` it): how it ended, if by
    /// itself, and what it said.
    fn killing(r: &crate::other::flags::tests::Rig) -> impl Fn(&str, usize, &str) -> (Option<i32>, String) + use<> {
        use std::os::unix::process::CommandExt;
        let cut = r.root.join("cut");
        std::fs::create_dir(&cut).unwrap();
        // Each command: $AT counts down to the kill of the whole step, before or after it.
        // (Not grep: it runs beside geli.)
        for name in ["geli", "stat", "chflags", "touch", "rm", "cat", "dd", "truncate", "ln", "mv", "cmp", "mkdir", "sync", "fsync", "realpath"] {
            let own = r.root.join("bin").join(name);
            let real = match name {
                "sync" => ":".into(),
                _ if own.exists() => format!("{} \"$@\"", own.display()),
                _ => format!("PATH=/usr/bin:/bin {name} \"$@\""),
            };
            let f = cut.join(name);
            std::fs::write(&f, format!("#!/bin/sh\nread -r n < \"$AT\"; echo $((n - 1)) > \"$AT\"\n[ \"$n$WHEN\" != 1before ] || kill -9 0\n{real}\ne=$?\n[ \"$n$WHEN\" != 1after ] || kill -9 0\nexit $e\n")).unwrap();
            crate::testutil::executable(f);
        }
        let path = format!("{}:{}:{}", cut.display(), r.root.join("bin").display(), std::env::var("PATH").unwrap_or_default());
        let (at, flags) = (r.root.join("at"), r.root.join("flags"));
        move |script: &str, n: usize, when: &str| {
            std::fs::write(&at, n.to_string()).unwrap();
            let mut c = std::process::Command::new("sh");
            c.args(["-c", script]).env("PATH", &path).env("FLAGS", &flags).env("AT", &at).env("WHEN", when);
            let o = c.process_group(0).output().unwrap();
            (o.status.code(), String::from_utf8_lossy(&o.stderr).into_owned())
        }
    }

    /// Fifth review, 2026-12-30: the rescue system started again between two runs of the boot
    /// stage, and the disks had other names (another --map).  The second run took one
    /// provider's new backup for another's, and wrote over it without a word.  Here two
    /// providers get names M1 and then M2, with one or two backups on the source; the first
    /// run is complete or cut, the restore stage runs again or not, and the second is cut.
    ///
    /// `BKO_CUTS=all` tries all pairs of names, with more cuts; without it, some.
    #[test]
    fn a_second_run_can_have_other_names() {
        let whole = std::env::var("BKO_CUTS").is_ok_and(|v| v == "all");
        let names = ["a0", "a1", "a2", "b0"];
        let pairs: Vec<[&str; 2]> = names.iter().flat_map(|x| names.iter().filter(move |y| *y != x).map(move |y| [*x, *y])).collect();
        let mut all = Vec::new();
        for cands in [["v0", "v1"], ["a0", "a1"]] {
            for m1 in &pairs {
                for m2 in pairs.iter().filter(|m2| *m2 != m1) {
                    for has in [&[0, 1][..], &[0], &[1]] {
                        all.push((cands, *m1, *m2, has));
                    }
                }
            }
        }
        // (The reviewer's are among the first: v0 and v1, a0 and a1, then a1 and a2.)
        let first = [(["v0", "v1"], ["a0", "a1"], ["a1", "a2"], &[0, 1][..]), (["v0", "v1"], ["a0", "a1"], ["a1", "a0"], &[1]), (["a0", "a1"], ["a0", "a2"], ["a2", "b0"], &[1]),
            // (Power cuts in a guest: a warning of a new file, where the own one was `.bko-SALT`.)
            (["a0", "a1"], ["a1", "a2"], ["a2", "a1"], &[0, 1])];
        assert!(first.iter().all(|f| all.contains(f)));
        let some: Vec<_> = first.into_iter().map(|f| (f, true)).chain(all.into_iter().step_by(if whole { 1 } else { 101 }).map(|f| (f, whole))).collect();
        let next = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..std::thread::available_parallelism().map_or(8, |n| n.get().min(16)) {
                s.spawn(|| {
                    while let Some(&((cands, m1, m2, has), whole)) = some.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                        two_runs(cands, m1, m2, has, whole);
                    }
                });
            }
        });
    }

    fn two_runs(cands: [&str; 2], m1: [&str; 2], m2: [&str; 2], has: &[usize], whole: bool) {
        use std::os::unix::fs::PermissionsExt;
        let r = crate::other::flags::tests::Rig::new("geli-backup-two-runs");
        let (d, meta) = (r.root.join("b"), r.root.join("meta").display().to_string());
        let go = killing(&r);
        // (The provider keeps its salt, whatever its device is called.)
        let script = |m: [&str; 2]| {
            let bs: Vec<Backup> = [0, 1].iter().map(|&i| Backup { dev: format!("/dev/s{i}"), ..bk(&[cands[i]], m[i], &[]) }).collect();
            format!("t={}; b={}; {}", r.root.display(), d.display(), backup_script(&bs, &meta))
        };
        let (modes, flags) = ([0o640, 0o604], ["400000", "4"]);
        // The folder's flags: they came back as those of another line of the note, where the first
        // provider got a new file (whole restores, 2026-12-31).
        let dir = if has.len() == 1 || cands[0] == "a0" { "400000" } else { "0" };
        let open = || {
            let _ = r.run("chmod u+w \"$1\"", &[d.to_str().unwrap()], &[]);
        };
        let restore = || {
            open();
            for &i in has {
                let f = d.join(format!("{}.eli", cands[i]));
                let _ = std::fs::remove_file(&f);
                std::fs::write(&f, format!("old {i}\n")).unwrap();
                std::fs::set_permissions(&f, std::fs::Permissions::from_mode(modes[i])).unwrap();
                r.flag(&f, flags[i]);
            }
            r.flag(&d, dir);
        };
        let new = || {
            open();
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir(&d).unwrap();
            restore();
        };
        let read = |n: &str| std::fs::read_to_string(d.join(n)).unwrap_or_default();
        let all = |what: &str| {
            let there: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).map(|n| (read(&n), n)).collect();
            for i in has {
                assert!(there.iter().any(|(t, _)| *t == format!("old {i}\n") || *t == format!("/dev/s{i}\n")), "{cands:?} {m1:?} {m2:?} {has:?}, {what}: none of {i}: {there:?}");
            }
        };
        let good = |what: &str| {
            // (Lost only where the cut came before the note was there, or after it went.)
            let lost = r.flags(&d) == "0" && !read(".bko-had").lines().any(|l| l.starts_with('.') && l.ends_with(&format!(" {dir}")));
            let (end, said) = go(&script(m2), NEVER, "");
            all(what);
            assert_eq!(r.flags(&d), if lost { "0" } else { dir }, "{cands:?} {m1:?} {m2:?} {has:?}, {what}: the folder's flags");
            // (One that had none can get one: a new file, which is said if its name stays.)
            let none = [0, 1].iter().find(|i| !has.contains(i)).map(|&i| format!("warning: /b/{}.eli is a new file (mode 600). ", m2[i]));
            let fine = said.lines().all(|l| none.as_ref().is_some_and(|n| l.starts_with(n)));
            assert!(end == Some(0) && fine, "{cands:?} {m1:?} {m2:?} {has:?}, {what}: {end:?}, {said}");
            for &i in has {
                let n = format!("{}.eli", m2[i]);
                let mode = std::fs::metadata(d.join(&n)).map(|m| m.permissions().mode() & 0o777 | 0o200).unwrap_or_default();
                assert_eq!((read(&n), mode, r.flags(&d.join(&n)).as_str()), (format!("/dev/s{i}\n"), modes[i] | 0o200, flags[i]), "{cands:?} {m1:?} {m2:?} {has:?}, {what}: {n}");
            }
            // Nothing under a name that a disk had in the first run, and no file of load's own.
            let left: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).filter(|n| !m2.iter().any(|m| *n == format!("{m}.eli"))).collect();
            assert!(left.is_empty(), "{cands:?} {m1:?} {m2:?} {has:?}, {what}: left {left:?}");
        };
        // Commands of a whole run: some 70.
        let step = if whole { 1 } else { 3 };
        for n in [NEVER, 24, 33, 41, 47, 52, 57, 62, 68].into_iter().step_by(step) {
            for again in [false, true] {
                let what = format!("first run cut at {n}, restored again: {again}");
                new();
                go(&script(m1), n, "before");
                all(&what);
                if again {
                    restore();
                }
                good(&what);
            }
        }
        for n in [28, 36, 44, 50, 55, 60, 66].into_iter().step_by(step) {
            new();
            go(&script(m1), NEVER, "");
            go(&script(m2), n, "before");
            let what = format!("second run cut at {n}");
            all(&what);
            good(&what);
        }
        open();
    }

    fn cuts(Case(name, bs, have, want, warns): &Case, (dir, back): (&str, bool), whole: bool) {
        let kills = if whole { &["before", "after"][..] } else if ["shifted", "the new name a link to the old"].contains(name) { &["before"][..] } else { &[] };
        // (That link led to nothing for four commands: it went after the old file.)
        let step = if whole { 1 } else if *name == "shifted" { 23 } else { 3 };
        use crate::other::flags::tests::{Rig, mtime};
        use std::collections::HashMap;
        use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
        let r = Rig::new("geli-backup-cuts");
        let (d, meta) = (r.root.join("b"), r.root.join("meta").display().to_string());
        let far = r.root.join("far");
        let go = killing(&r);
        // The files that a case has: NAME, or NAME->LINK, or NAME&OTHER, which has a second
        // name; each other than the links with a mode of its own.  Then its folder's time,
        // and which inode was whose.
        let new = |dir: &str, have: &[(&str, &str)]| {
            let _ = r.run("chmod -R u+w \"$1\" \"$3\"; /bin/rm -rf \"$1\" \"$3\" \"$2\"* \"$FLAGS\"/*", &[&d.display().to_string(), &meta, &far.display().to_string()], &[]);
            std::fs::create_dir(&d).unwrap();
            std::fs::create_dir(&far).unwrap();
            let mut was = HashMap::new();
            for (k, (n, of)) in have.iter().enumerate() {
                let (n, to) = n.split_once("->").map_or((*n, None), |(n, to)| (n, Some(to)));
                let (n, more) = n.split_once('&').map_or((n, None), |(n, more)| (n, Some(more)));
                let f = d.join(format!("{n}.eli"));
                if let Some(to) = to {
                    symlink(to, &f).unwrap();
                    if *of == "link" {
                        continue;
                    }
                }
                std::fs::write(&f, format!("old {n}\n")).unwrap();
                std::fs::set_permissions(&f, std::fs::Permissions::from_mode([0o640, 0o604, 0o644][k])).unwrap();
                if let Some(more) = more {
                    std::fs::hard_link(&f, far.join(more)).unwrap();
                }
                was.insert(std::fs::metadata(&f).unwrap().ino(), format!("{n}:{:o}", [0o640, 0o604, 0o644][k]));
                r.flag(&f, of);
            }
            assert!(std::process::Command::new("touch").args(["-t", "200101010000"]).arg(&d).status().unwrap().success());
            r.flag(&d, dir);
            (mtime(&d), was)
        };
        // Each file there and in the other folder: its contents, its flags, and whose it was,
        // with the mode; the folder's flags.
        let now = |was: &HashMap<u64, String>| {
            let mut out = Vec::new();
            for dir in [&d, &far] {
                let mut all: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
                all.sort();
                for p in all {
                    let to = std::fs::read_link(&p).map(|l| format!("->{}", l.display())).unwrap_or_default();
                    let is = std::fs::metadata(&p).map_or("nothing".into(), |m| {
                        let mode = if r.flags(&p) == "0" { m.mode() & 0o777 } else { m.mode() & 0o777 | 0o200 };
                        let who = was.get(&m.ino()).map_or("new", |w| w.split_once(':').unwrap().0);
                        format!("{} {} {who}:{mode:o}", std::fs::read_to_string(&p).unwrap().trim(), r.flags(&p))
                    });
                    out.push(format!("{}{to} {is}", p.file_name().unwrap().to_str().unwrap()));
                }
            }
            (out, r.flags(&d))
        };
        'cut: {
            let mut bs: Vec<Backup> = bs.iter().map(|b| bk(&b.cands.iter().map(String::as_str).collect::<Vec<_>>(), &b.tgt, &b.labels.iter().map(String::as_str).collect::<Vec<_>>())).collect();
            if back {
                bs.reverse();
            }
            let script = format!("t={}; b={}; {}", r.root.display(), d.display(), backup_script(&bs, &meta));
            let want = (want.iter().map(ToString::to_string).collect::<Vec<_>>(), dir.to_string());
            type Before = (std::time::SystemTime, HashMap<u64, String>);
            // The folder's flags are lost only where a cut comes before the note is there, or
            // just after it went (README).
            let lost = || {
                let note = std::fs::read_to_string(d.join(".bko-had")).unwrap_or_default();
                r.flags(&d) == "0" && !note.lines().any(|l| l.starts_with('.') && l.ends_with(&format!(" {dir}")))
            };
            let with = |lost: bool| (want.0.clone(), if lost { "0".to_string() } else { want.1.clone() });
            // (A link to the other's: it led to nothing at the cut, and it is said that it stays so.)
            let left = |said: &str| name.starts_with("a kept link") && said.contains("warning: /b/a0.eli is a link that leads out of the restored system while load runs, or to nothing: it is left as it is.");
            let is_left = || vec!["a0.eli->a1.eli nothing".to_string(), want.0[1].clone()];
            let check = |(time, was): Before, what: &str| {
                let lost = lost();
                let (end, said) = go(&script, NEVER, "");
                let what = format!("{name}, folder {dir}, {what}");
                if left(&said) && !what.ends_with("no cut") {
                    assert_eq!((end, now(&was).0), (Some(0), is_left()), "{what}: {said}");
                    return said;
                }
                assert_eq!((end, now(&was)), (Some(0), with(lost)), "{what}: {said}");
                assert!(said.is_empty() || !warns.is_empty() && said.starts_with(warns) && said.lines().count() == 1, "{what}: {said}");
                if what.ends_with("no cut") {
                    assert_eq!(mtime(&d), time, "{what}: its time");
                }
                let left: Vec<_> = std::fs::read_dir(&r.root).unwrap().filter_map(|e| e.unwrap().file_name().into_string().ok()).filter(|n| n.starts_with("meta")).collect();
                assert!(left.is_empty(), "{what}: {left:?}");
                said
            };
            let old = new(dir, have);
            if *name == "stale note" && dir == "0" {
                std::fs::write(d.join(".bko-had"), "another 400000\n.another 400000\n").unwrap();
                std::fs::File::open(&d).unwrap().set_modified(old.0).unwrap();
            }
            let said = check(old, "no cut");
            assert_eq!(said.is_empty(), warns.is_empty(), "{name}: {said}");
            // Third review, 2026-12-29: the step runs again after it has finished, as a later
            // one failed, and is cut: it wrote each file again, without a note, and the
            // next run took an empty one for another provider's old one.
            let finished = |what: &str, then: &mut dyn FnMut()| {
                let (time, was) = new(dir, have);
                assert_eq!(go(&script, NEVER, "").0, Some(0));
                then();
                let lost = lost();
                let (end, said) = go(&script, NEVER, "");
                assert_eq!((end, now(&was), said), (Some(0), with(lost), String::new()), "{name}, folder {dir}, finished, then {what}");
                if !what.starts_with("cut") {
                    assert_eq!(mtime(&d), time, "{name}, folder {dir}, finished, then {what}: its time");
                }
            };
            // Fourth review: at every cut a whole backup of each provider that had one, an old
            // one or a new one, is there.  (More can follow it until truncate has run.)
            let whole_ones = |what: &str| {
                let there: Vec<String> = [&d, &far].iter().flat_map(|d| std::fs::read_dir(d).unwrap()).filter_map(|f| std::fs::read_to_string(f.unwrap().path()).ok()).collect();
                for b in &bs {
                    let old: Vec<String> = have.iter().filter(|(_, of)| *of != "link").map(|(n, _)| n.split(['-', '&']).next().unwrap()).filter(|n| b.cands.iter().chain(&b.labels).any(|c| c == n)).map(|n| format!("old {n}\n")).collect();
                    assert!(old.is_empty() || there.iter().any(|t| old.contains(t) || t.starts_with(&format!("{}\n", b.dev))), "{name}, folder {dir}, {what}: none of {}: {there:?}", b.dev);
                }
            };
            for n in (1..).step_by(step) {
                let mut ended = false;
                if !kills.is_empty() {
                    finished(&format!("cut before command {n}"), &mut || ended = go(&script, n, "before").0.is_some());
                }
                if ended || kills.is_empty() {
                    break;
                }
            }
            if kills.is_empty() {
                break 'cut;
            }
            // A file that a power cut left empty then, and new keys (the same salt).
            for f in std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().path()).filter(|p| std::fs::read_to_string(p).is_ok_and(|t| t.starts_with("/dev/"))) {
                finished(&format!("{} empty", f.display()), &mut || {
                    let _ = r.run("chmod u+w \"$1\"", &[&f.display().to_string()], &[]);
                    std::fs::write(&f, "").unwrap();
                });
            }
            finished("other keys", &mut || {
                assert_eq!(r.run(&script, &[], &[("KEY", " k2")]), (true, String::new()), "{name}, other keys");
            });
            let mut ended = 0;
            for n in (1..).step_by(step) {
                // (After one is before the next, but for what the shell does itself.)
                for when in kills {
                    let what = format!("cut {when} command {n}");
                    let old = new(dir, have);
                    ended += usize::from(go(&script, n, when).0.is_some());
                    whole_ones(&what);
                    check(old, &what);
                    // The restore stage ran again too, after one cut or two: the old ones are
                    // back, written over what has their names now.
                    for twice in [false, true] {
                        if dir != "0" || have.iter().any(|(n, _)| n.contains("->") || n.contains('&')) {
                            break;
                        }
                        new(dir, have);
                        go(&script, n, when);
                        if twice {
                            go(&script, n, when);
                        }
                        for (n, of) in have {
                            let f = d.join(format!("{n}.eli"));
                            let _ = r.run("chmod u+w \"$1\"", &[&f.display().to_string()], &[]);
                            std::fs::write(&f, format!("old {n}\n")).unwrap();
                            r.flag(&f, of);
                        }
                        let (end, said) = go(&script, NEVER, "");
                        let short = |v: &[String]| v.iter().map(|l| l.rsplit_once(' ').unwrap().0.to_string()).collect::<Vec<_>>();
                        assert_eq!((end, short(&now(&HashMap::new()).0), said), (Some(0), short(&want.0), String::new()), "{name}, {what}, restored again");
                    }
                    if n % 4 != 0 || *when == "after" {
                        continue;
                    }
                    // Cut again there, and again.
                    let old = new(dir, have);
                    for _ in 0..3 {
                        go(&script, n, when);
                    }
                    check(old, &format!("{what}, three times"));
                    // The rescue system started again: what it has in RAM is gone.
                    if dir == "0" {
                        let (_, was) = new(dir, have);
                        go(&script, n, when);
                        let _ = r.run("/bin/rm -rf \"$1\"*", &[&meta], &[]);
                        let (end, said) = go(&script, NEVER, "");
                        let want = if left(&said) { (is_left(), want.1.clone()) } else { want.clone() };
                        assert_eq!((end, now(&was)), (Some(0), want), "{name}, {what}, a reboot: {said}");
                    }
                }
                if ended > 0 {
                    assert!(n > 8, "{name}: {n} commands");
                    break;
                }
            }
        }
        let _ = r.run("chmod -R u+w \"$1\"", &[&d.display().to_string()], &[]);
    }

    /// Whole restores, 2026-12-30: `/var/backups` is done first, so a link in `/boot` to a
    /// backup there led to nothing where that got another name.  It was left, and its provider
    /// had no backup in `/boot`.  Now that gets a file of its own, also after a cut.
    ///
    /// `BKO_CUTS=all` cuts at each command.
    #[test]
    fn a_link_to_a_backup_that_moved_gets_a_file() {
        let whole = std::env::var("BKO_CUTS").is_ok_and(|v| v == "all");
        let mut all = vec![None];
        for (i, folders) in [(false, false), (true, false), (false, true), (true, true)].into_iter().enumerate() {
            for (j, files) in ["own", "crossed", "one a link"].into_iter().enumerate() {
                for (k, m) in [["a1", "a2"], ["a1", "a0"], ["c0", "c1"], ["a0", "c1"], ["c0", "a1"]].into_iter().enumerate() {
                    // (Without `whole`, each of them once or more, and a few cuts.)
                    if whole || i == 0 || (i + j + k) % 4 == 0 {
                        all.push(Some((folders, files, m, if whole { 1 } else if i == 0 && k < 2 && j != 1 { 29 } else { 0 })));
                    }
                }
            }
        }
        let next = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..std::thread::available_parallelism().map_or(8, |n| n.get().min(16)) {
                s.spawn(|| {
                    while let Some(how) = all.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                        moved(*how);
                    }
                });
            }
        });
    }

    /// One of its cases: how /boot and /var/backups are links, what is on the source, the new
    /// names, and at each how many commands a cut comes; or (`None`) the other cases.
    fn moved(how: Option<((bool, bool), &str, [&str; 2], usize)>) {
        use std::os::unix::fs::symlink;
        let r = crate::other::flags::tests::Rig::new("geli-backup-moved");
        let run = killing(&r);
        let (t, meta) = (r.root.join("t"), r.root.join("meta").display().to_string());
        // /boot as a folder or as a link to a boot pool's, and /var/backups as one or a link.
        // Both folders have the flags DIR.
        let dir = if how.is_none_or(|((pool, _), _, m, _)| (m[0] == "a1") != pool) { "400000" } else { "0" };
        let fresh = |pool: bool, vlink: bool, files: &[(&str, &str)]| {
            let _ = r.run("chmod -R u+w \"$1\"", &[t.to_str().unwrap()], &[]);
            let _ = std::fs::remove_dir_all(&t);
            let _ = std::fs::remove_dir_all(&meta);
            std::fs::create_dir_all(t.join("var")).unwrap();
            for (is, dir, name, to) in [(pool, "bootpool/boot", "boot", "bootpool/boot"), (vlink, "var/bk", "var/backups", "bk")] {
                std::fs::create_dir_all(t.join(if is { dir } else { name })).unwrap();
                if is {
                    symlink(to, t.join(name)).unwrap();
                }
            }
            for (n, what) in files {
                let f = t.join(format!("{n}.eli"));
                match what.strip_prefix("-> ") {
                    Some(to) => symlink(format!("{}{to}", if pool && to.starts_with("../") { "../" } else { "" }), f).unwrap(),
                    None => std::fs::write(f, what).unwrap(),
                }
            }
            for d in ["var/backups", "boot"] {
                r.flag(&t.join(d), dir);
            }
        };
        // Each folder's flags; they are lost only where a cut came before the note was there, or
        // after it went.
        let folders = || ["var/backups", "boot"].map(|d| r.flags(&t.join(d)));
        let kept = || ["var/backups", "boot"].map(|d| {
            let note = std::fs::read_to_string(t.join(d).join(".bko-had")).unwrap_or_default();
            if note.lines().any(|l| l.starts_with('.') && l.ends_with(&format!(" {dir}"))) { dir.to_string() } else { r.flags(&t.join(d)) }
        });
        let step = |bs: &[Backup], way: &[&str], n: usize, when: &str| run(&(backup_dir(t.to_str().unwrap(), way) + &backup_script(bs, &meta)), n, when);
        const WAYS: [&[&str]; 2] = [&["/var", "/var/backups"], &["/boot"]];
        let go = |bs: &[Backup]| {
            WAYS.iter().map(|way| step(bs, way, NEVER, "")).fold(String::new(), |all, (end, said)| {
                assert_eq!(end, Some(0), "{said}");
                all + &said
            })
        };
        let there = || {
            let mut v = Vec::new();
            for d in ["var/backups", "boot"] {
                for f in std::fs::read_dir(t.join(d)).unwrap().map(|e| e.unwrap()) {
                    let n = f.file_name().into_string().unwrap();
                    let to = std::fs::read_link(f.path()).map(|l| format!("->{}", l.display())).unwrap_or_default();
                    v.push(format!("{d}/{n}{to} {}", std::fs::read_to_string(f.path()).unwrap_or("nothing".into()).trim()));
                }
            }
            v.sort();
            v
        };
        // (The devices stay, and with them the salts; M are the names.)
        let disk = |i: usize, m: &str| Backup { tgt: m.into(), ..bk(&[["a0", "a1"][i]], ["s0", "s1"][i], &[]) };
        let two = |m: [&str; 2]| [disk(0, m[0]), disk(1, m[1])];
        let own: &[(&str, &str)] = &[("var/backups/a0", "old0\n"), ("var/backups/a1", "old1\n"), ("boot/a0", "-> ../var/backups/a0.eli"), ("boot/a1", "-> ../var/backups/a1.eli")];
        let crossed: &[(&str, &str)] = &[("var/backups/a0", "old0\n"), ("var/backups/a1", "old1\n"), ("boot/a0", "-> ../var/backups/a1.eli"), ("boot/a1", "-> ../var/backups/a0.eli")];
        let shifted: &[(&str, &str)] = &[("var/backups/a0", "old0\n"), ("boot/a0", "old\n"), ("boot/a1", "-> ../var/backups/a0.eli")];
        // Each provider has a right backup in /boot, by its new name, and nothing else is there.
        let right = |bs: &[Backup], what: &str| {
            let all = there();
            let boot: Vec<_> = all.iter().filter(|l| l.starts_with("boot/")).map(|l| (l.split([' ', '-']).next().unwrap().to_string(), l.rsplit_once(' ').unwrap().1.to_string())).collect();
            let mut want: Vec<_> = bs.iter().map(|b| (format!("boot/{}.eli", b.tgt), b.dev.clone())).collect();
            want.sort();
            assert_eq!(boot, want, "{what}: {all:?}");
        };
        let led = |new: &str, was: &str, now: &str| format!("warning: {new} is a new file (mode 600). {was} was a link to a backup that is {now} now. The new file's mode, owner, flags and ACL may not be the source's\n");
        if let Some(((pool, vlink), name, m, every)) = how {
            let (b, v) = (if pool { "/bootpool/boot" } else { "/boot" }, if vlink { "/var/bk" } else { "/var/backups" });
            let files = match name {
                "own" => own,
                "crossed" => crossed,
                _ => shifted,
            };
            let bs = two(m);
            let what = format!("{name}, {m:?}, {pool} {vlink}");
            fresh(pool, vlink, files);
            let said = go(&bs);
            right(&bs, &what);
            assert_eq!(folders(), [dir; 2], "{what}: the folders' flags");
            assert!(!said.contains("it is left as it is") && !said.contains("couldn't be written"), "{what}: {said}");
            if name == "own" && m == ["c0", "c1"] {
                let new = |i: usize| led(&format!("{b}/c{i}.eli"), &format!("{b}/a{i}.eli"), &format!("{v}/c{i}.eli"));
                assert_eq!(said, new(0) + &new(1));
            }
            // Again, and with other names.
            assert_eq!(go(&bs), "", "{what}, again");
            right(&bs, &what);
            for m2 in [["a2", "c1"], ["a0", "a1"], ["a1", "a0"]] {
                go(&two(m2));
                right(&two(m2), &format!("{what}, then {m2:?}"));
                assert_eq!(folders(), [dir; 2], "{what}, then {m2:?}: the folders' flags");
            }
            // Cut in either step, then both again, with the same names or others.
            for (i, m2) in [(0, m), (1, m), (0, ["c1", "a2"]), (1, ["c1", "a2"])] {
                for n in (1..).step_by(every.max(1)) {
                    if every == 0 {
                        break;
                    }
                    fresh(pool, vlink, files);
                    if i == 1 {
                        assert_eq!(step(&bs, WAYS[0], NEVER, "").0, Some(0));
                    }
                    let ended = step(&bs, WAYS[i], n, "before").0.is_some();
                    let want = kept();
                    let said = go(&two(m2));
                    assert_eq!(folders(), want, "{what}, step {i} cut before {n}, then {m2:?}: the folders' flags");
                    right(&two(m2), &format!("{what}, step {i} cut before {n}, then {m2:?}: {said}"));
                    if ended {
                        break;
                    }
                }
            }
            let _ = r.run("chmod -R u+w \"$1\"", &[t.to_str().unwrap()], &[]);
            return;
        }
        for (pool, vlink) in [(false, false), (true, false), (false, true), (true, true)] {
            let (b, v) = (if pool { "/bootpool/boot" } else { "/boot" }, if vlink { "/var/bk" } else { "/var/backups" });
            // One provider.
            fresh(pool, vlink, &[own[0], own[2]]);
            let one = [disk(0, "a1")];
            assert_eq!(go(&one), led(&format!("{b}/a1.eli"), &format!("{b}/a0.eli"), &format!("{v}/a1.eli")));
            assert_eq!(there(), ["boot/a1.eli /dev/s0", "var/backups/a1.eli /dev/s0"]);
            assert_eq!(go(&one), "");
            // A name that stays: written through.
            fresh(pool, vlink, own);
            assert_eq!(go(&two(["a0", "a1"])), "");
            assert!(["a0.eli", "a1.eli"].iter().all(|n| t.join("boot").join(n).is_symlink()));
            right(&two(["a0", "a1"]), "kept");
        }
        // Other links to nothing, and links out of the target, stay as they are, and it is said.
        let far = r.root.join("far.eli");
        std::fs::write(&far, "far\n").unwrap();
        for to in [far.to_str().unwrap(), "/var/backups/a0.eli", "/no/such.eli", "../var/backups/zz.eli", "../var/none/a0.eli", "../var/backups/none/a0.eli", "a0.eli"] {
            for pool in [false, true] {
                fresh(pool, false, &[own[0], own[1], ("boot/a0", &format!("-> {to}"))]);
                let is = std::fs::read_link(t.join("boot/a0.eli")).unwrap();
                for _ in 0..2 {
                    let said = go(&two(["a1", "a2"]));
                    assert!(said.starts_with(&format!("warning: {}/a0.eli is a link that leads out of the restored system while load runs, or to nothing: it is left as it is.", if pool { "/bootpool/boot" } else { "/boot" })) && said.lines().count() == 1, "{to}: {said}");
                    assert_eq!((std::fs::read_link(t.join("boot/a0.eli")).unwrap(), std::fs::read_dir(t.join("boot")).unwrap().count()), (is.clone(), 1), "{to}");
                }
                assert_eq!(std::fs::read_to_string(&far).unwrap(), "far\n");
            }
        }
        // The provider that it names had none in /var/backups, so nothing was moved there.
        fresh(false, false, &[own[1], ("boot/a1", "-> ../var/backups/a0.eli")]);
        assert!(go(&two(["a1", "a2"])).contains("warning: /boot/a1.eli is a link that leads out"));
        assert_eq!(there(), ["boot/a1.eli->../var/backups/a0.eli nothing", "var/backups/a2.eli /dev/s1"]);
        let _ = r.run("chmod -R u+w \"$1\"", &[t.to_str().unwrap()], &[]);
    }

    /// Fourth review, 2026-12-30: `/var/backups/a0.eli` a link to `/boot/a0.eli` led to nothing
    /// after both steps, as each renamed its own.  Now it is a file of its own; and the last
    /// step says which backup isn't its provider's, where two are one file.
    #[test]
    fn each_new_name_is_its_own_providers_or_said() {
        use crate::other::flags::tests::Rig;
        use std::os::unix::fs::symlink;
        let r = Rig::new("geli-backup-check");
        let (t, meta) = (r.root.join("t"), r.root.join("meta").display().to_string());
        let (var, boot) = (t.join("var/backups"), t.join("boot"));
        // Both steps, then the check: what they say, what the check says, and what is there.
        let go = |bs: &[Backup], files: &[(&str, &str)]| {
            let _ = std::fs::remove_dir_all(&t);
            std::fs::create_dir_all(&var).unwrap();
            std::fs::create_dir(&boot).unwrap();
            for (n, what) in files {
                let f = t.join(format!("{n}.eli"));
                match what.split_once(' ') {
                    Some(("->", to)) => symlink(to, f).unwrap(),
                    Some(("=", to)) => std::fs::hard_link(t.join(format!("{to}.eli")), f).unwrap(),
                    _ => std::fs::write(f, what).unwrap(),
                }
            }
            let target = t.to_str().unwrap();
            let mut said = String::new();
            for way in [&["/var", "/var/backups"][..], &["/boot"]] {
                let (ok, out) = r.run(&(backup_dir(target, way) + &backup_script(bs, &meta)), &[], &[]);
                assert!(ok, "{out}");
                said += &out;
            }
            let args = backup_check(target, bs);
            let (ok, last) = r.run(BACKUP_CHECK, &args.iter().map(String::as_str).collect::<Vec<_>>(), &[]);
            assert!(ok, "{last}");
            let mut there = Vec::new();
            for d in [&var, &boot] {
                for f in std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path()) {
                    let to = std::fs::read_link(&f).map(|l| format!("->{}", l.display())).unwrap_or_default();
                    there.push(format!("{}{to} {}", f.strip_prefix(&t).unwrap().display(), std::fs::read_to_string(&f).unwrap_or_default().trim()));
                }
            }
            there.sort();
            (said, last, there)
        };
        let warning = |f: &str, dev: &str| format!("warning: {f} isn't a backup of the GELI metadata that {dev} has now, though its name says so. Never give it to geli restore: the provider would be lost. On the restored system, delete it (if ls -ldo shows schg, uchg, sappnd or uappnd on its folder, first run chflags 0 on that, and set the flags again afterwards), then write it again: geli backup PROVIDER {f}\n");
        let changed = [bk(&["a0"], "a1", &[])];
        let kept = [bk(&["a0"], "a0", &[]), bk(&["a1"], "a1", &[])];
        // The two folders' names changed, one a link to the other.
        let (said, last, there) = go(&changed, &[("boot/a0", "old\n"), ("var/backups/a0", "-> ../../boot/a0.eli")]);
        assert_eq!(there, ["boot/a1.eli /dev/a1", "var/backups/a1.eli /dev/a1"]);
        assert!(said.starts_with("warning: /var/backups/a0.eli, an old provider's GELI metadata backup, was a link to /boot/a0.eli, ") && said.lines().count() == 1, "{said}");
        assert_eq!(last, "");
        // (The other way round: `a_link_to_a_backup_that_moved_gets_a_file`.)
        // One that keeps its GPT name led to one that doesn't.
        let (_, last, there) = go(&[bk(&["a0"], "a1", &["gpt_x"])], &[("boot/a0", "old\n"), ("var/backups/gpt_x", "-> ../../boot/a0.eli")]);
        assert_eq!((last, there), (warning("/var/backups/gpt_x.eli", "/dev/a1"), vec!["boot/a1.eli /dev/a1".to_string(), "var/backups/gpt_x.eli->../../boot/a0.eli ".to_string()]));
        // Two providers' backups that are one file, by a link and by two names, both kept.
        let (said, last, _) = go(&kept, &[("var/backups/a1", "old\n"), ("var/backups/a0", "-> a1.eli")]);
        assert_eq!((said, last), (String::new(), warning("/var/backups/a0.eli", "/dev/a0")));
        // (Fifth review: a next run leaves the file and the link; a file of its own was made.)
        for (file, link) in [("a1", "a0"), ("a0", "a1")] {
            let (said, last, _) = go(&kept, &[(&format!("boot/{file}"), "old\n"), (&format!("boot/{link}"), &format!("-> {file}.eli"))]);
            assert_eq!((said, last), (String::new(), warning("/boot/a0.eli", "/dev/a0")));
            let inode = || std::os::unix::fs::MetadataExt::ino(&std::fs::symlink_metadata(boot.join(format!("{file}.eli"))).unwrap());
            let was = inode();
            assert_eq!(r.run(&(backup_dir(t.to_str().unwrap(), &["/boot"]) + &backup_script(&kept, &meta)), &[], &[]), (true, String::new()));
            assert!(inode() == was && boot.join(format!("{link}.eli")).is_symlink(), "{file}");
        }
        let (said, last, _) = go(&kept, &[("boot/a1", "old\n"), ("boot/a0", "= boot/a1")]);
        assert_eq!((said, last), (String::new(), warning("/boot/a0.eli", "/dev/a0")));
        // Both have other names: each gets a file of its own.
        let (_, last, there) = go(&[bk(&["a0"], "a2", &[]), bk(&["a1"], "a3", &[])], &[("boot/a1", "old\n"), ("boot/a0", "= boot/a1")]);
        assert_eq!((last, there), (String::new(), vec!["boot/a2.eli /dev/a2".to_string(), "boot/a3.eli /dev/a3".to_string()]));
        // One of them stays: the other gets a file of its own.  The next run changes nothing.
        let stays = [bk(&["a0"], "a1", &[]), bk(&["a1"], "a2", &["gpt_b"])];
        let (_, last, _) = go(&stays, &[("boot/gpt_b", "old\n"), ("boot/a0", "= boot/gpt_b"), ("boot/a1", "old1\n")]);
        assert_eq!(last, "");
        let again = |bs: &[Backup]| r.run(&(backup_dir(t.to_str().unwrap(), &["/boot"]) + &backup_script(bs, &meta)), &[], &[]);
        assert_eq!(again(&stays), (true, String::new()));
        let is = |n: &str| std::fs::read_to_string(boot.join(n)).unwrap_or_default();
        assert_eq!((is("a1.eli").as_str(), is("gpt_b.eli").as_str()), ("/dev/a1\n", "/dev/a2\n"));
        // Fifth review: a second name of the source's own backup stays (a file of its own with
        // that metadata goes: an earlier run made it).  After a complete run, a run with other
        // names can't tell which of two that run made, and says so.
        let named = |tgt: &str| [Backup { tgt: tgt.into(), ..bk(&["a0"], "s0", &[]) }];
        let there = || {
            let mut v: Vec<_> = std::fs::read_dir(&boot).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
            v.sort();
            v
        };
        for (n, second) in [("mine", "/boot/mine.eli"), ("it's \\ mine ", r"'/boot/it'\''s \ mine .eli'")] {
            let _ = go(&named("a1"), &[("boot/a0", "old\n"), (&format!("boot/{n}"), "= boot/a0")]);
            assert_eq!(there(), ["a1.eli".to_string(), format!("{n}.eli")]);
            assert_eq!(again(&named("a1")), (true, String::new()));
            assert_eq!(there(), ["a1.eli".to_string(), format!("{n}.eli")]);
            let (ok, said) = again(&named("a2"));
            assert!(ok && said == format!("warning: the new GELI metadata backup of /dev/s0 had these names already: /boot/a1.eli {second}. If one of them is a name that the disk had in an earlier run of load, delete that one on the restored system\n"), "{said}");
            assert_eq!(there(), ["a1.eli".to_string(), "a2.eli".to_string(), format!("{n}.eli")]);
        }
        let _ = go(&named("a1"), &[("boot/a0", "old\n"), ("boot/x\ny", ""), ("boot/*", "junk\n")]);
        std::fs::copy(boot.join("a1.eli"), boot.join("a2.eli")).unwrap();
        assert_eq!(again(&named("a3")), (true, String::new()));
        assert_eq!(there(), ["*.eli", "a3.eli", "x\ny.eli"]);
        // An old one by a new provider's name, that nobody on the source had.
        let (_, last, there) = go(&changed, &[("boot/a1", "old\n")]);
        assert_eq!((last, there), (warning("/boot/a1.eli", "/dev/a1"), vec!["boot/a1.eli old".to_string()]));
        // An empty one is no backup, so the old one gets its name.
        let (said, last, there) = go(&changed, &[("boot/a0", "old\n"), ("boot/a1", "")]);
        assert_eq!((said, last, there), (String::new(), String::new(), vec!["boot/a1.eli /dev/a1".to_string()]));
        // A power cut can leave the file written under its old name, and not the second
        // name (hard stops of a VM on UFS, 2026-12-30): it still is the same file then.
        let _ = go(&[bk(&["b0"], "b0", &[])], &[("boot/a0", "/dev/a1\n")]);
        let inode = |n: &str| std::os::unix::fs::MetadataExt::ino(&std::fs::metadata(boot.join(n)).unwrap());
        let was = inode("a0.eli");
        let script = backup_dir(t.to_str().unwrap(), &["/boot"]) + &backup_script(&changed, &meta);
        assert_eq!(r.run(&script, &[], &[]), (true, String::new()));
        assert_eq!((inode("a1.eli"), boot.join("a0.eli").exists()), (was, false));
        // Out of the target: the steps say it.
        let far = r.root.join("far.eli");
        std::fs::write(&far, "far\n").unwrap();
        let (said, last, _) = go(&kept, &[("boot/a0", &format!("-> {}", far.display()))]);
        assert!(said.contains("is a link that leads out of the restored system") && last.is_empty(), "{said}{last}");
        assert_eq!(std::fs::read_to_string(&far).unwrap(), "far\n");
        // (Whole restores, 2026-12-31: also where nothing is there.  The last command said that
        // it isn't that provider's backup, though it is, on the restored system.)
        let (said, last, _) = go(&kept, &[("var/backups/a0", "old\n"), ("boot/a0", "-> /var/backups/a0.eli")]);
        assert!(said.contains("warning: /boot/a0.eli is a link that leads out of the restored system") && last.is_empty(), "{said}{last}");
    }

    /// Whole restores, 2026-12-30: `/var/backups/a0.eli` a link to `/boot/a1.eli`, no name
    /// changed, and `/boot/a1.eli` was a new file, without its mode, owner and flags.  A name
    /// that stays keeps its file on each run, though that has another provider's new salt by a
    /// link.  Where the two histories (another run's name, or the source's second name
    /// in the other folder) look the same, the contents come first, and a warning says it.
    #[test]
    fn a_name_that_stays_keeps_its_file() {
        use crate::other::flags::tests::Rig;
        use std::os::unix::fs::{PermissionsExt, symlink};
        let r = Rig::new("geli-stays");
        let (t, meta) = (r.root.join("t"), r.root.join("meta").display().to_string());
        // `~N`: a link to that name in the other folder, `=N` the same file as that there,
        // `>N` and `+N` the same in this one; else a file of its own, 640 and immutable.
        let source = |files: &[&str]| {
            if t.exists() {
                let _ = r.run("chmod -R u+w \"$1\"; rm -rf \"$1\"", &[t.to_str().unwrap()], &[]);
            }
            std::fs::create_dir_all(t.join("var/backups")).unwrap();
            std::fs::create_dir(t.join("boot")).unwrap();
            for f in files {
                let k = f.find(['~', '=', '>', '+']).unwrap_or(f.len());
                let (n, to) = (&f[..k], f.get(k + 1..).unwrap_or_default());
                let (dir, up, other) = if n.starts_with('b') { ("boot", "../var/backups", "var/backups") } else { ("var/backups", "../../boot", "boot") };
                let p = t.join(dir).join(format!("{}.eli", &n[1..]));
                match f.as_bytes().get(k) {
                    Some(b'~') => symlink(format!("{up}/{to}.eli"), p).unwrap(),
                    Some(b'>') => symlink(format!("{to}.eli"), p).unwrap(),
                    Some(b'=') => std::fs::hard_link(t.join(other).join(format!("{to}.eli")), p).unwrap(),
                    Some(_) => std::fs::hard_link(t.join(dir).join(format!("{to}.eli")), p).unwrap(),
                    None => {
                        std::fs::write(&p, "old\n").unwrap();
                        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o640)).unwrap();
                        r.flag(&p, "2");
                    }
                }
            }
        };
        // The devices stay, and the names are NAMES.
        let bs = |names: [&str; 2]| [0, 1].map(|i| Backup { tgt: names[i].into(), ..bk(&[["a0", "a1"][i]], ["s0", "s1"][i], &[]) });
        let step = |names, way: &[&str]| {
            let (ok, said) = r.run(&(backup_dir(t.to_str().unwrap(), way) + &backup_script(&bs(names), &meta)), &[], &[]);
            assert!(ok, "{said}");
            said
        };
        let (var, boot) = (&["/var", "/var/backups"][..], &["/boot"][..]);
        let there = || {
            let mut v = Vec::new();
            for (k, d) in [("v", "var/backups"), ("b", "boot")] {
                for f in std::fs::read_dir(t.join(d)).unwrap().map(|e| e.unwrap().path()) {
                    let n = f.file_name().unwrap().to_str().unwrap().trim_end_matches(".eli").to_string();
                    v.push(if f.is_symlink() {
                        format!("{k}{n}>")
                    } else {
                        let own = if std::fs::metadata(&f).unwrap().permissions().mode() & 0o577 == 0o400 { "new".to_string() } else { r.flags(&f).replace('2', "its") };
                        format!("{k}{n} {} {own}", std::fs::read_to_string(&f).unwrap().trim().trim_start_matches("/dev/"))
                    });
                }
            }
            v.sort();
            v.join(", ")
        };
        let check = |names| {
            let args = backup_check(t.to_str().unwrap(), &bs(names));
            let (_, last) = r.run(BACKUP_CHECK, &args.iter().map(String::as_str).collect::<Vec<_>>(), &[]);
            last.lines().map(|l| l.split(' ').nth(1).unwrap().replace("/var/backups/", "v").replace("/boot/", "b").replace(".eli", "")).collect::<Vec<_>>().join(" ")
        };
        let kept = ["a0", "a1"];
        // No name changed: what is there after each run, and what the last command names.
        for (files, want, not) in [
            // The case that was found, and the other way round.
            (&["ba0", "ba1", "va1", "va0~a1"][..], "ba0 s0 its, ba1 s1 its, va0>, va1 s1 its", "va0"),
            (&["va0", "va1", "ba1", "ba0~a1"], "ba0>, ba1 s1 its, va0 s0 its, va1 s0 its", "va1"),
            // Without the other file of the one that has the link.
            (&["ba1", "va0~a1"], "ba1 s1 its, va0>", "va0"),
            // Each other's.
            (&["ba0", "ba1", "va0~a1", "va1~a0"], "ba0 s0 its, ba1 s1 its, va0>, va1>", "va0 va1"),
            // In one folder: links, and two names of one file.
            (&["ba0", "ba1>a0"], "ba0 s1 its, ba1>", "ba0"),
            (&["ba1", "ba0>a1"], "ba0>, ba1 s1 its", "ba0"),
            (&["ba0", "ba1+a0"], "ba0 s1 its, ba1 s1 its", "ba0"),
            (&["ba0", "ba1"], "ba0 s0 its, ba1 s1 its", ""),
            // Second names of the provider's own.
            (&["ba0", "va0=a0", "ba1", "va1~a1"], "ba0 s0 its, ba1 s1 its, va0 s0 its, va1>", ""),
        ] {
            source(files);
            for run in 1..=3 {
                assert_eq!(step(kept, var) + &step(kept, boot), "", "{files:?}, run {run}");
                assert_eq!((there().as_str(), check(kept).as_str()), (want, not), "{files:?}, run {run}");
            }
        }
        // One of the two names of one file changes: that provider gets a file of its own.
        source(&["ba0", "ba1+a0"]);
        let said = step(["a0", "c1"], boot);
        let c1 = "warning: /boot/c1.eli is a new file (mode 600). Its mode, owner, flags and ACL may not be the source's\nwarning: /boot/a1.eli, an old provider's GELI metadata backup, has another name too (";
        assert!(said.starts_with(c1) && said.lines().count() == 2, "{said}");
        assert_eq!((there().as_str(), check(["a0", "c1"]).as_str()), ("ba0 s0 its, bc1 s1 new", ""));
        // The name that a link leads to changes: the link becomes a file, and that is said.
        source(&["ba0", "ba1>a0"]);
        assert_eq!(step(["c0", "a1"], boot), "warning: /boot/a1.eli is a new file (mode 600). It was a link to a backup that has another name now. Its mode, owner, flags and ACL may not be the source's\n");
        assert_eq!(there(), "ba1 s1 new, bc0 s0 its");
        let new = |f: &str, now: &str| format!("warning: {f} is a new file (mode 600). The file that had this name held another provider's new metadata, and is {now} now, so the mode, owner, flags and ACL of these two may not be the source's\n");
        // History A: one file for two providers, by a second name in the other folder; no
        // name changes.
        source(&["va1", "ba0=a1"]);
        assert_eq!(step(kept, var), "");
        let before = there();
        assert_eq!(step(kept, boot), new("/boot/a0.eli", "/boot/a1.eli"));
        assert_eq!((there().as_str(), check(kept).as_str()), ("ba0 s0 new, ba1 s1 its, va1 s1 its", ""));
        assert_eq!((step(kept, var) + &step(kept, boot), there().as_str()), (String::new(), "ba0 s0 new, ba1 s1 its, va1 s1 its"));
        // History B: both names are the second provider's, and the run before gave it the
        // first one's.  /boot looks as in A.
        source(&["va1", "ba1=a1"]);
        assert_eq!(step(["c0", "a0"], var) + &step(["c0", "a0"], boot), "");
        assert_eq!(there(), "ba0 s1 its, va0 s1 its");
        assert_eq!(step(kept, var), new("/var/backups/a0.eli", "/var/backups/a1.eli"));
        assert_eq!((before.as_str(), there().as_str()), ("ba0 s1 its, va1 s1 its", "ba0 s1 its, va0 s0 new, va1 s1 its"));
        assert_eq!(step(kept, boot), new("/boot/a0.eli", "/boot/a1.eli"));
        assert_eq!((there().as_str(), check(kept).as_str()), ("ba0 s0 new, ba1 s1 its, va0 s0 new, va1 s1 its", ""));
        // A link, and a cut between the folders; then only the link's name changes.
        source(&["ba1", "va0~a1"]);
        assert_eq!(step(kept, var), "");
        let _ = step(["c0", "a1"], var);
        assert_eq!(there(), "ba1 s0 its, vc0 s0 new");
        assert_eq!(step(["c0", "a1"], boot), new("/boot/a1.eli", "/boot/c0.eli"));
        assert_eq!((there().as_str(), check(["c0", "a1"]).as_str()), ("ba1 s1 new, bc0 s0 its, vc0 s0 new", ""));
        // Sixth review and whole restores, 2026-12-30.  Which files are there after the last
        // run, and what is said: FILE, `>` and what the file that had its name is now, if known.
        let news = |said: &str| {
            let short = |f: &str| f.replace("/var/backups/", "v").replace("/boot/", "b").replace("/bootpool", "").replace(".eli", "");
            let line = |l: &str| {
                let l = l.strip_prefix("warning: ")?;
                let (f, why) = l.split_once(" is a new file (mode 600). ")?;
                let why = why.strip_suffix(" may not be the source's")?;
                if let Some((link, rest)) = why.split_once(" was a link to a backup that is ") {
                    return Some(format!("{} (link {}, {})", short(f), short(link), short(rest.strip_suffix(" now. The new file's mode, owner, flags and ACL")?)));
                }
                let held = |w: &str| Some(w.strip_prefix("The file that had ")?.split_once(" name held another provider's new metadata").map(|(w, r)| (w.to_string(), r.to_string()))?);
                Some(match held(why) {
                    None if why == "Its mode, owner, flags and ACL" => short(f),
                    None => return None,
                    Some((which, rest)) if rest == ". The new file's mode, owner, flags and ACL" => format!("{} ({which})", short(f)),
                    Some((which, rest)) => format!("{} ({which}, {})", short(f), short(rest.strip_prefix(", and is ")?.strip_suffix(" now, so the mode, owner, flags and ACL of these two")?)),
                })
            };
            said.lines().map(|l| line(l).unwrap_or_else(|| l.to_string())).collect::<Vec<_>>().join("; ")
        };
        let mut bad = Vec::new();
        for (what, files, pool, runs, want, says) in [
            // The other provider has a file of its own there too, so the shared one only loses
            // this name.  It had lost its flags with it, and the warning named the wrong file.
            // (Both ways, as one looks before the other.)
            ("case A", &["va0", "ba1=a0", "ba0!"][..], false, &[kept][..], "ba0 s0 400000, ba1 s1 new, va0 s0 its", "ba1 (this)"),
            ("case A", &["va1", "ba0=a1", "ba1!"], false, &[kept], "ba0 s0 new, ba1 s1 400000, va1 s1 its", "ba0 (this)"),
            ("case A, again", &["va1", "ba0=a1", "ba1!"], false, &[kept, kept], "ba0 s0 new, ba1 s1 400000, va1 s1 its", ""),
            // 1: one file for two, and both names change.
            ("1, in the other folder", &["va0", "ba1=a0"], false, &[["c0", "c1"]], "bc0 s0 its, bc1 s1 new, vc0 s0 its", "bc1 (its old, bc0)"),
            ("1, half", &["va0", "ba1=a0"], false, &[["a0", "a2"]], "ba0 s0 its, ba2 s1 new, va0 s0 its", "ba2 (its old, ba0)"),
            ("1, in one folder", &["va0", "va1+a0"], false, &[["c0", "c1"]], "vc0 s0 its, vc1 s1 new", "vc1"),
            // 2: a link in the other folder leads there, and the names shift, or are swapped.
            // (It was left, and s0 had no backup in /boot.)
            ("2, shift", &["va1", "ba0~a1"], false, &[kept, ["a1", "a2"]], "ba1 s0 new, va2 s1 its", "ba1 (link ba0, va2)"),
            ("2, swap", &["va1", "ba0~a1"], false, &[kept, ["a1", "a0"]], "ba1 s0 new, va0 s1 its", "ba1 (link ba0, va0)"),
            // 3: /boot in a pool of its own is one folder with two paths.
            ("3", &["ba0"], true, &[["a1", "a2"], ["a1", "a2"]], "ba1 s0 its", ""),
            // One that had none gets one, and that is said, whether its name stays or not.
            ("none", &["ba0"], false, &[["a1", "a2"], ["c0", "c1"]], "bc0 s0 its, bc1 s1 new", "bc1 (its old, bc0)"),
            ("none", &["ba0"], false, &[["a1", "a2"], ["a0", "a1"]], "ba0 s0 its, ba1 s1 new", "ba1 (this, ba0)"),
        ] {
            source(&files.iter().map(|f| f.trim_end_matches('!')).collect::<Vec<_>>());
            for f in files.iter().filter_map(|f| f.strip_suffix('!')) {
                r.flag(&t.join(format!("boot/{}.eli", &f[1..])), "400000");
            }
            if pool {
                std::fs::create_dir(t.join("bootpool")).unwrap();
                std::fs::rename(t.join("boot"), t.join("bootpool/boot")).unwrap();
                symlink("bootpool/boot", t.join("boot")).unwrap();
            }
            let mut said = String::new();
            for names in runs {
                said = step(*names, var) + &step(*names, boot);
            }
            let got = news(&said);
            if (there().as_str(), got.as_str()) != (want, says) {
                bad.push(format!("{what} {files:?}: {}; said: {got}", there()));
            }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    /// Review, 2026-12-29: a backup, or /var/backups, that is a link out of the target led
    /// into the rescue system here, and its file was written over or got other flags.
    #[test]
    fn a_backups_link_out_of_the_target_is_left_and_said() {
        use crate::other::flags::tests::Rig;
        use std::os::unix::fs::symlink;
        let r = Rig::new("geli-backup-links");
        let (t, meta) = (r.root.join("t"), r.root.join("meta").display().to_string());
        let (far, d) = (r.root.join("far.eli"), t.join("var/backups"));
        let moved = [Backup { src: "ada0p4".into(), dev: "/dev/ada1p4".into(), tgt: "ada1p4".into(), cands: vec!["ada0p4".into()], labels: vec![] }];
        let same = [Backup { src: "ada0p4".into(), dev: "/dev/ada0p4".into(), tgt: "ada0p4".into(), cands: vec!["ada0p4".into()], labels: vec![] }];
        let go = |bs: &[Backup]| r.run(&(backup_dir(t.to_str().unwrap(), &["/var", "/var/backups"]) + &backup_script(bs, &meta)), &[], &[]);
        let new = || {
            let _ = std::fs::remove_dir_all(&t);
            std::fs::create_dir_all(&d).unwrap();
            let _ = std::fs::remove_file(&far);
            std::fs::write(&far, "far\n").unwrap();
            r.flag(&far, "400000");
            r.calls();
        };
        let text = |f: &std::path::Path| std::fs::read_to_string(f).unwrap();
        let link = |f: &std::path::Path| std::fs::read_link(f).is_ok();
        let away = |f: &str, said: &str| said.contains(&format!("warning: /var/backups/{f} is a link that leads out of the restored system while load runs"));
        // The backup itself, with its name kept and with another; its file there or not.
        for bs in [&same, &moved] {
            for there in [true, false] {
                new();
                symlink(if there { &far } else { std::path::Path::new("/no/such.eli") }, d.join("ada0p4.eli")).unwrap();
                let (ok, said) = go(bs);
                assert!(ok && away("ada0p4.eli", &said) && said.lines().count() == 1, "{said}");
                assert!(said.ends_with("write it again: geli backup PROVIDER /var/backups/ada0p4.eli (if ls -lo shows schg, uchg, sappnd or uappnd on the file it leads to, first run chflags 0 on that, and set the flags again afterwards)\n"), "{said}");
                assert_eq!((text(&far).as_str(), r.calls(), std::fs::read_dir(&d).unwrap().count()), ("far\n", 0, 1));
                assert!(link(&d.join("ada0p4.eli")));
            }
        }
        // The new name is one: nothing is written, and the old one stays.
        for there in [true, false] {
            new();
            std::fs::write(d.join("ada0p4.eli"), "old\n").unwrap();
            symlink(if there { far.clone() } else { r.root.join("none") }, d.join("ada1p4.eli")).unwrap();
            let (ok, said) = go(&moved);
            assert!(ok && away("ada1p4.eli", &said) && said.contains("warning: the new GELI metadata backup of /dev/ada1p4 couldn't be written in /var/backups"), "{said}");
            assert_eq!((text(&far).as_str(), text(&d.join("ada0p4.eli")).as_str(), r.calls()), ("far\n", "old\n", 0));
            assert!(!r.root.join("none").exists());
        }
        // One that stays in the target is written through, as before.
        new();
        std::fs::write(t.join("var/k"), "old\n").unwrap();
        symlink("../k", d.join("ada0p4.eli")).unwrap();
        assert_eq!(go(&same), (true, String::new()));
        assert!(link(&d.join("ada0p4.eli")) && text(&t.join("var/k")) == "/dev/ada0p4\n");
        // The folder: out of the target, to nothing, in the target, not there.
        let out = r.root.join("out");
        std::fs::create_dir(&out).unwrap();
        std::fs::write(out.join("ada0p4.eli"), "far\n").unwrap();
        for to in [out.clone(), "/no/such".into()] {
            new();
            std::fs::remove_dir(&d).unwrap();
            symlink(to, &d).unwrap();
            let (ok, said) = go(&same);
            assert!(ok && said.starts_with("warning: /var/backups is reached by a link that leads out of the restored system while load runs (to "), "{said}");
            // From whole restores, 2026-12-29: that command fails where the file has schg.
            assert!(said.ends_with("geli backup PROVIDER FILE (if ls -lo shows schg, uchg, sappnd or uappnd on FILE, first run chflags 0 FILE, and set the flags again afterwards)\n"), "{said}");
            assert_eq!(text(&out.join("ada0p4.eli")), "far\n");
        }
        new();
        std::fs::remove_dir(&d).unwrap();
        assert_eq!(go(&same), (true, String::new()));
        std::fs::create_dir(t.join("b")).unwrap();
        std::fs::write(t.join("b/ada0p4.eli"), "old\n").unwrap();
        symlink("../b", &d).unwrap();
        assert_eq!(go(&same), (true, String::new()));
        assert_eq!(text(&t.join("b/ada0p4.eli")), "/dev/ada0p4\n");
    }

    /// A fake geli (and dd) for `backup_script`'s runs: geli writes its
    /// device into the backup, failing for the device $FAIL names; dd
    /// fails with $FAIL "dd".
    fn backup_bin(tmp: &std::path::Path) -> String {
        let bin = tmp.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        for (n, body) in [
            ("geli", format!("#!/bin/sh\n[ \"$1 $2\" != \"backup $FAIL\" ] || exit 1\n{}", crate::other::flags::tests::GELI)),
            ("dd", "#!/bin/sh\n[ \"$FAIL\" != dd ] || exit 1\nexec /usr/bin/dd \"$@\"\n".to_string()),
            ("stat", "#!/bin/sh\n[ \"$1 $2\" != \"-f %z\" ] || exec /usr/bin/stat -c %s \"$3\"\necho 0\n".to_string()),
        ] {
            std::fs::write(bin.join(n), body).unwrap();
            crate::testutil::executable(bin.join(n));
        }
        format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default())
    }

    /// `backup_script` run in `d` once per entry of `fails`: each run's
    /// success, then the directory's files as (name, "content mode").
    fn backup_runs(
        d: &std::path::Path,
        bs: &[Backup],
        path: &str,
        fails: &[&str],
    ) -> (Vec<bool>, Vec<(String, String)>) {
        use std::os::unix::fs::PermissionsExt;
        let meta = d.with_extension("meta").display().to_string();
        let mut ok = Vec::new();
        for fail in fails {
            let o = std::process::Command::new("sh")
                .arg("-c")
                .arg(format!("t={}; b={}; {}", d.parent().unwrap().display(), d.display(), backup_script(bs, &meta)))
                .env("PATH", path)
                .env("FAIL", fail)
                .output()
                .unwrap();
            ok.push(o.status.success());
            assert!(!std::path::Path::new(&meta).exists());
        }
        let mut l: Vec<(String, String)> = std::fs::read_dir(d)
            .unwrap()
            .map(|e| {
                let e = e.unwrap();
                let m = e.metadata().unwrap().permissions().mode() & 0o777;
                let c = std::fs::read_to_string(e.path()).unwrap();
                (e.file_name().to_string_lossy().to_string(), format!("{} {m:o}", c.trim()))
            })
            .collect();
        l.sort();
        (ok, l)
    }

    /// A GPT name two providers have (a label repeated; a disk copied
    /// whole, its GUIDs too) is neither's, unless one was attached by it:
    /// GEOM gives the node to whichever it tastes first.  A mirror whose
    /// members share a label leaves a backup under it as it is, each
    /// member's own backup renamed for its new device, never both written
    /// to the one name.
    #[test]
    fn a_gpt_name_two_providers_have_is_neithers() {
        let pv = |provider: &str, gpt: &[&str]| Prov {
            src: provider.trim_end_matches(".eli").replace('/', "_"),
            provider: provider.into(),
            rec: Value::Null,
            meta: None,
            names: vec![],
            gpt_names: gpt.iter().map(|n| (*n).to_string()).collect(),
            disk_sector: 512,
            size: 0,
        };
        let provs = [
            pv("vtbd0p4.eli", &["gpt/dup", "gptid/aaa"]),
            pv("vtbd1p4.eli", &["gpt/dup", "gptid/bbb"]),
            pv("gpt/own.eli", &["gpt/own", "gptid/ccc"]),
            pv("vtbd3p4.eli", &["gpt/own", "gptid/ccc"]),
            pv("vtbd4p4.eli", &["gpt/solo"]),
        ];
        let v = |n: &[&str]| n.iter().map(|x| (*x).to_string()).collect::<Vec<_>>();
        assert_eq!(
            gpt_owned(&provs),
            vec![v(&["gptid/aaa"]), v(&["gptid/bbb"]), v(&["gpt/own"]), v(&[]), v(&["gpt/solo"])]
        );

        let tmp = crate::testutil::TempDir::new("geli-gpt-dup");
        let path = backup_bin(tmp.path());
        let d = tmp.path().join("m");
        std::fs::create_dir_all(&d).unwrap();
        for h in ["gpt_dup", "vtbd0p4", "vtbd1p4"] {
            std::fs::write(d.join(format!("{h}.eli")), "old").unwrap();
        }
        let bk = |src: &str, dev: &str, gid: &str| Backup {
            src: src.into(),
            dev: format!("/dev/{dev}"),
            tgt: dev.into(),
            cands: vec![src.into()],
            labels: vec![gid.into()],
        };
        let shift = [bk("vtbd0p4", "vtbd1p4", "gptid_aaa"), bk("vtbd1p4", "vtbd2p4", "gptid_bbb")];
        let (ok, l) = backup_runs(&d, &shift, &path, &["", ""]);
        assert_eq!(ok, vec![true, true]);
        let names: Vec<String> = l.iter().map(|(n, c)| format!("{n} {}", c.split(' ').next().unwrap())).collect();
        assert_eq!(names, vec!["gpt_dup.eli old", "vtbd1p4.eli /dev/vtbd1p4", "vtbd2p4.eli /dev/vtbd2p4"]);
    }

    /// A provider whose source attached it by a GPT name, or whose source
    /// backup `geli init -B` wrote under one (gpt_LABEL.eli, gptid_UUID.eli):
    /// the restored table keeps the labels and partition GUIDs, so the new
    /// backup keeps the source's name, written over in place (the
    /// directory's times kept); a source backup under the device's name is
    /// renamed for the new device as before.  Mirrors mixing the two, names
    /// shifted or swapped, end with each provider's fresh backup under its
    /// source's kind of name and no old one; every case ends the same after
    /// a second run, a failed run changes nothing, and a run stopped while
    /// writing ends, retried, as one that never stopped.
    #[test]
    fn a_backup_under_a_gpt_name_keeps_it() {
        use std::os::unix::fs::PermissionsExt;
        let tmp = crate::testutil::TempDir::new("geli-gpt-backup");
        let path = backup_bin(tmp.path());
        const U0: &str = "gptid_0e1d2c3b-0000-4000-8000-00000000000a";
        let bk = |src: &str, dev: &str, labels: &[&str]| Backup {
            src: src.into(),
            dev: format!("/dev/{dev}"),
            tgt: dev.into(),
            cands: vec![src.into()],
            labels: labels.iter().map(|l| (*l).to_string()).collect(),
        };
        let dir = |name: &str, have: &[&str]| {
            let d = tmp.path().join(name);
            std::fs::create_dir_all(&d).unwrap();
            for h in have {
                let x = d.join(format!("{h}.eli"));
                std::fs::write(&x, "old").unwrap();
                std::fs::set_permissions(&x, std::fs::Permissions::from_mode(0o600)).unwrap();
            }
            d
        };
        let f = |v: &[(&str, &str)]| -> Vec<(String, String)> {
            v.iter().map(|(a, b)| ((*a).to_string(), (*b).to_string())).collect()
        };
        let one = [bk("vtbd0p4", "vtbd1p4", &["gpt_disk0", U0])];
        // Label-named: kept, in place, the directory's times kept; again.
        let d = dir("label", &["gpt_disk0", "other"]);
        assert!(std::process::Command::new("touch").args(["-t", "200101010000"]).arg(&d).status().unwrap().success());
        let before = std::fs::metadata(&d).unwrap().modified().unwrap();
        let want = f(&[("gpt_disk0.eli", "/dev/vtbd1p4 600"), ("other.eli", "old 600")]);
        assert_eq!(backup_runs(&d, &one, &path, &["", ""]), (vec![true, true], want));
        assert_eq!(std::fs::metadata(&d).unwrap().modified().unwrap(), before);
        // By partition GUID: that name kept.
        let d = dir("gptid", &[U0]);
        let want = f(&[(&format!("{U0}.eli"), "/dev/vtbd1p4 600")]);
        assert_eq!(backup_runs(&d, &one, &path, &["", ""]), (vec![true, true], want));
        // Both GPT names: the first kept, the other (stale) removed.
        let d = dir("bothgpt", &["gpt_disk0", U0]);
        let want = f(&[("gpt_disk0.eli", "/dev/vtbd1p4 600")]);
        assert_eq!(backup_runs(&d, &one, &path, &["", ""]), (vec![true, true], want));
        // Device-named, the partition labelled: the new device's name, as
        // before; again.
        let d = dir("device", &["vtbd0p4"]);
        let want = f(&[("vtbd1p4.eli", "/dev/vtbd1p4 600")]);
        assert_eq!(backup_runs(&d, &one, &path, &["", ""]), (vec![true, true], want.clone()));
        // A device name and a GPT name both: the GPT name kept, the stale
        // device one removed.
        let d = dir("devlabel", &["vtbd0p4", "gpt_disk0"]);
        let want = f(&[("gpt_disk0.eli", "/dev/vtbd1p4 600")]);
        assert_eq!(backup_runs(&d, &one, &path, &["", ""]), (vec![true, true], want));
        // The device's name kept (same disk) and a GPT one: the stale
        // device one goes.
        let same = [bk("vtbd0p4", "vtbd0p4", &["gpt_disk0"])];
        let d = dir("samedev", &["vtbd0p4", "gpt_disk0"]);
        let want = f(&[("gpt_disk0.eli", "/dev/vtbd0p4 600")]);
        assert_eq!(backup_runs(&d, &same, &path, &["", ""]), (vec![true, true], want));
        // None there: nothing written.
        let d = dir("none", &[]);
        assert_eq!(backup_runs(&d, &one, &path, &["", ""]), (vec![true, true], vec![]));
        // The backup fails: nothing changes; the retry ends as one run.
        let d = dir("labelbad", &["gpt_disk0"]);
        assert_eq!(
            backup_runs(&d, &one, &path, &["/dev/vtbd1p4", ""]),
            (vec![false, true], f(&[("gpt_disk0.eli", "/dev/vtbd1p4 600")]))
        );

        // A mirror, names shifted (vtbd0p4 -> vtbd1p4 -> vtbd2p4), both
        // providers labelled.
        let shift = [bk("vtbd0p4", "vtbd1p4", &["gpt_disk0"]), bk("vtbd1p4", "vtbd2p4", &["gpt_disk1"])];
        // Both label-named: each kept in place, nothing else written.
        let d = dir("m-labels", &["gpt_disk0", "gpt_disk1"]);
        assert!(std::process::Command::new("touch").args(["-t", "200101010000"]).arg(&d).status().unwrap().success());
        let before = std::fs::metadata(&d).unwrap().modified().unwrap();
        let both = f(&[("gpt_disk0.eli", "/dev/vtbd1p4 600"), ("gpt_disk1.eli", "/dev/vtbd2p4 600")]);
        assert_eq!(backup_runs(&d, &shift, &path, &["", ""]), (vec![true, true], both));
        assert_eq!(std::fs::metadata(&d).unwrap().modified().unwrap(), before);
        // The first label-named, the second device-named under the first's
        // new device name: vtbd1p4.eli is the second's old backup, never
        // taken for the first's new one.
        let mixed = f(&[("gpt_disk0.eli", "/dev/vtbd1p4 600"), ("vtbd2p4.eli", "/dev/vtbd2p4 600")]);
        let d = dir("m-mixed", &["gpt_disk0", "vtbd1p4"]);
        assert_eq!(backup_runs(&d, &shift, &path, &["", ""]), (vec![true, true], mixed.clone()));
        let d = dir("m-mixedbad", &["gpt_disk0", "vtbd1p4"]);
        assert_eq!(
            backup_runs(&d, &shift, &path, &["/dev/vtbd2p4"]),
            (vec![false], f(&[("gpt_disk0.eli", "old 600"), ("vtbd1p4.eli", "old 600")]))
        );
        assert_eq!(backup_runs(&d, &shift, &path, &["dd", "/dev/vtbd1p4", "", ""]).1, mixed);
        // The other way round: the first device-named, the second
        // label-named.  vtbd1p4.eli is the first's new name; the second's
        // old device name (vtbd1p4) is not its to remove.
        let rev = f(&[("gpt_disk1.eli", "/dev/vtbd2p4 600"), ("vtbd1p4.eli", "/dev/vtbd1p4 600")]);
        let d = dir("m-rev", &["vtbd0p4", "gpt_disk1"]);
        assert_eq!(backup_runs(&d, &shift, &path, &["", ""]), (vec![true, true], rev.clone()));
        let d = dir("m-revcut", &["vtbd0p4", "gpt_disk1"]);
        assert_eq!(backup_runs(&d, &shift, &path, &["dd", "/dev/vtbd2p4", "", ""]), (vec![false, false, true, true], rev));
        // Both device-named while the partitions are labelled: as an
        // unlabelled mirror's, through .bko-had (a stopped run retried).
        let devs = f(&[("vtbd1p4.eli", "/dev/vtbd1p4 600"), ("vtbd2p4.eli", "/dev/vtbd2p4 600")]);
        let d = dir("m-devs", &["vtbd0p4", "vtbd1p4"]);
        assert_eq!(backup_runs(&d, &shift, &path, &["", ""]), (vec![true, true], devs.clone()));
        let d = dir("m-devscut", &["vtbd0p4", "vtbd1p4"]);
        assert_eq!(backup_runs(&d, &shift, &path, &["dd", "/dev/vtbd2p4", ""]), (vec![false, false, true], devs));
        // A labelled provider beside an unlabelled one, names swapped
        // (ada0p4 <-> ada1p4): the first label-named, the second
        // device-named under the first's new device name.
        let swap = [bk("ada0p4", "ada1p4", &["gpt_disk0"]), bk("ada1p4", "ada0p4", &[])];
        let d = dir("m-swap", &["gpt_disk0", "ada1p4"]);
        assert_eq!(
            backup_runs(&d, &swap, &path, &["dd", "", ""]),
            (vec![false, true, true], f(&[("ada0p4.eli", "/dev/ada0p4 600"), ("gpt_disk0.eli", "/dev/ada1p4 600")]))
        );
        let d = dir("m-swapdev", &["ada0p4", "ada1p4"]);
        assert_eq!(
            backup_runs(&d, &swap, &path, &["", ""]),
            (vec![true, true], f(&[("ada0p4.eli", "/dev/ada0p4 600"), ("ada1p4.eli", "/dev/ada1p4 600")]))
        );
    }

    /// The plan's backup scripts check the provider's GPT names: the
    /// partition's label's and its partition GUID's (gpt_zfs0, gptid_...),
    /// the label's first.
    #[test]
    fn the_boot_stage_checks_the_providers_gpt_names() {
        use crate::load::Stage;
        let b = plan(zfs_on_geli(|_| {}), &[]);
        let bt = stage(&b, Stage::Boot);
        let bk = bt.iter().find(|x| x.contains("/var/backups")).unwrap();
        assert!(
            bk.contains("n0=vtbd1p3; ! ours \"$b\"/'\\''gptid_bc000000-0000-4000-8000-000000000004.eli'\\'' || n0='\\''gptid_bc000000-0000-4000-8000-000000000004'\\''; ! ours \"$b\"/'\\''gpt_zfs0.eli'\\'' || n0='\\''gpt_zfs0'\\''; "),
            "{bk}"
        );
        assert!(bk.contains("; do away \"$x\"; done; each 0 /dev/vtbd1p3 \"$s0\" \"$n0\" vtbd0p3 '\\''gpt_zfs0'\\'' '\\''gptid_bc000000-0000-4000-8000-000000000004'\\'' . vtbd1p3; "), "{bk}");
    }

    /// The boot-pool layout's ESP (F11): fstab says /boot/efi, /boot being
    /// a link to bootpool/boot, and the source had it mounted at
    /// /bootpool/boot/efi (`mount -p`, resolved).  The mount stage mounts it
    /// there, so its directory doesn't stand where the restore makes the
    /// link, and the restore spares that msdosfs root's errors; a source
    /// whose mount is fstab's own path is mounted there as before.
    #[test]
    fn an_esp_below_a_link_is_mounted_where_the_source_had_it() {
        use crate::load::Stage;
        let text = std::fs::read_to_string(format!(
            "{}/tests/corpus/freebsd15-geli/src.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let k = [
            "--key-file",
            "vtbd0p3=/k/geli.pass",
            "--repo",
            "/root/repo",
            "--password-file",
            "/root/pw",
            "--archiver",
            "/root/rustic-bko",
        ];
        let moved = text.replace("\"target\": \"/boot/efi\"", "\"target\": \"/bootpool/boot/efi\"");
        assert_ne!(moved, text);
        let b = plan(j(&moved), &k);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        let m = stage(&b, Stage::Mount);
        assert!(
            m.contains(&"mkdir -p /mnt/bko-target/bootpool/boot/efi".to_string()),
            "{m:?}"
        );
        assert!(
            m.iter().any(|x| x.starts_with("mount -t msdosfs") && x.ends_with(" /mnt/bko-target/bootpool/boot/efi")),
            "{m:?}"
        );
        assert!(!m.iter().any(|x| x.contains("/mnt/bko-target/boot/efi")), "{m:?}");
        let fat: String = b
            .stage(Stage::Restore)
            .iter()
            .filter_map(|c| c.stdin.clone())
            .collect();
        assert!(fat.contains("[WARN] restore bootpool/boot/efi: chmod failed."), "{fat}");
        assert!(!fat.contains("[WARN] restore boot/efi: chmod failed."), "{fat}");
        let r = stage(&b, Stage::Restore).join("\n");
        assert!(r.contains("the root of /bootpool/boot/efi: msdosfs"), "{r}");
        // As fstab says, where the source had it there.
        let b = plan(j(&text), &k);
        let m = stage(&b, Stage::Mount);
        assert!(m.contains(&"mkdir -p /mnt/bko-target/boot/efi".to_string()), "{m:?}");
        assert!(!m.iter().any(|x| x.contains("bootpool")), "{m:?}");
        // A mount elsewhere whose last component isn't fstab's: fstab's.
        let other = text.replace("\"target\": \"/boot/efi\"", "\"target\": \"/mnt/esp\"");
        let m = stage(&plan(j(&other), &k), Stage::Mount);
        assert!(m.contains(&"mkdir -p /mnt/bko-target/boot/efi".to_string()), "{m:?}");
    }

    /// The restored zpool.cache files: every pool's cachefile set to one in
    /// load's own directory, and each given its contents, where it
    /// really is (/boot a relative link into bootpool); one leading outside
    /// the target is left; two paths to one file are one.
    #[test]
    fn every_zpool_cache_names_the_new_pools() {
        use crate::load::Stage;
        use std::os::unix::fs::PermissionsExt;
        let text = std::fs::read_to_string(format!(
            "{}/tests/corpus/freebsd15-geli/src.json",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        let b = plan(j(&text), &["--key-file", "vtbd0p3=/k/geli.pass"]);
        let script = b
            .stage(Stage::Boot)
            .iter()
            .find(|c| c.argv.get(2).is_some_and(|a| a.contains("zpool set cachefile")))
            .map(|c| c.argv[2].clone())
            .unwrap_or_else(|| panic!("{:?}", stage(&b, Stage::Boot)));
        assert!(script.contains("set_cache zroot || exit 1; "), "{script}");
        let tmp = crate::testutil::TempDir::new("zpool-cache");
        let root = std::fs::canonicalize(tmp.path()).unwrap();
        let bin = root.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let log = root.join("zpool.log");
        std::fs::write(
            bin.join("zpool"),
            format!(
                "#!/bin/sh\n[ \"$1\" = set ] || exit 1\necho \"$*\" >>{}\necho \"$3\" >\"${{2#cachefile=}}\"\n",
                log.display()
            ),
        )
        .unwrap();
        crate::testutil::executable(bin.join("zpool"));
        for (name, text) in [("fsync", ""), ("stat", "echo 0\n")] {
            std::fs::write(bin.join(name), format!("#!/bin/sh\n{text}")).unwrap();
            crate::testutil::executable(bin.join(name));
        }
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
        let own = root.join("run").display().to_string();
        std::fs::create_dir_all(&own).unwrap();
        let set = format!("set cachefile={own}/zpool.cache zroot\n");
        let run = |t: &std::path::Path| {
            let _ = std::fs::remove_file(&log);
            let o = std::process::Command::new("sh")
                .arg("-c")
                .arg(script.replace("/mnt/bko-target", &t.display().to_string()).replace(crate::load::RUN_DIR, &own))
                .env("PATH", &path)
                .output()
                .unwrap();
            assert!(o.status.success(), "{o:?}");
            (
                std::fs::read_to_string(&log).unwrap_or_default(),
                String::from_utf8_lossy(&o.stderr).to_string(),
            )
        };
        // Both, /boot a relative link into the boot pool.
        let t = root.join("t");
        std::fs::create_dir_all(t.join("etc/zfs")).unwrap();
        std::fs::create_dir_all(t.join("bootpool/boot/zfs")).unwrap();
        std::os::unix::fs::symlink("bootpool/boot", t.join("boot")).unwrap();
        std::fs::write(t.join("etc/zfs/zpool.cache"), "old").unwrap();
        std::fs::write(t.join("bootpool/boot/zfs/zpool.cache"), "old").unwrap();
        std::fs::set_permissions(
            t.join("bootpool/boot/zfs/zpool.cache"),
            std::fs::Permissions::from_mode(0o640),
        )
        .unwrap();
        let (l, _) = run(&t);
        assert_eq!(l, set);
        assert_eq!(std::fs::read_to_string(t.join("etc/zfs/zpool.cache")).unwrap(), "zroot\n");
        assert_eq!(
            std::fs::read_to_string(t.join("bootpool/boot/zfs/zpool.cache")).unwrap(),
            "zroot\n"
        );
        let m = std::fs::metadata(t.join("bootpool/boot/zfs/zpool.cache")).unwrap();
        assert_eq!(m.permissions().mode() & 0o777, 0o640);
        // /boot/zfs's alone.
        let t2 = root.join("t2");
        std::fs::create_dir_all(t2.join("boot/zfs")).unwrap();
        std::fs::write(t2.join("boot/zfs/zpool.cache"), "old").unwrap();
        let (l, _) = run(&t2);
        assert_eq!(l, set);
        assert_eq!(std::fs::read_to_string(t2.join("boot/zfs/zpool.cache")).unwrap(), "zroot\n");
        assert!(!t2.join("etc/zfs/zpool.cache").exists());
        // /boot leading outside the target: left as it is.
        let t3 = root.join("t3");
        let outside = root.join("outside");
        std::fs::create_dir_all(outside.join("zfs")).unwrap();
        std::fs::write(outside.join("zfs/zpool.cache"), "theirs").unwrap();
        std::fs::create_dir_all(t3.join("etc/zfs")).unwrap();
        std::fs::write(t3.join("etc/zfs/zpool.cache"), "old").unwrap();
        std::os::unix::fs::symlink(&outside, t3.join("boot")).unwrap();
        let (l, e) = run(&t3);
        assert_eq!(l, set);
        assert_eq!(std::fs::read_to_string(t3.join("etc/zfs/zpool.cache")).unwrap(), "zroot\n");
        assert_eq!(std::fs::read_to_string(outside.join("zfs/zpool.cache")).unwrap(), "theirs");
        assert!(e.contains("/boot/zfs/zpool.cache leads outside the target"), "{e}");
        // Two paths to one file: one.
        let t4 = root.join("t4");
        std::fs::create_dir_all(t4.join("etc/zfs")).unwrap();
        std::fs::create_dir_all(t4.join("boot")).unwrap();
        std::fs::write(t4.join("etc/zfs/zpool.cache"), "old").unwrap();
        std::os::unix::fs::symlink("../etc/zfs", t4.join("boot/zfs")).unwrap();
        let (l, _) = run(&t4);
        assert_eq!(l, set);
        assert_eq!(std::fs::read_to_string(t4.join("etc/zfs/zpool.cache")).unwrap(), "zroot\n");
        // None: nothing set.
        let t5 = root.join("t5");
        std::fs::create_dir_all(&t5).unwrap();
        let (l, e) = run(&t5);
        let none = "warning: the restored system has no zpool.cache that this step can write, though the source had one (it isn't in the backup, or it is a link, or its folder leads outside the restored system)";
        assert!(l.is_empty() && e.starts_with(none), "{l} {e}");
        // One that is there, but a link, or in a folder outside: the same words, and it
        // is left as it is.
        let t6 = root.join("t6");
        std::fs::create_dir_all(t6.join("etc/zfs")).unwrap();
        std::os::unix::fs::symlink(outside.join("zfs/zpool.cache"), t6.join("etc/zfs/zpool.cache")).unwrap();
        std::os::unix::fs::symlink(&outside, t6.join("boot")).unwrap();
        let (l, e) = run(&t6);
        assert!(l.is_empty() && e.contains(none) && e.contains("/boot/zfs/zpool.cache leads outside the target"), "{l} {e}");
        assert_eq!(std::fs::read_to_string(outside.join("zfs/zpool.cache")).unwrap(), "theirs");
    }

    /// Tester U, 2026-12-29: `zpool set cachefile` onto a UFS deleted the file, and
    /// ended well; a second pool wasn't imported at the start.  So ZFS writes one of
    /// load's own, which is looked at after each pool, and is set once more, or the step
    /// fails and says so.  The restored files are only ever written, so that the step,
    /// run again after a failure or a cut, finds them.  illumos has the old command.
    #[test]
    fn a_zpool_cache_that_zfs_deletes_is_seen() {
        use crate::load::Stage;
        let corpus = |f: &str| {
            let f = format!("{}/tests/corpus/{f}", env!("CARGO_MANIFEST_DIR"));
            std::fs::read_to_string(f).unwrap()
        };
        let old = corpus("omnios58/plan.txt");
        let old = old.lines().find(|l| l.contains("zpool set cachefile")).unwrap();
        assert!(old.contains("[ $# -gt 0 ] || exit 0; for p in rpool; do zpool set cachefile=\"$1\" \"$p\" || exit 1; done; f=$1; shift; "), "{old}");
        assert!(!old.contains("fsync") && !old.contains("zdb"), "{old}");

        let b = plan(j(&corpus("freebsd15-geli/src.json")), &["--key-file", "vtbd0p3=/k/geli.pass"]);
        let mut all = b.stage(Stage::Boot).iter();
        let script = all.find(|c| c.argv.get(2).is_some_and(|a| a.contains("zpool set cachefile"))).unwrap().argv[2].clone();
        let script = script.replace("set_cache zroot ||", "set_cache zroot data ||");
        let tmp = crate::testutil::TempDir::new("zpool-cache-gone");
        let root = std::fs::canonicalize(tmp.path()).unwrap();
        let (bin, t, own) = (root.join("bin"), root.join("t"), root.join("run"));
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&own).unwrap();
        // zpool: `set` writes the pools set so far, by GUID, but the first $BAD times
        // it deletes the file ($STALE: it leaves it as it was) and ends well all the same,
        // or fails, or the machine stops there ($THEN).
        let zpool = r#"#!/bin/sh
g() { case $1 in zroot) echo 11 ;; data) echo 22 ;; esac; }
[ "$1" = get ] && { g "$6"; exit; }
f=${2#cachefile=}; echo "set $3" >>"$LOG"; echo "$3" >>"$LOG.pools"
[ "$(grep -c ^set "$LOG")" -gt "$BAD" ] || { [ -n "$STALE" ] || rm "$f"; eval "${THEN:-exit 0}"; }
sort -u "$LOG.pools" | while read -r p; do echo "    pool_guid: $(g "$p")"; done | sort >"$f"
"#;
        let fakes = [
            ("zpool", zpool),
            ("fsync", "#!/bin/sh\necho \"fsync $(for f; do echo \"${f##*/}\"; done | xargs)\" >>\"$LOG\"\n"),
            ("zdb", "#!/bin/sh\n[ \"$1 $2\" = '-C -U' ] && [ -z \"$NO_ZDB\" ] && cat \"$3\"\n"),
            ("stat", "#!/bin/sh\n[ \"$1 $2\" != \"-f %z\" ] || exec /usr/bin/stat -c %s \"$3\"\necho 0\n"),
        ];
        for (name, text) in fakes {
            std::fs::write(bin.join(name), text).unwrap();
            crate::testutil::executable(bin.join(name));
        }
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
        let (cache, log) = (t.join("etc/zfs/zpool.cache"), root.join("log"));
        let run = |bad: u32, more: &[(&str, &str)]| {
            for f in ["log", "log.pools"] {
                let _ = std::fs::remove_file(root.join(f));
            }
            let mut c = std::process::Command::new("sh");
            let script = script.replace("/mnt/bko-target", &t.display().to_string());
            c.arg("-c").arg(script.replace(crate::load::RUN_DIR, &own.display().to_string()));
            c.env("PATH", &path).env("LOG", &log).env("BAD", bad.to_string()).envs(more.iter().copied());
            let o = c.output().unwrap();
            let said = String::from_utf8_lossy(&o.stderr).to_string();
            (o.status.success(), said, std::fs::read_to_string(&log).unwrap_or_default())
        };
        let new = || {
            let _ = std::fs::remove_dir_all(&t);
            for d in ["etc/zfs", "boot/zfs"] {
                std::fs::create_dir_all(t.join(d)).unwrap();
                std::fs::write(t.join(d).join("zpool.cache"), "    pool_guid: 1\n").unwrap();
            }
        };
        let both = "    pool_guid: 11\n    pool_guid: 22\n";
        let holds = |what: &str| {
            for d in ["etc/zfs", "boot/zfs"] {
                let all = std::fs::read_dir(t.join(d)).unwrap().map(|e| e.unwrap().file_name());
                assert_eq!(all.collect::<Vec<_>>(), ["zpool.cache"], "{what}: nothing beside it");
                assert_eq!(std::fs::read_to_string(t.join(d).join("zpool.cache")).unwrap(), both, "{what}: {d}");
            }
        };
        let one = "fsync zpool.cache run\nset zroot\n";
        let two = "fsync zpool.cache run\nset data\nfsync zpool.cache\nfsync zpool.cache\n";

        // As it should go; and run again.
        new();
        for _ in 0..2 {
            assert_eq!(run(0, &[]), (true, String::new(), format!("{one}{two}")));
            holds("good");
        }
        // Deleted once: set again, for either pool.
        new();
        assert_eq!(run(1, &[]), (true, String::new(), format!("{one}{one}{two}")));
        holds("deleted once");
        // Each time: it fails and says what to do.
        for more in [&[][..], &[("STALE", "1")][..], &[("NO_ZDB", "1")][..]] {
            new();
            let (ok, said, sets) = run(99, more);
            assert!(!ok && sets.matches("set zroot").count() == 2 && !sets.contains("set data"), "{more:?}: {sets}");
            for x in ["ZFS didn't write its cache file (", "though zpool set reported no error", "at its start: zroot data. To put it right, run this step again.", "mount -u / && zpool import -f POOL"] {
                assert!(said.contains(x), "{more:?}: {x:?}: {said}");
            }
            assert_eq!(std::fs::read_to_string(&cache).unwrap(), "    pool_guid: 1\n", "{more:?}");
            assert_eq!(run(0, &[]).1, "", "{more:?}");
            holds("run again");
        }
        // `zpool set` fails with the file gone, or the machine stops there: the restored
        // files are there still, and the step, run again, writes them, not a warning.
        for then in ["exit 1", "kill -9 $PPID; exit 0"] {
            new();
            let (ok, _, sets) = run(1, &[("THEN", then)]);
            assert!(!ok && sets == one && !own.join("zpool.cache").exists(), "{then}: {sets}");
            assert_eq!(std::fs::read_to_string(&cache).unwrap(), "    pool_guid: 1\n", "{then}");
            assert_eq!(run(0, &[]), (true, String::new(), format!("{one}{two}")), "{then}");
            holds(then);
        }
        // No zdb that can read it: a file that isn't empty will do.
        new();
        assert!(run(0, &[("NO_ZDB", "1")]).0);
        holds("no zdb");
        // No place for ZFS's own file: said, and nothing written.
        new();
        std::fs::remove_dir_all(&own).unwrap();
        let (ok, said, _) = run(0, &[]);
        assert!(!ok && said.contains("ZFS couldn't write its cache file (") && said.contains("start: zroot data. Put that right"), "{said}");
        assert_eq!(std::fs::read_to_string(&cache).unwrap(), "    pool_guid: 1\n");
    }

    /// Tester U, 2026-12-29: a zpool.cache that the source has immutable (schg) comes
    /// back so, and the step couldn't write it, however often it ran.  Each flag that
    /// stops a write is cleared for it and set again, after a failure too.
    #[test]
    fn a_zpool_cache_that_a_flag_protects_is_written_and_keeps_it() {
        use crate::load::Stage;
        let f = format!("{}/tests/corpus/freebsd15-geli/src.json", env!("CARGO_MANIFEST_DIR"));
        let b = plan(j(&std::fs::read_to_string(f).unwrap()), &["--key-file", "vtbd0p3=/k/geli.pass"]);
        let mut all = b.stage(Stage::Boot).iter();
        let script = all.find(|c| c.argv.get(2).is_some_and(|a| a.contains("zpool set cachefile"))).unwrap().argv[2].clone();
        let tmp = crate::testutil::TempDir::new("zpool-cache-flags");
        let root = std::fs::canonicalize(tmp.path()).unwrap();
        let (bin, t, own, flags) = (root.join("bin"), root.join("t"), root.join("run"), root.join("flags"));
        for d in [&bin, &own, &flags] {
            std::fs::create_dir_all(d).unwrap();
        }
        // A file's flags are in $FLAGS (octal), and its mode has the write that they stop.
        // cat stops at $CAT, the second file's alone where $ONLY says so.
        let fakes = [
            ("zpool", "[ \"$1\" = get ] && { echo 11; exit; }; echo new >\"${2#cachefile=}\"\n"),
            ("fsync", ""),
            ("zdb", ""),
            ("sysctl", "echo \"${LEVEL:--1}\"\n"),
            ("cat", "eval \"$CAT\"; sed '' \"$1\"\n"),
            ("stat", r#"o=$(sed '' "$FLAGS/$(echo "$4" | tr / _)")
case $3 in %Of) echo $o ;; %Sf) case $o in 400000) echo schg ;; 2) echo uchg ;; 1000000) echo sappnd ;; 4) echo uappnd ;; 404000) echo schg,uarch ;; esac ;; esac
"#),
            ("chflags", r#"n=$FLAGS/$(echo "$2" | tr / _); echo "$1" >>"$FLAGS.log"
[ "$1" != "$REFUSE" ] || { echo "chflags: $2: Operation not permitted" >&2; exit 1; }
case $1 in noschg,nouchg,nosappnd,nouappnd,nosunlnk,nouunlnk) printf '%o\n' $((0$(sed '' "$n") & ~0x60006)) >"$n.new" ;; *) echo "$1" >"$n.new" ;; esac
mv "$n.new" "$n"; [ $((0$(sed '' "$n") & 0x60006)) = 0 ] && chmod 644 "$2" || chmod 444 "$2"
"#),
        ];
        for (name, text) in fakes {
            std::fs::write(bin.join(name), format!("#!/bin/sh\n{text}")).unwrap();
            crate::testutil::executable(bin.join(name));
        }
        let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());
        let script = script.replace("/mnt/bko-target", &t.display().to_string());
        let script = script.replace(crate::load::RUN_DIR, &own.display().to_string());
        let files = [t.join("etc/zfs/zpool.cache"), t.join("boot/zfs/zpool.cache")];
        let kept = |f: &std::path::Path| flags.join(f.display().to_string().replace('/', "_"));
        let calls = root.join("flags.log");
        // Both files, with flags O; then the step, with MORE set.
        let new = |o: &str| {
            let _ = std::fs::remove_dir_all(&t);
            for f in &files {
                std::fs::create_dir_all(f.parent().unwrap()).unwrap();
                std::fs::write(f, "old\n").unwrap();
                std::fs::write(kept(f), format!("{o}\n")).unwrap();
                if o != "0" && o != "4000" {
                    std::fs::set_permissions(f, std::os::unix::fs::PermissionsExt::from_mode(0o444)).unwrap();
                }
            }
        };
        let run = |more: &[(&str, &str)]| {
            let _ = std::fs::remove_file(&calls);
            let mut c = std::process::Command::new("sh");
            c.arg("-c").arg(&script).env("PATH", &path).env("FLAGS", &flags).envs(more.iter().copied());
            let o = c.output().unwrap();
            (o.status.success(), String::from_utf8_lossy(&o.stderr).to_string())
        };
        // Each file's contents and flags.
        let now = || files.each_ref().map(|f| std::fs::read_to_string(f).unwrap() + &std::fs::read_to_string(kept(f)).unwrap());
        let good = (true, String::new());
        for o in ["400000", "2", "1000000", "4", "404000"] {
            new(o);
            for _ in 0..2 {
                assert_eq!(run(&[]), good, "{o}");
                assert_eq!(now(), [format!("new\n{o}\n"), format!("new\n{o}\n")], "{o}");
            }
        }
        // None that stops it: none is touched.
        for o in ["0", "4000"] {
            new(o);
            assert_eq!(run(&[]), good, "{o}");
            assert!(!calls.exists() && now()[0] == format!("new\n{o}\n"), "{o}");
        }
        // No room: said, each flag there again, and the other file still tried; run again.
        new("404000");
        let (ok, said) = run(&[("CAT", "echo 'cat: stdout: No space left on device' >&2; exit 1")]);
        assert!(!ok && now() == ["404000\n", "404000\n"], "{said}: {:?}", now());
        for f in &files {
            for x in ["The restored system's zpool.cache (@) couldn't be written, for the reason above", "is there room? df @; does a flag stop it? ls -lo @"] {
                let x = x.replace('@', &f.display().to_string());
                assert!(said.contains(&x), "{x}: {said}");
            }
        }
        let next = "then run this step again. If it fails again, start the restored system: it stops at its start (single-user mode), or starts without the files of a pool. In both cases, run there: mount -u / && zpool import -f POOL,";
        assert!(said.contains(next) && !said.contains("warning"), "{said}");
        assert_eq!(run(&[]), good);
        assert_eq!(now(), ["new\n404000\n", "new\n404000\n"]);
        // The flags can't be set again: a warning with what to run.
        new("400000");
        let (ok, said) = run(&[("REFUSE", "400000")]);
        let f = files[0].display();
        let f = f.to_string();
        let f = f.strip_prefix(&t.display().to_string()).unwrap();
        let x = format!("warning: {f} had the flags schg on the source. This step cleared them for a moment, and couldn't set them again. On the restored system, run: chflags schg {f}\n");
        assert!(ok && said.contains(&x), "{said}");
        // The power goes in between: run again, it is written, without the flag (as the
        // README says).
        new("400000");
        assert!(!run(&[("CAT", "kill -9 $(ps -o ppid= -p $PPID) $PPID; exit 1")]).0);
        assert_eq!(now(), ["0\n", "old\n400000\n"]);
        assert_eq!(run(&[]), good);
        assert_eq!(now(), ["new\n0\n", "new\n400000\n"]);
        // Ctrl-C and Ctrl-\ there don't stop it.
        new("400000");
        assert_eq!(run(&[("CAT", crate::other::flags::tests::SIGNALS)]), good);
        assert_eq!(now(), ["new\n400000\n", "new\n400000\n"]);
        // The flags can't be cleared (root can write a file whose mode says no, so the
        // fake holds for others alone).
        new("400000");
        let (ok, said) = run(&[("REFUSE", "noschg,nouchg,nosappnd,nouappnd,nosunlnk,nouunlnk")]);
        if now()[0].starts_with("old") {
            assert!(!ok && said.contains("Operation not permitted") && said.contains("then run this step again"), "{said}");
            // (Nothing was cleared, so nothing is said to have been.)
            assert!(!said.contains("This step cleared") && !said.contains("kern.securelevel"), "{said}");
            // kern.securelevel is why: running the step again must fail, so that isn't said.
            let (ok, said) = run(&[("REFUSE", "noschg,nouchg,nosappnd,nouappnd,nosunlnk,nouunlnk"), ("LEVEL", "1")]);
            assert!(!ok && said.contains("No flag of /etc/zfs/zpool.cache can be cleared: kern.securelevel was raised above 0 in this rescue system after the restore began"), "{said}");
            assert!(said.contains("Do as said above, or start the restored system: it stops") && !said.contains("run this step again"), "{said}");
            assert_eq!(now(), ["old\n400000\n", "old\n400000\n"]);
        }
    }

    #[test]
    fn ufs_root_on_geli_and_onetime_swap() {
        use crate::load::Stage;
        let b = plan(ufs_on_geli(|_| {}), &["--key-file", "vtbd0p3=/k"]);
        assert!(b.problems.is_empty(), "{:?}", b.problems);
        assert!(
            stage(&b, Stage::Format).contains(&"newfs -O 2 -U -j -t /dev/vtbd1p3.eli".to_string()),
            "{:?}",
            stage(&b, Stage::Format)
        );
        assert!(
            stage(&b, Stage::Mount)
                .contains(&"mount -t ufs -o rw /dev/vtbd1p3.eli /mnt/bko-target".to_string()),
            "{:?}",
            stage(&b, Stage::Mount)
        );
        assert!(
            b.filesystems
                .contains(&("/dev/vtbd1p3.eli".to_string(), "ufs".to_string(), None))
        );
        // The onetime swap: nothing made for it, nothing said.
        let all: Vec<String> = Stage::WRITING.iter().flat_map(|s| stage(&b, *s)).collect();
        assert!(!all.iter().any(|x| x.contains("vtbd1p2")), "{all:?}");
        assert!(
            !b.notes.iter().any(|n| n.contains("vtbd0p2")),
            "{:?}",
            b.notes
        );
    }

    /// freebsd15-geli-ufs (geli2.md): its root UFS is on a provider whose
    /// sectors are 4096 bytes, and `dumpfs -m` prints the size in 512-byte
    /// units, so newfs has to be given the 3602431 sectors the provider has
    /// -- the number its own "maximum file system size is 3602431" names --
    /// and not the source's 28819448, which it refuses.
    #[test]
    fn newfs_counts_the_geli_providers_own_sectors() {
        use crate::load::Stage;
        const P3: &str = "newfs -O 2 -U -a 32 -b 32768 -d 32768 -e 4096 -f 4096 -g 16384 -h 64 -i 8192 -j -k 6400 -m 8 -o time -s 28819448 DEVICE";
        let newfs = |v: Value| {
            let b = plan(v, &["--key-file", "vtbd0p3=/k"]);
            assert!(b.problems.is_empty(), "{:?}", b.problems);
            let c = b
                .stage(Stage::Format)
                .iter()
                .find(|c| c.argv.first().is_some_and(|a| a == "newfs"))
                .expect("the newfs")
                .clone();
            (c.argv.join(" "), c.why.unwrap_or_default())
        };
        let (cmd, why) = newfs(ufs_on_geli(|r| put(r, "newfs", Value::from(P3))));
        assert_eq!(
            cmd,
            P3.replace("-s 28819448", "-s 3602431")
                .replace("DEVICE", "/dev/vtbd1p3.eli")
        );
        assert_eq!(
            why,
            "vtbd0p3.eli: UFS as the source's (dumpfs -m); dumpfs's -s 28819448 is in 512-byte units, and newfs counts this device's 4096-byte sectors: -s 3602431"
        );
        // The guest's second provider (p4: authenticated, GELI's default
        // 512-byte sectors) keeps the size dumpfs printed.
        let p4 = |r: &mut Value| {
            put(r, "newfs", Value::from("newfs -O 2 -U -s 1050616 DEVICE"));
            put(r, "sectorsize", Value::from(512u64));
            put(r, "flags_raw", Value::from("0x52"));
            put(r, "aalgo_id", Value::from(18u64));
        };
        let (cmd, why) = newfs(ufs_on_geli(p4));
        assert_eq!(cmd, "newfs -O 2 -U -s 1050616 /dev/vtbd1p3.eli");
        assert_eq!(why, "vtbd0p3.eli: UFS as the source's (dumpfs -m)");
        // A size that isn't a whole number of the provider's sectors: down.
        let (cmd, why) = newfs(ufs_on_geli(|r| {
            put(r, "newfs", Value::from("newfs -O 2 -U -s 28819455 DEVICE"));
        }));
        assert_eq!(cmd, "newfs -O 2 -U -s 3602431 /dev/vtbd1p3.eli");
        assert!(why.ends_with("-s 3602431, rounded down (28819455 of them isn't a whole number of 4096-byte sectors, and newfs must not be given more than the device holds)"), "{why}");
        // Which sectors: the provider's own, and for a plain partition its
        // disk's (a 4Kn disk's dumpfs -m counts 512-byte units just the same).
        let l = Layout::from_json(ufs_on_geli(|_| {})).unwrap();
        let sector =
            |n: &str, l: &Layout| super::super::load::newfs_sector(l, n, l.device(n).unwrap());
        assert_eq!(
            (sector("vtbd0p3.eli", &l), sector("vtbd0p3", &l)),
            (4096, 512)
        );
        let mut v = ufs_on_geli(|_| {});
        put(
            at_mut(&mut v, &["storage", "disks", "0"]),
            "logical_sector_size",
            Value::from(4096u64),
        );
        let l = Layout::from_json(v).unwrap();
        assert_eq!(
            (sector("vtbd0p3.eli", &l), sector("vtbd0p3", &l)),
            (4096, 4096)
        );
    }

    #[test]
    fn geli_only_on_freebsd() {
        let mut v = zfs_on_geli(|_| {});
        put(at_mut(&mut v, &["os"]), "family", Value::from("netbsd"));
        put(at_mut(&mut v, &["os"]), "id", Value::from("netbsd"));
        put(at_mut(&mut v, &["os"]), "version_id", Value::from("11.0"));
        let b = plan(v, &[]);
        assert!(
            b.problems.contains(
                &"vtbd0p3: GELI is FreeBSD's; bko-holt load makes it only on FreeBSD".to_string()
            ),
            "{:?}",
            b.problems
        );
    }

    #[test]
    fn restore_spares_the_esps_mount_root() {
        // freebsd15-geli's restore: its ESP at /boot/efi is msdosfs, whose
        // root takes no owner, mode or times (EINVAL), so the archiver's
        // strict exit failed on those three warnings alone.
        use crate::load::Stage;
        let mut v = zfs_on_geli(|_| {});
        let Some(Value::Arr(f)) = at_mut(&mut v, &["storage"]).get("fstab").cloned() else {
            unreachable!()
        };
        let mut f = f;
        f.push(j(r#"{"spec": "/dev/gpt/efiboot0", "file": "/boot/efi", "type": "msdosfs", "options": "rw", "freq": 2, "passno": 2, "resolves_to": "vtbd0p1"}"#));
        put(at_mut(&mut v, &["storage"]), "fstab", Value::Arr(f));
        let b = plan(
            v,
            &[
                "--repo",
                "/root/repo",
                "--password-file",
                "/root/pw",
                "--archiver",
                "/root/rustic-bko",
                "--snapshot",
                "latest:/mnt/src",
            ],
        );
        let r: Vec<&Cmd> = b
            .stage(Stage::Restore)
            .iter()
            .filter(|c| !c.is_note())
            .collect();
        let allowed = r
            .iter()
            .find(|c| c.write.as_deref() == Some(&format!("{RUN_DIR}/restore.fatroots")))
            .expect("the allowed warnings");
        assert_eq!(
            allowed.stdin.as_deref(),
            Some(
                "[WARN] restore boot/efi: setting UID/GID failed.\n[WARN] restore boot/efi: setting User/Group failed.\n[WARN] restore boot/efi: chmod failed.\n[WARN] restore boot/efi: setting file times failed.\n"
            )
        );
        let run = r.last().unwrap();
        assert_eq!(&run.argv[..2], ["sh", "-c"]);
        let profile = crate::load::archprofile::path();
        assert_eq!(
            &run.argv[3..8],
            ["sh", "/root/rustic-bko", "-P", profile.as_str(), "--repository"]
        );
        assert!(
            run.argv
                .ends_with(&["latest:/mnt/src".to_string(), "/mnt/bko-target".to_string()]),
            "{:?}",
            run.argv
        );
        assert_eq!(
            run.env,
            [("RUSTIC_STRICT_EXIT".to_string(), "true".to_string())]
        );
        // The script itself, with a stand-in archiver.
        let dir = crate::testutil::TempDir::new("fatroots");
        let d = dir.path().display().to_string();
        std::fs::write(
            format!("{d}/restore.fatroots"),
            allowed.stdin.as_deref().unwrap(),
        )
        .unwrap();
        let script = run.argv[2].replace(RUN_DIR, &d);
        let esc = "\x1b[0m\x1b[1m\x1b[31merror:\x1b[0m";
        let ok3 = "[WARN] restore boot/efi: setting UID/GID failed.\n[WARN] restore boot/efi: chmod failed.\n[WARN] restore boot/efi: setting file times failed.\n";
        let other = "[WARN] restore etc/passwd: chmod failed.\n";
        let fake = |stderr: String, code: u8| {
            let out = std::process::Command::new("sh")
                .args([
                    "-c",
                    &script,
                    "sh",
                    "sh",
                    "-c",
                    &format!("printf '%s' \"$1\" >&2; exit {code}"),
                    "fake",
                    &stderr,
                ])
                .output()
                .unwrap();
            (
                out.status.code(),
                String::from_utf8_lossy(&out.stderr).into_owned(),
            )
        };
        let (c, e) = fake(
            format!("{ok3}{esc} There were 3 errors (see the warnings above)\n"),
            1,
        );
        assert_eq!(c, Some(0), "{e}");
        assert!(
            e.contains("setting file times failed")
                && e.contains("no owner, mode or times on the root of /boot/efi"),
            "{e}"
        );
        assert_eq!(
            fake(
                format!("{ok3}{other}{esc} There were 4 errors (see the warnings above)\n"),
                1
            )
            .0,
            Some(1)
        );
        assert_eq!(fake("error: repository not found\n".into(), 1).0, Some(1));
        assert_eq!(fake(String::new(), 0).0, Some(0));
        assert_eq!(fake("boom\n".into(), 3).0, Some(3));
        // Without an msdosfs in fstab, the restore is the archiver's alone.
        let b = plan(
            zfs_on_geli(|_| {}),
            &[
                "--repo",
                "/root/repo",
                "--archiver",
                "/root/rustic-bko",
                "--snapshot",
                "latest",
            ],
        );
        let r: Vec<_> = b
            .stage(Stage::Restore)
            .iter()
            .filter(|c| !c.is_note())
            .collect();
        // (After rustic-bko's empty profile, load/archprofile.rs.)
        let profile = crate::load::archprofile::path();
        assert_eq!(r.len(), 3, "{r:?}");
        assert_eq!(r[0].argv, ["mkdir", "-p", "-m", "700", RUN_DIR]);
        assert_eq!(
            (r[1].write.as_deref(), r[1].stdin.as_deref()),
            (Some(profile.as_str()), Some(""))
        );
        assert_eq!(&r[2].argv[..3], ["/root/rustic-bko", "-P", profile.as_str()]);
        for bad in ["/../etc/master.passwd", "relative/key", ""] {
            let b = plan(
                ufs_on_geli(|r| {
                    put(r, "keyed_by", Value::from("keyfile"));
                    put(r, "keyfiles", Value::from(vec![bad]));
                    put(r, "iterations", Value::from(-1i64));
                }),
                &[],
            );
            assert!(
                b.problems.iter().any(|p| p.contains("GELI key file path")),
                "{bad}: {:?}",
                b.problems
            );
        }
    }

    /// A root keyed by a passphrase and a key file is dumped as `both`, with the
    /// file, and planned with `geli setkey`, whichever of the loader's or
    /// rc.d/geli's files names it.  Where several do, the last one read wins.
    #[test]
    fn key_files_of_every_conf_file() {
        let loader = |key: &str| {
            format!(
                "geli_vtbd0p3_keyfile0_load=\"YES\"\ngeli_vtbd0p3_keyfile0_type=\"vtbd0p3:geli_keyfile0\"\ngeli_vtbd0p3_keyfile0_name=\"/boot/keys/{key}.key\"\n"
            )
        };
        let rc = |key: &str| {
            format!("geli_devices=\"vtbd0p3\"\ngeli_vtbd0p3_flags=\"-k /boot/keys/{key}.key\"\n")
        };
        let os = crate::osrel::parse("ID=freebsd\nVERSION_ID=\"15.1\"\n");
        let check = |files: &[(&str, String)]| {
            let what: Vec<&str> = files.iter().map(|(file, _)| *file).collect();
            let (t, r) = freebsd_ufs_on_geli();
            t.file("/boot/keys/root.key", "k");
            for (file, text) in files {
                t.file(file, text);
            }
            let v = freebsd::report(
                &Sys::new(t.root(), Box::new(r), true),
                super::super::Family::FreeBsd,
                Some(&os),
                "x",
            );
            let g = v
                .at(&["storage", "disks", "0", "partitions", "2", "geli"])
                .unwrap();
            assert_eq!(g.get_str("keyed_by"), Some("both"), "{what:?}");
            let key = Value::from(vec!["/boot/keys/root.key"]);
            assert_eq!(g.get("keyfiles"), Some(&key), "{what:?}");
            let b = plan(v, &["--key-file", "vtbd0p3=/media/k/pass"]);
            let boot = stage(&b, crate::load::Stage::Boot);
            let set = |c: &String| c.contains("geli setkey") && c.contains("/boot/keys/root.key");
            assert!(boot.iter().any(set), "{what:?}: {boot:?}");
        };
        let by_loader = [
            "/boot/loader.conf",
            "/boot/loader.conf.d/keys.conf",
            "/boot/loader.conf.local",
        ];
        let by_rc = [
            "/etc/rc.conf",
            "/etc/rc.conf.local",
            "/etc/rc.conf.d/geli",
            "/usr/local/etc/rc.conf.d/geli",
        ];
        for file in by_loader.into_iter().chain(["/boot/loader.conf.d/.k.conf"]) {
            check(&[(file, loader("root"))]);
        }
        let of_dirs = ["/etc/rc.conf.d/geli/keys", "/usr/local/etc/rc.conf.d/geli/keys"];
        for file in by_rc.into_iter().chain(of_dirs) {
            check(&[(file, rc("root"))]);
        }
        for two in by_loader.windows(2) {
            check(&[(two[0], loader("old")), (two[1], loader("root"))]);
        }
        for two in by_rc.windows(2) {
            check(&[(two[0], rc("old")), (two[1], rc("root"))]);
        }
    }
}
