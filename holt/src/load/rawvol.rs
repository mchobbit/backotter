//! Thin snapshots and raw volumes in load (docs/design/qubes.md, Gate 2 and
//! "What Q2-Q4 built").
//!
//! A thin LV with an origin is made by `lvcreate -s` in the restore stage,
//! once its origin's content is there; a raw volume (an LV whose content the
//! dump took as a sparse image, `crate::qubes::raw_volumes`) is written from
//! the backup's image by `bko-holt raw-write`, which writes only the chunks
//! that differ from what the LV already holds: a fresh thin LV reads zeros,
//! so a base image's zero runs stay unprovisioned, and a snapshot gets only
//! the chunks that differ from its origin, so the pool's sharing survives.

use super::codes::{Problem, ProblemCode};
use super::commands::{
    Builder, Cmd, LabelPool, Thin, ThinLv, ThinPool, ZERO_HEAD, ZERO_TAIL, label_pool, lvm_argv,
    lvm_size, no_autoactivation, pool_devices, thin_of, zero, zero_disk,
};
use super::layout::Layout;
use super::unbacked::Unbacked;
use super::{RUN_DIR, Stage, shell_quote};
use crate::json::Value;
use crate::qubes::InactiveLv;
use crate::sys::Sys;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::Read;
use std::os::unix::fs::FileExt;

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

/// The device-mapper name LVM gives VG/LV (each `-` doubled).
pub fn mapper_name(vg: &str, lv: &str) -> String {
    format!("{}-{}", vg.replace('-', "--"), lv.replace('-', "--"))
}

/// A thin snapshot that the restore stage makes with --repo, and that's in
/// no stage without it: for the stages' done-checks.
#[derive(Debug, Clone, PartialEq)]
pub struct ThinSnapshot {
    /// Its device in the dump.
    pub src: String,
    pub vg: String,
    pub lv: String,
    /// The group's PVs here, as `--devices` takes them.
    pub devices: String,
}

/// Which of SNAPS aren't there (VG/LV).  One that isn't active has no node
/// (activation skip, once the rescue system has rebooted): LVM's metadata
/// has it all the same, and is asked once a group.  Without root LVM can't
/// be asked.
pub(crate) fn unmade(snaps: &[ThinSnapshot], sys: &Sys) -> Vec<String> {
    let mut listed: BTreeMap<&str, String> = BTreeMap::new();
    let mut out = Vec::new();
    for l in snaps {
        if sys.exists(&format!("/dev/mapper/{}", mapper_name(&l.vg, &l.lv))) {
            continue;
        }
        let lvs = listed.entry(&l.vg).or_insert_with(|| {
            let a = lvm_argv("lvs", &l.devices, &["--noheadings", "-o", "lv_name", &l.vg]);
            let out = sys.privileged.then(|| sys.run(a[0], &a[1..])).flatten();
            out.unwrap_or_default()
        });
        if !lvs.lines().any(|n| n.trim() == l.lv) {
            out.push(format!("{}/{}", l.vg, l.lv));
        }
    }
    out
}

/// The plan's word on a pool's provisioned data (Gate 2, point 4): what the
/// source used of its data and metadata (the dump's `data_used_bytes` and
/// `metadata_used_bytes`) beside what it's made with here, and its thin LVs'
/// virtual sizes added up (which can be several times the pool).  Used data
/// above the pool made here is a problem: the restore couldn't fit.
pub(crate) fn pool_use_note(vg: &str, p: &ThinPool, problems: &mut Vec<String>) -> Vec<Cmd> {
    let h = crate::report::human;
    let virt: u64 = p.thins.iter().map(|l| l.bytes).sum();
    let snaps = p.thins.iter().filter(|l| l.origin.is_some()).count();
    let used = match (p.data_used, p.meta_used) {
        (Some(d), Some(m)) => format!("the source used {} of its data and {} of its metadata", h(d), h(m)),
        (Some(d), None) => format!("the source used {} of its data", h(d)),
        _ => "the dump doesn't say how much of it the source used (no data_used_bytes: a dump from before Qubes's Q2)".to_string(),
    };
    for (what, u, have) in [
        ("data", p.data_used, p.data_bytes),
        ("metadata", p.meta_used, p.meta_bytes),
    ] {
        if let Some(u) = u.filter(|&u| u > have) {
            problems.push(format!("thin pool {vg}/{}: the source had {} of {what} in use, more than the {} it is made with here, so the restore can't fit in it", p.name, h(u), h(have)));
        }
    }
    vec![Cmd::note(format!(
        "thin pool {vg}/{}: made with {} of data and {} of metadata; {used}; its {} thin LVs ({snaps} of them snapshots) add up to {} virtual, which is not what it holds",
        p.name,
        h(p.data_bytes),
        h(p.meta_bytes),
        p.thins.len(),
        h(virt)
    ))]
}

/// How a raw volume's image is read back from the repository: the
/// archiver's `dump` of one file, to standard output.  rustic takes
/// SNAPSHOT:PATH; restic takes SNAPSHOT and PATH.
pub(crate) fn dump_argv(
    prefix: &[String],
    archiver: &str,
    snapshot: &str,
    path: &str,
) -> Vec<String> {
    let mut a = prefix.to_vec();
    a.push("dump".into());
    if is_restic(archiver) {
        a.extend([snapshot.to_string(), path.to_string()]);
    } else {
        a.push(snapshot_path(snapshot, path));
    }
    a
}

/// Whether ARCHIVER (--archiver) is restic rather than rustic, by its name.
pub(crate) fn is_restic(archiver: &str) -> bool {
    let base = archiver.rsplit('/').next().unwrap_or(archiver);
    base.contains("restic") && !base.contains("rustic")
}

/// rustic's SNAPSHOT:PATH for PATH of --snapshot's SNAPSHOT, which may name
/// a subdirectory itself (SNAPSHOT:SUB).
pub(crate) fn snapshot_path(snapshot: &str, path: &str) -> String {
    match snapshot.split_once(':') {
        Some((id, sub)) => format!("{id}:{}{path}", sub.trim_end_matches('/')),
        None => format!("{snapshot}:{path}"),
    }
}

/// What an image's SHA-256 is checked by.
pub(crate) enum ImageSha {
    None,
    /// The dump's own (a raw partition's, crate::rawpart).
    Dump(String),
    /// The sidecar beside the image in the backup (load/rawlist.rs): the
    /// archiver's dump of it, and its path.
    Sidecar(Vec<String>, String),
}

/// The `sh -c` script's IMAGE within a message's double quotes: `shell_quote`
/// leaves a plain one as it is, which is literal there (as is an empty one);
/// any other ends the double quotes for its single-quoted word.
fn in_message(image: &str) -> String {
    let q = shell_quote(image);
    if q == image || image.is_empty() {
        image.to_string()
    } else {
        format!("\"{q}\"")
    }
}

/// The raw-write stage's `sh -c` script: the archiver's DUMP (its argv)
/// piped to `EXE raw-write` on DEV, failing when the dump did, with the
/// image's SHA-256 checked when it is known: a stream of another one is a
/// failure, and so is a sidecar that can't be read back.  Every value is
/// shell-quoted: IMAGE comes from the layout, in the failure message too
/// (`RustAudit1` H7-02).
fn raw_write_script(
    dump: &[String],
    exe: &str,
    dev: &str,
    bytes: u64,
    chunk: u64,
    image: &str,
    sha: &ImageSha,
) -> String {
    let words = |argv: &[String]| {
        argv.iter()
            .map(|w| shell_quote(w))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let dump = words(dump);
    let st = format!("{RUN_DIR}/raw-dump.status");
    let shown = in_message(image);
    let (first, flag) = match sha {
        ImageSha::None => (String::new(), String::new()),
        ImageSha::Dump(h) => (String::new(), format!(" --sha256 {}", shell_quote(h))),
        ImageSha::Sidecar(argv, path) => {
            let f = format!("{RUN_DIR}/raw.sha256");
            (
                format!(
                    " {} > {f} || {{ echo \"the archiver's dump of {} failed\" >&2; exit 1; }};",
                    words(argv),
                    in_message(path)
                ),
                format!(" --sha256-file {f}"),
            )
        }
    };
    format!(
        "rm -f {st};{first} udevadm settle; {{ {dump}; echo $? > {st}; }} | {} raw-write --size {bytes}{flag} --chunk {chunk} {}; w=$?; [ \"$(cat {st} 2>/dev/null)\" = 0 ] || {{ echo \"the archiver's dump of {shown} failed\" >&2; exit 1; }}; exit $w",
        shell_quote(exe),
        shell_quote(dev)
    )
}

/// VG/LV of raw volume DM (`Layout::raw_dms`), as --accept-empty names it.
pub(crate) fn raw_lv(dm: &Value) -> Option<String> {
    let part = |k: &str| dm.at(&["dm", k]).and_then(Value::as_str);
    Some(format!("{}/{}", part("vg")?, part("lv")?))
}

/// The first origin of LV among THINS, itself without one: what has the same
/// is one tree, whose LVs may share data.
fn first_origin<'a>(thins: &'a [ThinLv], lv: &'a str) -> &'a str {
    let mut top = lv;
    for _ in thins {
        let l = thins.iter().find(|l| l.name == top);
        let Some(o) = l.and_then(|l| l.origin.as_deref()) else {
            break;
        };
        top = o;
    }
    top
}

/// The problem, TEXT, of LV FULL (VG/LV, BYTES long), whose content the dump
/// couldn't read: one --accept-empty FULL answers.
fn unread_problem(text: String, full: &str, bytes: u64) -> Problem {
    Problem::new(ProblemCode::LvUnread, text)
        .with("lv", full)
        .with("bytes", bytes)
}

/// Why a dump took as raw a volume load makes something on
/// (`Layout::made_on_raw`), so what its refusal says to do.
enum RawUnder {
    /// An md array, a LUKS container or a volume group on it: a dump from
    /// before `crate::qubes::stacked_in_use`.
    Older,
    /// A btrfs that was mounted: such a dump too, which neither counted its
    /// devices as in use nor told a thin snapshot of one from a device.
    OlderBtrfs,
    /// A volume group with LVs on it (their names), none of them active: a
    /// dump can't tell the PV in use until one is.
    Inactive(String, Vec<String>),
    /// A volume group none of whose LVs has extents on it: no dump can
    /// tell the PV in use, whatever else of the group is active.
    Unused(String),
    /// A btrfs nothing mounted: a dump can't tell its devices.
    Unmounted,
    /// A ZFS pool: ZFS shows nothing on its members, so a dump of the
    /// unchanged system gives the same; the dump's warning says what to
    /// change first (`dump_warnings`).
    Zfs,
}

/// Whether every device of NAMES (one at least) is a raw volume of DM, the
/// dump's dm devices.
fn all_raw<'v>(dm: &[Value], names: impl Iterator<Item = &'v str>) -> bool {
    let raw = |n: &str| {
        dm.iter()
            .any(|d| d.get_str("name") == Some(n) && d.get("raw_volume").is_some_and(|r| !r.is_null()))
    };
    let mut names = names.peekable();
    names.peek().is_some() && names.all(raw)
}

/// Whether the ZFS pool of label record P (`pools_from_labels`) lies in raw
/// volumes of DM alone: it comes back with their bytes.
pub(crate) fn pool_in_raw_volumes(dm: &[Value], p: &Value) -> bool {
    all_raw(dm, p.arr_at(&["member_devices"]).iter().filter_map(Value::as_str))
}

impl Layout {
    /// The dm devices the dump took as raw volumes (`raw_volume` set).
    pub(crate) fn raw_dms(&self) -> Vec<Value> {
        self.arr(&["storage", "dm_devices"])
            .iter()
            .filter(|d| d.get("raw_volume").is_some_and(|r| !r.is_null()))
            .cloned()
            .collect()
    }

    /// Whether every device of NAMES (one at least) is a raw volume.
    fn all_raw<'v>(&self, names: impl Iterator<Item = &'v str>) -> bool {
        all_raw(self.arr(&["storage", "dm_devices"]), names)
    }

    /// Whether volume group VG lies in raw volumes alone (a virtual
    /// machine's, on its disk): it comes back with their bytes.
    pub(crate) fn in_raw_volumes(&self, vg: &Value) -> bool {
        let pvs = vg.get("physical_volumes").and_then(Value::as_array);
        self.all_raw(
            pvs.into_iter()
                .flatten()
                .map(|p| p.get("device").and_then(Value::as_str).unwrap_or("")),
        )
    }

    /// `pool_in_raw_volumes`, of this layout.
    pub(crate) fn pool_in_raw_volumes(&self, p: &Value) -> bool {
        pool_in_raw_volumes(self.arr(&["storage", "dm_devices"]), p)
    }
}

impl Builder<'_> {
    /// `Layout::raw_dms`.
    pub(crate) fn raw_dms(&self) -> Vec<Value> {
        self.layout.raw_dms()
    }

    /// Whether source device SRC is a raw volume or a raw partition
    /// (crate::rawpart): format leaves it alone.
    pub(crate) fn is_raw_volume(&self, src: &str) -> bool {
        self.raw_dms()
            .iter()
            .any(|d| s(d, "name").as_deref() == Some(src))
            || self.is_raw_partition(src)
    }

    /// Whether source device SRC is a raw partition (crate::rawpart): its
    /// bytes come in the restore stage, so nothing mounts it before.
    pub(crate) fn is_raw_partition(&self, src: &str) -> bool {
        crate::rawpart::of_layout(&self.layout.v)
            .iter()
            .any(|(n, _, _)| n == src)
    }

    /// Whether the dump took any LV as a raw volume.
    pub(crate) fn has_raw_volumes(&self) -> bool {
        !self.raw_dms().is_empty()
    }

    /// The main restore leaves the raw volumes' and raw partitions' images
    /// out: they go to their LVs and partitions, not into the tree; the raw
    /// partitions' directory with them (a `/**` glob leaves out only what
    /// is under it).
    pub(crate) fn raw_globs(&self) -> Vec<String> {
        let mut g = Vec::new();
        if !self.raw_dms().is_empty() {
            g.push(format!("!{}/**", crate::qubes::RAW_DIR));
        }
        if !crate::rawpart::of_layout(&self.layout.v).is_empty() {
            g.push(format!("!{}/**", crate::rawpart::RAWPART_DIR));
            g.push(format!("!{}", crate::rawpart::RAWPART_DIR));
        }
        g
    }

    /// Raw partitions (crate::rawpart): sizes are exact, so a plan whose
    /// raw partition isn't the dump's size (an edited layout; --fit-largest
    /// never chooses one) is refused, by what the table is made from (its
    /// sectors) as by its `size_bytes`.  So is one whose image couldn't be
    /// checked (no SHA-256 in the dump, which couldn't read the partition,
    /// or not one), or isn't at its PARTUUID's path; and one the assemble
    /// stage would make something on (a dump from before they weren't
    /// raw), which the image would be written under.
    pub(crate) fn rawpart_problems(&mut self) {
        let mut problems = Vec::new();
        for (name, uuid, r) in crate::rawpart::of_layout(&self.layout.v) {
            let p = super::layout::find_device(&self.layout.v, &name);
            let want = r.get("size_bytes").and_then(Value::as_u64);
            let json = p.and_then(|p| p.get("size_bytes")).and_then(Value::as_u64);
            let table = self
                .layout
                .disks
                .iter()
                .flat_map(|d| d.parts.iter().map(move |p| (d, p)))
                .find(|(_, p)| p.name == name)
                .and_then(|(d, p)| p.sectors.checked_mul(d.sector_size));
            let human = |n: Option<u64>| n.map_or("none".into(), crate::report::human);
            let why = s(&r, "why").unwrap_or_default();
            // `size_bytes` of the partition may be absent: the table is made
            // from its sectors.
            let wrong = [table, json.or(table)]
                .into_iter()
                .find(|&have| have.is_none() || have != want);
            if let Some(have) = wrong {
                problems.push(format!(
                    "{name} is a raw partition ({why}), which comes back byte for byte, so its size is exact: {} in this plan, {} in the dump",
                    human(have),
                    human(want)
                ));
            }
            let empty = r.get("empty").and_then(Value::as_bool) == Some(true);
            if let Some(t) = p
                .and_then(|p| p.at(&["content", "type"]))
                .and_then(Value::as_str)
                .filter(|t| {
                    super::commands::MADE_BY_ASSEMBLE.contains(t)
                        && !(empty && !crate::rawpart::assembled_if_empty(t))
                })
            {
                problems.push(format!(
                    "{name} is a raw partition, but it holds {t}, which load makes itself: its image would be written under it (a dump from an older bko-holt; dump again)"
                ));
            }
            if empty {
                continue;
            }
            match r.get("sha256").and_then(Value::as_str) {
                None | Some("") => problems.push(format!(
                    "{name} is a raw partition, but the dump has no SHA-256 of it (it couldn't read the partition: dump as root), so its image couldn't be checked"
                )),
                Some(h) if !crate::rawpart::is_sha256(h) => problems.push(format!(
                    "{name} is a raw partition, but its SHA-256 in the dump, {h:?}, isn't one (64 hex digits), so its image couldn't be checked"
                )),
                Some(_) => {}
            }
            let image = crate::rawpart::image_path(&uuid);
            if uuid.is_empty() || s(&r, "image").as_deref() != Some(image.as_str()) {
                problems.push(format!(
                    "{name} is a raw partition, but its image in the dump, {:?}, isn't its PARTUUID's, {image:?}",
                    s(&r, "image").unwrap_or_default()
                ));
            }
        }
        self.problems.extend(problems);
    }

    /// Without --repo: what the restore stage would have done for the raw
    /// partitions.
    pub(crate) fn rawpart_by_hand_note(&self) -> Option<Cmd> {
        let raws = crate::rawpart::of_layout(&self.layout.v);
        (!raws.is_empty()).then(|| {
            Cmd::note(format!(
                "no --repo: the {} raw partitions are written only by the restore stage with --repo (`bko-holt raw-write --size BYTES --sha256 SHA` of the backup's {}/PARTUUID.img onto each, zeros onto an empty slot); by hand, do the same",
                raws.len(),
                crate::rawpart::RAWPART_DIR
            ))
        })
    }

    /// After the main restore: each raw partition's image written to its
    /// partition (only the chunks that differ), its length and SHA-256
    /// checked against the dump's; an empty slot made zero (R6: its GPT
    /// entry is the table's, its old bytes aren't kept).
    pub(crate) fn rawpart_restore(&mut self, prefix: &[String], out: &mut Vec<Cmd>) {
        let raws = crate::rawpart::of_layout(&self.layout.v);
        if raws.is_empty() {
            return;
        }
        let exe = std::env::current_exe()
            .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
        out.push(Cmd::new(&["mkdir", "-p", "-m", "700", RUN_DIR]));
        for (name, _, r) in raws {
            let Some(dev) = self.names.dev(&name) else {
                self.problems.push(format!(
                    "{name} is a raw partition, but nothing in this plan makes it"
                ));
                continue;
            };
            let bytes = r.get("size_bytes").and_then(Value::as_u64).unwrap_or(0);
            let why = s(&r, "why").unwrap_or_default();
            if r.get("empty").and_then(Value::as_bool) == Some(true) {
                let script = format!(
                    "udevadm settle; {} raw-write --size 0 --chunk {} {} < /dev/null",
                    shell_quote(&exe),
                    1u64 << 20,
                    shell_quote(&dev)
                );
                out.push(
                    Cmd::new(&["sh", "-c", &script])
                        .why(format!("{dev} ({name}): zeros where it isn't zero ({why})"))
                        .may_lack(&["udevadm"]),
                );
                continue;
            }
            let image = s(&r, "image").unwrap_or_default();
            let dump = dump_argv(prefix, &self.opts.archiver, &self.opts.snapshot, &image);
            let sha = s(&r, "sha256").map_or(ImageSha::None, ImageSha::Dump);
            let script = raw_write_script(&dump, &exe, &dev, bytes, 1 << 20, &image, &sha);
            out.push(Cmd::new(&["sh", "-c", &script]).why(format!(
                "{image} written to {dev} ({name}, a raw partition: {why}), only the chunks that differ, its {bytes} bytes and SHA-256 checked against the dump's"
            )).archiver().may_lack(&["udevadm"]));
        }
    }

    /// Without --repo: what the restore stage would have made after the
    /// archiver, which a restore by hand must do itself.
    pub(crate) fn thin_by_hand_note(&self) -> Option<Cmd> {
        let raw = self.raw_dms().len();
        let snaps: usize = self
            .layout
            .arr(&["storage", "lvm", "volume_groups"])
            .iter()
            .filter(|vg| !self.in_raw_volumes(vg))
            .filter_map(|vg| self.thin(vg).ok())
            .flat_map(|t| t.pools)
            .flat_map(|p| p.thins)
            .filter(|l| l.origin.is_some())
            .count();
        (raw + snaps > 0).then(|| {
            Cmd::note(format!(
                "no --repo: the {snaps} thin snapshots and {raw} raw volumes are made only by the restore stage with --repo (lvcreate -s after each origin's content, then `bko-holt raw-write` from the backup's {}/VG/LV.img); by hand, do the same",
                crate::qubes::RAW_DIR
            ))
        })
    }

    /// After the main restore: each raw volume's image written to its LV
    /// (linear and other LVs first), then each volume group's thin LVs in
    /// forest order, each snapshot made from its origin as that origin now
    /// is, then given its own content.
    pub(crate) fn thin_restore(&mut self, prefix: &[String], out: &mut Vec<Cmd>) {
        let raw = self.raw_dms();
        let exe = std::env::current_exe()
            .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
        let write = |dm: &Value, dev: &str, bytes: u64, chunk: u64| -> Cmd {
            let r = dm.get("raw_volume").cloned().unwrap_or(Value::Null);
            let image = s(&r, "image").unwrap_or_default();
            let dump = dump_argv(prefix, &self.opts.archiver, &self.opts.snapshot, &image);
            let side = super::rawlist::sidecar(&image);
            let (sha, checked) = if self
                .opts
                .raw_images
                .as_ref()
                .is_some_and(|l| l.holds(&side))
            {
                let argv = dump_argv(prefix, &self.opts.archiver, &self.opts.snapshot, &side);
                (
                    ImageSha::Sidecar(argv, side),
                    ", its SHA-256 checked against the .sha256 beside it in the backup",
                )
            } else {
                (ImageSha::None, "")
            };
            let of = |sha| raw_write_script(&dump, &exe, dev, bytes, chunk, &image, sha);
            let script = of(&sha);
            let plain = of(&ImageSha::None);
            let why = s(&r, "why").unwrap_or_default();
            // The archiver's dump runs inside it (holt-json.md: the plan's
            // `archiver`, the stop's SIGINT); its stdout is the image, so
            // it keeps --no-progress under --json too.
            let c = Cmd::new(&["sh", "-c", &script]).why(format!("{image} written to {dev}, only the chunks that differ from what it holds{checked} ({why})")).archiver().may_lack(&["udevadm"]);
            Cmd {
                planned_argv: (plain != script)
                    .then(|| ["sh", "-c", &plain].map(str::to_string).to_vec()),
                ..c
            }
        };
        // Raw volumes that aren't thin LVs (the general rule: a linear LV
        // holding a partition table or nothing bko-holt can mount).
        let mut thin_names: Vec<(String, String)> = Vec::new();
        for vg in self.layout.arr(&["storage", "lvm", "volume_groups"]) {
            let vn = s(vg, "name").unwrap_or_default();
            for p in thin_of(vg).map(|t| t.pools).unwrap_or_default() {
                thin_names.extend(p.thins.iter().map(|l| (vn.clone(), l.name.clone())));
            }
        }
        if !raw.is_empty() {
            out.push(Cmd::new(&["mkdir", "-p", "-m", "700", RUN_DIR]));
        }
        for dm in &raw {
            let (vg, lv) = (
                dm.at(&["dm", "vg"])
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                dm.at(&["dm", "lv"])
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            );
            if thin_names.contains(&(vg.clone(), lv.clone()))
                || self.accepted.contains(&format!("{vg}/{lv}"))
            {
                continue;
            }
            let bytes = dm.get("size_bytes").and_then(Value::as_u64).unwrap_or(0);
            out.push(write(
                dm,
                &format!("/dev/mapper/{}", mapper_name(&vg, &lv)),
                bytes,
                64 << 10,
            ));
        }
        for vg in self
            .layout
            .arr(&["storage", "lvm", "volume_groups"])
            .to_vec()
        {
            if self.in_raw_volumes(&vg) {
                continue;
            }
            let Ok(thin) = self.thin(&vg) else { continue };
            if thin.pools.iter().all(|p| p.thins.is_empty()) {
                continue;
            }
            let name = s(&vg, "name").unwrap_or_default();
            let devices = self.pv_devices(&vg);
            let lvm = |argv: Vec<&str>| {
                argv.iter()
                    .map(|w| shell_quote(w))
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            for p in &thin.pools {
                let chunk = p.chunk_bytes.unwrap_or(64 << 10).max(4096);
                for l in &p.thins {
                    let full = format!("{name}/{}", l.name);
                    let dev = format!("/dev/mapper/{}", mapper_name(&name, &l.name));
                    let dm = self
                        .layout
                        .arr(&["storage", "dm_devices"])
                        .iter()
                        .find(|d| {
                            d.at(&["dm", "vg"]).and_then(Value::as_str) == Some(name.as_str())
                                && d.at(&["dm", "lv"]).and_then(Value::as_str)
                                    == Some(l.name.as_str())
                                && d.at(&["dm", "lv_layer"]).is_none_or(Value::is_null)
                        })
                        .cloned();
                    let is_raw = dm
                        .as_ref()
                        .is_some_and(|d| d.get("raw_volume").is_some_and(|r| !r.is_null()));
                    if let Some(o) = &l.origin {
                        // (thin_problems says why.)
                        if !is_raw {
                            continue;
                        }
                        let k = if l.attrs.activation_skip { "y" } else { "n" };
                        let mut a: Vec<String> = [
                            "--snapshot",
                            &format!("{name}/{o}"),
                            "-n",
                            &l.name,
                            "--setactivationskip",
                            k,
                        ]
                        .iter()
                        .map(ToString::to_string)
                        .collect();
                        for tag in &l.attrs.tags {
                            a.extend(["--addtag".into(), tag.clone()]);
                        }
                        let rest: Vec<&str> = a.iter().map(String::as_str).collect();
                        let exists = lvm(lvm_argv("lvs", &devices, &[&full]));
                        let mut script = format!(
                            "{exists} >/dev/null 2>&1 || {}",
                            lvm(lvm_argv("lvcreate", &devices, &rest))
                        );
                        let origin_bytes = p
                            .thins
                            .iter()
                            .find(|x| &x.name == o)
                            .map_or(l.bytes, |x| x.bytes);
                        if l.bytes != origin_bytes {
                            let size = lvm_size(l.bytes);
                            let get = lvm(lvm_argv(
                                "lvs",
                                &devices,
                                &[
                                    "--noheadings",
                                    "--units",
                                    "b",
                                    "--nosuffix",
                                    "-o",
                                    "lv_size",
                                    &full,
                                ],
                            ));
                            script += &format!(
                                " && {{ [ \"$({get} | tr -d ' ')\" = {} ] || {}; }}",
                                l.bytes,
                                lvm(lvm_argv(
                                    "lvresize",
                                    &devices,
                                    &["--yes", "--fs", "ignore", "-L", &size, &full]
                                ))
                            );
                        }
                        if thin.no_autoactivation.contains(&l.name) {
                            script += &format!(" && {}", lvm(no_autoactivation(&devices, &full)));
                        }
                        if l.attrs.activation_skip {
                            script += &format!(
                                " && {}",
                                lvm(lvm_argv(
                                    "lvchange",
                                    &devices,
                                    &["--activate", "y", "--ignoreactivationskip", &full]
                                ))
                            );
                        }
                        let size_note = if l.bytes != origin_bytes {
                            format!(
                                ", resized to its own {} ({} for its origin)",
                                crate::report::human(l.bytes),
                                crate::report::human(origin_bytes)
                            )
                        } else {
                            String::new()
                        };
                        let leftover = if l.name.ends_with("-snap") {
                            "; a leftover -snap (its qube was running, or Qubes stopped uncleanly, when the dump was made), made like any snapshot"
                        } else {
                            ""
                        };
                        out.push(Cmd::new(&["sh", "-c", &script]).why(format!(
                            "thin snapshot {full}: lvcreate -s of {name}/{o} as its content now is, activation skip {} as on the source{}{size_note}{leftover}",
                            if l.attrs.activation_skip { "on (-ky; activated with -K to be written)" } else { "off (-kn)" },
                            if thin.no_autoactivation.contains(&l.name) { ", no autoactivation" } else { "" }
                        )));
                        if l.attrs.read_only {
                            self.closers.push(super::commands::lv_flag_closer(
                                Cmd::new(&lvm_argv(
                                    "lvchange",
                                    &devices,
                                    &["--permission", "r", &full],
                                ))
                                .why(format!("{full}: read-only, as on the source")),
                                &devices,
                            ));
                        }
                    }
                    let stored = is_raw && !self.accepted.contains(&full);
                    if let Some(dm_val) = dm.as_ref().filter(|_| stored) {
                        out.push(write(dm_val, &dev, l.bytes, chunk));
                    } else if self.volatile(&name, &l.name) {
                        self.notes.push(format!("{full}: Qubes's volatile volume, made empty (Qubes makes it again at each start of its qube)"));
                    }
                }
            }
        }
    }

    /// VG's PVs here, as LVM's `--devices` takes them.
    fn pv_devices(&self, vg: &Value) -> String {
        vg.get("physical_volumes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|pv| {
                let src = s(pv, "device").unwrap_or_default();
                self.names.node(&src)
            })
            .collect::<Vec<_>>()
            .join(",")
    }

    /// The thin snapshots of the groups load makes: not one --accept-empty
    /// names, which assemble makes as a thin LV of its own.  (One without a
    /// device in the dump is a problem, `thin_problems`.)
    pub(crate) fn thin_snapshots(&self) -> Vec<ThinSnapshot> {
        let mut out = Vec::new();
        for vg in self.layout.arr(&["storage", "lvm", "volume_groups"]) {
            if self.in_raw_volumes(vg) {
                continue;
            }
            let name = s(vg, "name").unwrap_or_default();
            let Ok(thin) = self.thin(vg) else { continue };
            for l in thin.pools.into_iter().flat_map(|p| p.thins) {
                let src = self.lv_dm(&name, &l.name).and_then(|d| s(d, "name"));
                if let (Some(src), Some(_)) = (src, &l.origin) {
                    out.push(ThinSnapshot {
                        src,
                        vg: name.clone(),
                        lv: l.name,
                        devices: self.pv_devices(vg),
                    });
                }
            }
        }
        out
    }

    /// `crate::qubes::is_volatile` by the dump.
    pub(super) fn volatile(&self, vg: &str, lv: &str) -> bool {
        let q = self.layout.v.at(&["storage", "qubes"]);
        crate::qubes::is_volatile(q, self.is_qubes(), vg, lv)
    }

    /// `thin_of`, with the snapshots --accept-empty names as thin LVs of
    /// their own, without an origin.
    pub(crate) fn thin(&self, vg: &Value) -> Result<Thin, String> {
        let mut t = thin_of(vg)?;
        let name = s(vg, "name").unwrap_or_default();
        for l in t.pools.iter_mut().flat_map(|p| p.thins.iter_mut()) {
            if self.accepted.contains(&format!("{name}/{}", l.name)) {
                l.origin = None;
            }
        }
        Ok(t)
    }

    /// Whether POOL of group VG holds what the restore writes to it once
    /// --accept-empty brings some of its thin LVs back empty.  What shared
    /// data through one of those shares nothing any more, and is written
    /// whole: each LV that stays, of the same first origin, whose own origin
    /// is none or empty now.  The source's use has the largest of them; the
    /// others come on top.  Nor is it ever more than all that stay had
    /// mapped.  What the empty ones held stays counted: another LV may share
    /// it without a common origin in the dump (LVM forgets one that is
    /// removed), and no figure rules that out.  A problem where that can't
    /// fit: the restore would fill the pool with the disks already erased.
    /// Only a note where the dump lacks a figure, as `pool_use_note`.
    pub(crate) fn pool_unshared(&mut self, vg: &Value, pool: &ThinPool) {
        let name = s(vg, "name").unwrap_or_default();
        let empty = |lv: &str| self.accepted.contains(&format!("{name}/{lv}"));
        // (POOL's own snapshots have lost an origin already, `thin`.)
        let Some(src) = thin_of(vg)
            .ok()
            .and_then(|t| t.pools.into_iter().find(|p| p.name == pool.name))
        else {
            return;
        };
        let first = |lv| first_origin(&src.thins, lv);
        let mut trees: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for l in &src.thins {
            if empty(&l.name) || l.origin.as_deref().is_some_and(|o| !empty(o)) {
                continue;
            }
            trees.entry(first(&l.name)).or_default().push(&l.name);
        }
        trees.retain(|_, whole| whole.len() > 1);
        if trees.is_empty() {
            return;
        }
        let whole: Vec<&str> = trees.values().flatten().copied().collect();
        let list = whole
            .iter()
            .map(|l| format!("{name}/{l}"))
            .collect::<Vec<_>>()
            .join(", ");
        let what = format!(
            "thin pool {name}/{}: with what --accept-empty brings back empty, {list} share nothing any more and are written whole",
            pool.name
        );
        let lvs = vg.get("logical_volumes").and_then(Value::as_array);
        let mut mapped: BTreeMap<&str, u64> = BTreeMap::new();
        for l in src.thins.iter().filter(|l| !empty(&l.name)) {
            let lv = lvs
                .into_iter()
                .flatten()
                .find(|x| s(x, "name").as_deref() == Some(l.name.as_str()));
            if let Some(m) = lv.and_then(|x| x.get("mapped_bytes")?.as_u64()) {
                mapped.insert(&l.name, m.min(l.bytes));
            }
        }
        let known = src.thins.iter().filter(|l| !empty(&l.name)).count() == mapped.len();
        let Some(used) = pool.data_used.filter(|_| known) else {
            self.notes.push(format!(
                "{what}; the dump doesn't say how much each of its LVs held, so whether that fits isn't known"
            ));
            return;
        };
        let more: u64 = trees
            .values()
            .map(|whole| {
                let sizes = whole.iter().map(|l| mapped[l]);
                sizes.clone().sum::<u64>() - sizes.max().unwrap_or(0)
            })
            .sum();
        let need = (used + more).min(mapped.values().sum());
        if need > pool.data_bytes {
            let h = crate::report::human;
            self.problems.push(format!(
                "{what}: it may have to hold {}, more than the {} it is made with here, so the restore could fill it with the disks already erased: restore to a larger disk with --fit-largest, or choose a backup that has the missing volumes",
                h(need),
                h(pool.data_bytes)
            ));
        }
    }

    /// A note where POOL of group VG held what the source had in use, and may
    /// not hold what the restore writes: a snapshot is made of its origin as
    /// that is now, so it gets for itself what it shared only with other
    /// snapshots, and zeros over what its origin was given since (`write_diff`
    /// writes those too).  The dump doesn't say what is shared with whom, and
    /// a restore whose data does fit isn't to be stopped, so no problem.
    /// Nothing where it lacks a figure, as for a snapshot that wasn't active.
    pub(crate) fn pool_snapshots_note(&mut self, vg: &Value, pool: &ThinPool) {
        let name = s(vg, "name").unwrap_or_default();
        let empty = |lv: &str| self.accepted.contains(&format!("{name}/{lv}"));
        let lvs = vg.get("logical_volumes").and_then(Value::as_array);
        let mut mapped: BTreeMap<&str, u64> = BTreeMap::new();
        for l in &pool.thins {
            let mut of = lvs.into_iter().flatten();
            let lv = of.find(|x| s(x, "name").as_deref() == Some(l.name.as_str()));
            let m = lv.and_then(|x| x.get("mapped_bytes")?.as_u64());
            let m = if empty(&l.name) { Some(0) } else { m };
            let Some(m) = m else { return };
            mapped.insert(&l.name, m.min(l.bytes));
        }
        let Some(used) = pool.data_used.filter(|&u| u <= pool.data_bytes) else {
            return;
        };
        // A tree's largest LV, and how many snapshots it has.
        let mut trees: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
        for l in &pool.thins {
            let t = trees.entry(first_origin(&pool.thins, &l.name)).or_default();
            t.0 = t.0.max(mapped[l.name.as_str()]);
            t.1 += u64::from(l.origin.is_some());
        }
        let largest: u64 = trees.values().map(|t| t.0).sum();
        let snaps = trees.values().map(|t| t.1).max().unwrap_or(0);
        // What a snapshot and its origin had mapped, up to its size: the most
        // it can get.  And less where the trees held little beside their
        // largest LVs: the two then shared all but what doesn't fit in that,
        // and each byte beside it is written twice at most, for each snapshot
        // of one tree.  Not known where one comes back empty, or where the
        // figures show that trees share (`pool_unshared`), nor where an origin
        // isn't a raw volume: made anew and filled from files, it has them
        // elsewhere than the snapshot's image does.
        let (mut most, mut less) = (0, 2 * snaps * used.saturating_sub(largest));
        for l in &pool.thins {
            let own = mapped[l.name.as_str()];
            let Some(o) = l.origin.as_deref() else {
                (most, less) = (most + own, less + own);
                continue;
            };
            let two = own + mapped.get(o).copied().unwrap_or(0);
            let tree = trees[first_origin(&pool.thins, o)].0;
            most += two.min(l.bytes);
            less += two.min(l.bytes).min((2 * tree).saturating_sub(two));
        }
        let raw: Vec<String> = self.raw_dms().iter().filter_map(raw_lv).collect();
        let mut origins = pool.thins.iter().filter_map(|l| l.origin.as_deref());
        let imaged = origins.all(|o| raw.contains(&format!("{name}/{o}")));
        if largest <= used && imaged && !pool.thins.iter().any(|l| empty(&l.name)) {
            most = most.min(less);
        }
        if most > pool.data_bytes {
            let h = crate::report::human;
            self.notes.push(format!(
                "thin pool {name}/{}: the source had {} of its data in use, but the restore may write more: each snapshot is made from its origin as that is now, so what it shared only with other snapshots is written again for each, and zeros where its origin was given data since. The dump can't tell how much that is: up to {}, and the pool is made with {} here. If it is more than that, the pool runs full with the disks already erased; a larger disk with --fit-largest gives it room",
                pool.name,
                h(used),
                h(most),
                h(pool.data_bytes)
            ));
        }
    }

    /// `Layout::in_raw_volumes`.
    pub(crate) fn in_raw_volumes(&self, vg: &Value) -> bool {
        self.layout.in_raw_volumes(vg)
    }

    /// `Layout::pool_in_raw_volumes`.
    pub(crate) fn pool_in_raw_volumes(&self, p: &Value) -> bool {
        self.layout.pool_in_raw_volumes(p)
    }

    /// The dump's device of LV VG/LV itself (not a layer of it).
    fn lv_dm(&self, vg: &str, lv: &str) -> Option<&Value> {
        self.layout
            .arr(&["storage", "dm_devices"])
            .iter()
            .find(|d| {
                d.at(&["dm", "vg"]).and_then(Value::as_str) == Some(vg)
                    && d.at(&["dm", "lv"]).and_then(Value::as_str) == Some(lv)
                    && d.at(&["dm", "lv_layer"]).is_none_or(Value::is_null)
            })
    }

    /// The LVs load makes but whose content nothing gives back, as the dump
    /// has no device for them (inactive then, and not activated for the
    /// dump): the thin, linear and striped ones of `inactive_lvs` and every
    /// thin snapshot without a device.  Another type is `vg_metadata`'s to
    /// refuse.
    fn unread(&self) -> Vec<InactiveLv> {
        let Some(lvm) = self.layout.v.at(&["storage", "lvm"]) else {
            return Vec::new();
        };
        let q = self.layout.v.at(&["storage", "qubes"]);
        let dm = self.layout.arr(&["storage", "dm_devices"]);
        let mut out = crate::qubes::inactive_lvs(lvm, dm, q, self.is_qubes());
        out.retain(|l| matches!(l.kind.as_str(), "thin" | "striped"));
        for vg in self.layout.arr(&["storage", "lvm", "volume_groups"]) {
            if self.in_raw_volumes(vg) {
                continue;
            }
            let name = s(vg, "name").unwrap_or_default();
            let Ok(thin) = thin_of(vg) else { continue };
            for l in thin.pools.into_iter().flat_map(|p| p.thins) {
                if l.origin.is_none()
                    || self.lv_dm(&name, &l.name).is_some()
                    || out.iter().any(|x| x.vg == name && x.lv == l.name)
                {
                    continue;
                }
                out.push(InactiveLv {
                    vg: name.clone(),
                    lv: l.name,
                    bytes: l.bytes,
                    kind: "thin".into(),
                    skip: l.attrs.activation_skip,
                    origin: l.origin,
                    external: false,
                });
            }
        }
        out
    }

    /// The raw volumes --accept-empty names, but for one whose image the
    /// backup has (`rawlist::check`'s listing) or that load makes something
    /// on (refused all the same, `raw_stack_problems`).  Without a listing
    /// all of them: a stage after restore alone doesn't look, the restore
    /// stage having looked, nor does `status`, which must find the LVs as
    /// assemble made them; a run that would wipe, make or fill one without
    /// having looked is refused (`accept_empty_unknown`).
    fn unstored(&self) -> Vec<InactiveLv> {
        let lv_of = |vg: &str, lv: &str| -> Option<Value> {
            self.layout
                .arr(&["storage", "lvm", "volume_groups"])
                .iter()
                .find(|g| s(g, "name").as_deref() == Some(vg))?
                .get("logical_volumes")
                .and_then(Value::as_array)?
                .iter()
                .find(|l| s(l, "name").as_deref() == Some(lv))?
                .at(&["segments", "0"])
                .cloned()
        };
        let mut out = Vec::new();
        for d in self.raw_dms() {
            let image = d.at(&["raw_volume", "image"]).and_then(Value::as_str);
            let there = |l: &super::rawlist::Listing| image.is_some_and(|i| l.holds(i));
            let Some(full) = raw_lv(&d).filter(|f| self.opts.accept_empty.contains(f)) else {
                continue;
            };
            let Some((vg, lv)) = full.split_once('/') else {
                continue;
            };
            if self.opts.raw_images.as_ref().is_some_and(there)
                || self.layout.under_made(&s(&d, "name").unwrap_or_default())
            {
                continue;
            }
            let seg = lv_of(vg, lv).unwrap_or(Value::Null);
            let thin = s(&seg, "type").as_deref() == Some("thin");
            out.push(InactiveLv {
                vg: vg.to_string(),
                lv: lv.to_string(),
                bytes: d.get("size_bytes").and_then(Value::as_u64).unwrap_or(0),
                kind: if thin { "thin" } else { "striped" }.into(),
                skip: false,
                origin: s(&seg, "origin").filter(|_| thin),
                external: false,
            });
        }
        out
    }

    /// Each LV of `unread`: a problem, as a thin one would come back empty,
    /// and a linear or striped one (made by vgcfgrestore) holding whatever
    /// its new place on the disks held; with --accept-empty a note of what
    /// comes back instead, as for each of `unstored`.  One --accept-empty
    /// names that isn't among them is a problem.
    pub(crate) fn unread_problems(&mut self) {
        let mut found = self.unread();
        found.extend(self.unstored());
        let h = crate::report::human;
        for l in &found {
            let full = format!("{}/{}", l.vg, l.lv);
            let size = h(l.bytes);
            let thin = l.kind == "thin";
            if self.opts.accept_empty.contains(&full) {
                let note = match &l.origin {
                    Some(o) => format!(
                        "--accept-empty: thin snapshot {full} of {o} ({size}) comes back as an empty thin LV of its own, not as a snapshot of {o}; a snapshot of it is made from that, and gets its own content"
                    ),
                    None if thin => {
                        format!("--accept-empty: thin LV {full} ({size}) comes back empty")
                    }
                    None => format!(
                        "--accept-empty: LV {full} ({size}) comes back without its content: its signatures and its first {} MiB and last {} MiB are cleared, and the rest holds whatever its place on the target disks held",
                        ZERO_HEAD >> 20,
                        ZERO_TAIL >> 20
                    ),
                };
                self.notes.push(note);
                self.accepted.insert(full);
                continue;
            }
            let comes = match (&l.origin, thin) {
                // (thin_problems' words.)
                (Some(_), _) => continue,
                (None, true) => "empty",
                (None, false) => "with whatever its place on the target disks holds",
            };
            let text = format!(
                "{} {full} ({size}) wasn't active when the dump was made, so the dump has no device for it and its content wasn't read: load would make it {comes}; activate it (lvchange -ay{} {full}), then dump and back up again, remove it if nothing needs it, or give --accept-empty {full} if it may come back empty",
                if thin { "thin LV" } else { "LV" },
                if l.skip { " -K" } else { "" }
            );
            self.coded(unread_problem(text, &full, l.bytes));
        }
    }

    /// A problem for each --accept-empty that answers nothing: neither an LV
    /// of `unread` nor one of the devices with nothing recognised on them
    /// (load/unrecognised.rs: their names NAMED and source names DEVS), an
    /// unbacked filesystem's (`only_copy`'s), a stale same-named ZFS pool's
    /// (`zfs_stale_pool`'s) or that of one that wasn't imported
    /// (`zfs_not_imported`'s, load/unbacked.rs), nor a pool with something that no
    /// backup has, nor that (load/zfslost.rs), nor a target (left_out.rs).
    pub(crate) fn accept_empty_unknown(&mut self, named: &[&str], devs: &[&str]) {
        let found = self.unread();
        // (Format and mount leave a raw volume alone: a resume may run one
        // of them with the repository's password gone.)
        let touches = self.opts.stages().iter().any(|s| {
            matches!(
                s,
                Stage::Plan | Stage::Partition | Stage::Assemble | Stage::Restore
            )
        });
        for full in &self.opts.accept_empty {
            // A raw volume: only one the backup hasn't (`unstored`).
            if let Some(d) = self
                .raw_dms()
                .iter()
                .find(|d| raw_lv(d).as_deref() == Some(full.as_str()))
            {
                let image = d.at(&["raw_volume", "image"]).and_then(Value::as_str);
                let image = image.unwrap_or("none");
                match &self.opts.raw_images {
                    Some(l) if l.holds(image) => self.problems.push(format!(
                        "--accept-empty {full}: its raw image {image} is in the backup, so it comes back with its content: leave --accept-empty {full} out"
                    )),
                    None if touches => self.problems.push(format!(
                        "--accept-empty {full}: a raw volume, which comes back from its image {image} where the backup has it, and this run couldn't look whether it does: that takes --repo, --password-file and a listing that works"
                    )),
                    _ => {}
                }
                continue;
            }
            if self.accepted.contains(full)
                || named.contains(&full.as_str())
                || devs.contains(&full.as_str())
                || self.accepts_unbacked(full)
                || self.accepts_left_out(full)
                || self.zfs_stale.iter().any(|z| z.dev == *full)
            {
                continue;
            }
            let names: Vec<String> = found.iter().map(|l| format!("{}/{}", l.vg, l.lv)).collect();
            let mut also = if names.is_empty() {
                "this layout has none".to_string()
            } else {
                format!("those are {}", names.join(", "))
            };
            if !named.is_empty() {
                let list = named.join(", ");
                also = format!("{also}; nor a mounted device with nothing recognised on it ({list})");
            }
            self.problems.push(format!(
                "--accept-empty {full}: not an LV whose content the dump couldn't read; {also}"
            ));
        }
    }

    /// The volumes of VG that assemble makes, where the dump has a device of
    /// none of them (OUTS, the group's devices there): all were inactive when
    /// it was made.  Each as `VG/LV`, and its node.  Without them nothing
    /// says that assemble has a group to make: --through skipped the stage as
    /// one with nothing to do (docs/design/mx.md, 2026-12-29).  A pool of no
    /// thin LV has a node itself.  Not a thin snapshot, which the restore
    /// stage makes.  None, and a warning, for a group that LVM can't make as
    /// the dump has it.
    pub(crate) fn unseen_volumes(
        &mut self,
        vg: &Value,
        outs: &[(String, String)],
    ) -> Vec<(String, String)> {
        let name = s(vg, "name").unwrap_or_default();
        // (Neither a group nor a name LVM doesn't take: `vg` refuses it.)
        let Ok(thin) = self.thin(vg) else {
            return Vec::new();
        };
        let snapshot = |lv: &str| {
            let mut all = thin.pools.iter().flat_map(|p| &p.thins);
            all.any(|l| l.name == lv && l.origin.is_some())
        };
        let seen = outs.iter().any(|(src, _)| {
            let d = self.layout.device(src);
            let lv = d.and_then(|d| d.at(&["dm", "lv"])?.as_str());
            !lv.is_some_and(snapshot)
        });
        if seen {
            return Vec::new();
        }
        let list = |v: &Value, k: &str| -> Vec<String> {
            let all = v.get(k).and_then(Value::as_array).into_iter().flatten();
            all.filter_map(|x| x.as_str().map(str::to_string)).collect()
        };
        let lvs = vg.get("logical_volumes").and_then(Value::as_array);
        let mut names: Vec<String> = lvs
            .into_iter()
            .flatten()
            .filter(|l| l.get("status").is_none() || list(l, "status").iter().any(|x| x == "VISIBLE"))
            .filter_map(|l| s(l, "name"))
            .filter(|l| !thin.dropped.contains(l))
            .collect();
        for p in &thin.pools {
            let own = p.thins.iter().filter(|l| l.origin.is_none());
            let before = names.len();
            names.extend(own.map(|l| l.name.clone()));
            if names.len() == before {
                names.push(p.name.clone());
            }
        }
        let safe = |n: &String| crate::sys::safe_lvm_name(n);
        if names.is_empty() || !safe(&name) || !names.iter().all(safe) {
            return Vec::new();
        }
        if let Some(why) = self.group_lvm_wont_make(vg, &name) {
            self.notes.push(format!(
                "WARNING: volume group {name}: load can't make it again: {why}. Its volumes ({}) don't come back, not even empty, and the restore ends with exit 1",
                names.join(", ")
            ));
            return Vec::new();
        }
        names
            .into_iter()
            .map(|l| {
                let node = format!("/dev/mapper/{}", mapper_name(&name, &l));
                (format!("{name}/{l}"), node)
            })
            .collect()
    }

    /// Why assemble would fail on VG, NAME, no volume of which was active
    /// when the dump was made: LVM couldn't have activated it there either.
    fn group_lvm_wont_make(&self, vg: &Value, name: &str) -> Option<String> {
        let status = vg.get("status").and_then(Value::as_array);
        if status.is_some_and(|a| a.iter().any(|x| x.as_str() == Some("EXPORTED"))) {
            return Some("it was exported (vgexport) when the dump was made, and LVM activates no volume of such a group; to have it in the next backup, run vgimport on the source, activate it, then dump and back up again".into());
        }
        let groups = self.layout.arr(&["storage", "lvm", "volume_groups"]);
        let mut same = groups
            .iter()
            .filter(|g| s(g, "name").as_deref() == Some(name) && !self.in_raw_volumes(g));
        if same.nth(1).is_some() {
            return Some("the source has two groups of that name, and LVM can't have the volumes of both active; to have both in the next backup, rename one on the source (vgrename with its UUID), then dump and back up again".into());
        }
        let ext = vg.get("extent_size_bytes").and_then(Value::as_u64)?;
        let pvs = vg.get("physical_volumes").and_then(Value::as_array)?;
        pvs.iter().find_map(|p| {
            let n = |k: &str| p.get(k).and_then(Value::as_u64);
            let dev = s(p, "device")?;
            let need = n("pe_count")?.checked_mul(ext)?.checked_add(n("pe_start_bytes")?)?;
            let has = self.bytes_here(&dev, 0)?;
            let h = crate::report::human;
            (need > has).then(|| {
                format!(
                    "its physical volume on {dev} needs {}, and {dev} has {}; check the group on the source (vgck, pvs), then dump and back up again",
                    h(need),
                    h(has)
                )
            })
        })
    }

    /// The linear and striped LVs of VG that --accept-empty names, right
    /// after vgcfgrestore made them where the target disks hold something
    /// else's old bytes: what the partition stage does to a disk.
    pub(crate) fn accepted_wipes(&self, vg: &Value) -> Vec<Cmd> {
        let name = s(vg, "name").unwrap_or_default();
        let mut out = Vec::new();
        let mut lvs = self.unread();
        lvs.extend(self.unstored());
        for l in lvs
            .iter()
            .filter(|l| l.kind == "striped" && l.vg == name)
            .filter(|l| self.accepted.contains(&format!("{}/{}", l.vg, l.lv)))
        {
            let dev = format!("/dev/mapper/{}", mapper_name(&l.vg, &l.lv));
            if out.is_empty() {
                out.push(Cmd::new(&["udevadm", "settle"]));
            }
            out.push(Cmd::new(&["wipefs", "--all", &dev]).why(format!(
                "{name}/{}: --accept-empty: no old signature on it",
                l.lv
            )));
            if l.bytes >= ZERO_HEAD + ZERO_TAIL {
                out.extend(zero_disk(&dev));
            } else {
                out.push(zero(&dev, 512, 0, l.bytes / 512));
            }
        }
        out
    }

    /// A note for an LV that format makes a filesystem on and that nothing
    /// of the backup goes to: it was active and mounted nowhere when the
    /// dump was made (a running container's root filesystem, which is
    /// mounted in the container alone), and isn't one of `backup_sources`.
    /// Not a Qubes volatile volume, which is meant to be empty.
    pub(crate) fn unmounted_lv_note(&mut self, src: &str, c: &Value) {
        let ty = s(c, "type").unwrap_or_default();
        if ty == "swap" {
            return;
        }
        let Some(d) = self.layout.device(src) else {
            return;
        };
        let dm = |k: &str| d.at(&["dm", k]).and_then(Value::as_str);
        let (Some("lvm"), Some(vg), Some(lv)) = (dm("target"), dm("vg"), dm("lv")) else {
            return;
        };
        if self.has_files(src, c) || self.volatile(vg, lv) {
            return;
        }
        self.notes.push(format!(
            "{vg}/{lv}: its {ty} is made anew and stays empty: it was mounted nowhere when the dump was made (a running container's is mounted in the container alone), so no backup of files has what was on it; back that up another way"
        ));
        // (Refused where a target holds it.)
        let lost = Unbacked::beside(self.layout, src).or_else(|| self.lost_lv(src, c));
        self.unbacked.extend(lost);
    }

    /// Whether the backup has files of the filesystem C on SRC: it was
    /// mounted when the dump was made, or is one of `backup_sources`.
    pub(crate) fn has_files(&self, src: &str, c: &Value) -> bool {
        // Every device of a btrfs of several.
        let uuid = s(c, "uuid");
        let mut devs = vec![src.to_string()];
        if s(c, "type").as_deref() == Some("btrfs") {
            devs.extend(
                self.layout
                    .arr(&["storage", "btrfs"])
                    .iter()
                    .filter(|f| uuid.is_some() && s(f, "uuid") == uuid)
                    .filter_map(|f| f.get("devices").and_then(Value::as_array))
                    .flatten()
                    .filter_map(|x| x.as_str().map(str::to_string)),
            );
        }
        let mounted = |n: &String| {
            let at = self.layout.device(n).and_then(|x| x.get("mounted_at"));
            at.and_then(Value::as_array).is_some_and(|a| !a.is_empty())
        };
        self.layout
            .arr(&["storage", "backup_sources"])
            .iter()
            .chain(self.layout.arr(&["storage", "mounts"]))
            .any(|x| s(x, "device").is_some_and(|n| devs.contains(&n)))
            || devs.iter().any(mounted)
    }

    /// Whether NAME's device sits on SRC, straight or through others.
    pub(crate) fn sits_on(&self, name: &str, src: &str, depth: usize) -> bool {
        let under = self.layout.slaves(name);
        under.iter().any(|x| x == src)
            || (depth < 8 && under.iter().any(|x| self.sits_on(x, src, depth + 1)))
    }

    /// A note for an LV load makes that was active when the dump was made
    /// and holds what assemble would rebuild from its inside, but the dump
    /// shows no inside: a LUKS container that was closed, a PV of no volume
    /// group here, a member of no md array here (a guest's, as like as not,
    /// straight on its disk).  Not one the layout does rebuild (the
    /// container open, the group or array made), nor a raw volume.
    pub(crate) fn closed_lv_note(&mut self, src: &str, ty: &str) {
        let named = |sect: &str, crypt: bool| {
            self.layout
                .arr(&["storage", sect])
                .iter()
                .filter(|d| {
                    !crypt || d.at(&["dm", "target"]).and_then(Value::as_str) == Some("crypt")
                })
                .filter_map(|d| s(d, "name"))
                .any(|n| self.sits_on(&n, src, 0))
        };
        let what = match ty {
            "crypto_LUKS" if !named("dm_devices", true) => {
                "a LUKS container that was closed when the dump was made"
            }
            "LVM2_member"
                if !self
                    .layout
                    .arr(&["storage", "lvm", "volume_groups"])
                    .iter()
                    .filter_map(|g| g.get("physical_volumes").and_then(Value::as_array))
                    .flatten()
                    .any(|p| s(p, "device").as_deref() == Some(src)) =>
            {
                "an LVM physical volume of no volume group in the dump"
            }
            // (Not a stale member of an array that the dump has.)
            "linux_raid_member"
                if !named("md_arrays", false) && !super::unbacked::array_runs(self.layout, src) =>
            {
                "a member of an md array that wasn't running when the dump was made"
            }
            _ => return,
        };
        let Some(d) = self.layout.device(src) else {
            return;
        };
        let dm = |k: &str| d.at(&["dm", k]).and_then(Value::as_str);
        let (Some("lvm"), Some(vg), Some(lv)) = (dm("target"), dm("vg"), dm("lv")) else {
            // A closed LUKS container on a partition, a whole disk or an md
            // array (crypttab's noauto, one opened by hand) loses as much
            // (crypto-1): its partition is made anew, its ends zeroed, so
            // not even its header comes back.  A note, as for an LV's.
            if ty == "crypto_LUKS" && self.names.dev(src).is_some() && !self.is_raw_volume(src)
            {
                self.closed_luks_note(src);
            } else if ty == "linux_raid_member"
                && self.closed_container(src)
                && !self.said_unbacked(&[src.to_string()])
            {
                // A member of an array that wasn't running, on a partition
                // or a whole disk: as much is lost (audit list A item 8).
                // (Beside an own tree `apart_notes` has said so.)
                self.closed_md_note(src);
            }
            return;
        };
        if !self.names.made.contains_key(src) || self.is_raw_volume(src) || self.volatile(vg, lv) {
            return;
        }
        let note = format!(
            "{vg}/{lv}: it holds {what}, so load makes nothing on it and nothing puts its content back (on the source's own disk some of it may be left, but don't count on that): the dump couldn't see inside it, and no backup of files has what is in it; back that up another way"
        );
        self.notes.push(note);
        // (Refused where a target holds it.)
        let lost = self.layout.content(src).and_then(|c| self.lost_lv(src, c));
        self.unbacked.extend(lost);
    }

    /// `closed_lv_note`'s note for SRC, a partition, whole disk or md array
    /// load makes that holds a LUKS container no crypt device was open on
    /// when the dump was made.
    fn closed_luks_note(&mut self, src: &str) {
        self.closed_luks.push(src.to_string());
        let uuid = self.layout.content(src).and_then(|c| s(c, "uuid"));
        let tab = self
            .layout
            .arr(&["storage", "crypttab"])
            .iter()
            .find(|e| {
                s(e, "resolves_to").as_deref() == Some(src)
                    || uuid.as_ref().is_some_and(|u| {
                        s(e, "device").is_some_and(|d| d.eq_ignore_ascii_case(&format!("UUID={u}")))
                    })
            })
            .and_then(|e| s(e, "name"));
        let (named, line) = match &tab {
            Some(n) => (
                format!(" (crypttab's {n})"),
                format!("; the restored crypttab's line {n} names a LUKS UUID nothing has then"),
            ),
            None => (String::new(), String::new()),
        };
        let todo = self.reopen("open it (cryptsetup open)");
        self.notes.push(format!(
            "{src}: it holds a LUKS container{named} that was closed when the dump was made, so the dump couldn't see inside it and no backup of files has what is in it: load makes {src} anew with nothing on it, not even the LUKS header, so the container and its content don't come back{line}; {todo}"
        ));
    }

    /// What to do about a container that was closed, which WAY opens: opened,
    /// no backup of a system that has its own tree backed up has it either.
    fn reopen(&self, way: &str) -> String {
        match crate::covered::tree_of(&self.layout.v) {
            Some((os, tree)) => {
                format!("back it up another way (the backup of {os} is its own tree, {tree})")
            }
            None => format!("{way}, then dump and back up again, or back it up another way"),
        }
    }

    /// `closed_lv_note`'s note for SRC, a partition or whole disk load
    /// makes that holds a member of an md array that wasn't running when the
    /// dump was made (none of the dump's arrays has it).
    fn closed_md_note(&mut self, src: &str) {
        let c = self.layout.content(src);
        let name = c
            .and_then(|c| s(c, "label"))
            .map(|l| format!(" \"{l}\""))
            .unwrap_or_default();
        let uuid = c
            .and_then(|c| s(c, "uuid"))
            .map(|u| format!(" (UUID {u})"))
            .unwrap_or_default();
        let todo = self.reopen("assemble it (mdadm --assemble) and mount what it holds");
        self.notes.push(format!(
            "{src}: it is a member of an md array{name}{uuid} that wasn't running when the dump was made, so the dump couldn't see inside it and no backup of files has what is in it: load makes {src} anew with nothing on it, not even the md superblock, so the array and its content don't come back; {todo}"
        ));
    }

    /// Every thin snapshot must come back from a raw image: one whose
    /// device the dump doesn't have (inactive when it was made), or that
    /// holds what the dump didn't take raw, is a problem, with or without
    /// --repo.
    pub(crate) fn thin_problems(&mut self) {
        for vg in self
            .layout
            .arr(&["storage", "lvm", "volume_groups"])
            .to_vec()
        {
            if self.in_raw_volumes(&vg) {
                continue;
            }
            let Ok(thin) = self.thin(&vg) else { continue };
            let name = s(&vg, "name").unwrap_or_default();
            for (pool, l) in thin
                .pools
                .iter()
                .flat_map(|p| p.thins.iter().map(move |l| (&p.name, l)))
            {
                let Some(o) = &l.origin else { continue };
                let full = format!("{name}/{}", l.name);
                let dm = self.lv_dm(&name, &l.name).cloned();
                match dm {
                    None => {
                        let text = format!(
                            "thin snapshot {full} (of {o}) wasn't active when the dump was made, so the dump has no device for it and its content wasn't read; dump and back up again (bko-holt dump activates such LVs read-only itself when it runs as root; its warnings say why it didn't), or give --accept-empty {full} to have it as an empty thin LV of its own"
                        );
                        self.coded(unread_problem(text, &full, l.bytes));
                    }
                    Some(d) if d.get("raw_volume").is_none_or(Value::is_null) => {
                        let what = d
                            .at(&["content", "type"])
                            .and_then(Value::as_str)
                            .unwrap_or("something")
                            .to_string();
                        self.problems.push(format!("thin snapshot {full} (of {o}) holds {what}, which the dump didn't take as a raw volume (it was mounted or something on it was open, or the dump is older than raw volumes): bko-holt load gives a thin snapshot its content only from a raw image"));
                    }
                    Some(_) => {
                        // Its origin isn't a raw volume (it was mounted, or
                        // in use under what load makes on it: immutable-1),
                        // so the snapshot's image shares little with it.
                        let Some(od) = self
                            .lv_dm(&name, o)
                            .filter(|d| d.get("raw_volume").is_none_or(Value::is_null))
                            .and_then(|d| s(d, "name"))
                        else {
                            continue;
                        };
                        if self.volatile(&name, o) {
                            continue;
                        }
                        self.notes.push(if self.files_backed_up(&od) {
                            format!("thin snapshot {full}: its origin {name}/{o} comes back as files, not as its image, so {full}, made from it and then written from its own image, shares little with it: thin pool {name}/{pool} needs room for both in full, more than the source used for them (a full pool fails the restore stage)")
                        } else {
                            format!("thin snapshot {full}: its origin {name}/{o} isn't a raw volume, and no backup of files has what is on it: load makes that anew and empty, so {full}, made from it and then written from its own image, shares nothing with it: thin pool {name}/{pool} needs room for {full} in full, more than the source used for it (a full pool fails the restore stage)")
                        });
                    }
                }
            }
        }
    }

    /// Whether a backup source (`backup_sources`' devices) has the files of
    /// what is on device DEV: one is DEV or sits on it, or on another
    /// device of a btrfs DEV is a device of (mounted through that one).
    fn files_backed_up(&self, dev: &str) -> bool {
        let mut under = vec![dev.to_string()];
        for fs in self.layout.arr(&["storage", "btrfs"]) {
            let devs: Vec<String> = fs
                .get("devices")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
            if devs.iter().any(|d| d == dev) {
                under.extend(devs);
            }
        }
        super::unbacked::source_devices(self.layout)
            .iter()
            .any(|x| under.iter().any(|u| x == u || self.sits_on(x, u, 0)))
    }
}

impl Layout {
    /// What assemble or format would make on raw volume SRC (an LV), each
    /// in words, with why the dump took SRC raw all the same: an md array,
    /// a LUKS container opened on it, a volume group or ZFS pool load makes
    /// whose PV or member it is, a btrfs made over it with a device that
    /// isn't raw.  Its image would be written under that, which then writes
    /// into the image with its own key or layout (immutable-1).  A group or
    /// pool that lies in raw volumes alone isn't made (an imported pool is:
    /// `imported_on_raw`), nor is a plain
    /// dm-crypt (`dmcrypt_problems` refuses one with a real key, and leaves
    /// a random-key one to crypttab).
    fn made_on_raw(&self, src: &str) -> Vec<(String, RawUnder)> {
        let mut out = Vec::new();
        for md in self.arr(&["storage", "md_arrays"]) {
            let name = s(md, "name").unwrap_or_default();
            if self.slaves(&name).iter().any(|x| x == src) {
                out.push((format!("md array {name}"), RawUnder::Older));
            }
        }
        for dm in self.arr(&["storage", "dm_devices"]) {
            let name = s(dm, "name").unwrap_or_default();
            let at = |k: &str| dm.at(&["dm", k]).and_then(Value::as_str);
            if at("target") == Some("crypt")
                && at("crypt_type").is_some_and(|t| t.starts_with("LUKS"))
                && self.slaves(&name).iter().any(|x| x == src)
            {
                let open = at("dm_name").unwrap_or(&name);
                out.push((
                    format!("the LUKS container it had open as {open} ({name})"),
                    RawUnder::Older,
                ));
            }
        }
        for vg in self.arr(&["storage", "lvm", "volume_groups"]) {
            let on = vg
                .get("physical_volumes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .any(|p| s(p, "device").as_deref() == Some(src));
            if on && !self.in_raw_volumes(vg) {
                let g = s(vg, "name").unwrap_or_default();
                out.push((format!("volume group {g}"), self.vg_under(vg, &g, src)));
            }
        }
        for p in self.arr(&["storage", "zfs", "pools_from_labels"]) {
            let on = p
                .get("member_devices")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .any(|m| m.as_str() == Some(src));
            if on && !self.pool_in_raw_volumes(p) {
                out.push((
                    format!("ZFS pool {}", s(p, "name").unwrap_or_default()),
                    RawUnder::Zfs,
                ));
            }
        }
        for fs in self.arr(&["storage", "btrfs"]) {
            let devs: Vec<&str> = fs
                .get("devices")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            if devs.contains(&src) && !self.all_raw(devs.iter().copied()) {
                let mounted = fs.get("mounted").and_then(Value::as_bool) == Some(true);
                out.push((
                    format!(
                        "the btrfs {} over {}",
                        s(fs, "uuid").unwrap_or_default(),
                        devs.join(", ")
                    ),
                    if mounted {
                        RawUnder::OlderBtrfs
                    } else {
                        RawUnder::Unmounted
                    },
                ));
            }
        }
        out
    }

    /// The imported pools with raw volume SRC among their devices that lie in
    /// raw volumes alone, as `made_on_raw` gives the others: load makes an
    /// imported pool (`Builder::items`) wherever its labels are.
    fn imported_on_raw(&self, src: &str) -> Vec<(String, RawUnder)> {
        let pools = self.arr(&["storage", "zfs", "tools", "imported_pools"]);
        self.arr(&["storage", "zfs", "pools_from_labels"])
            .iter()
            .filter(|l| l.arr_at(&["member_devices"]).iter().any(|m| m.as_str() == Some(src)))
            .filter(|l| self.pool_in_raw_volumes(l) && matches!(label_pool(l, pools), LabelPool::Imported))
            // (Not a thin snapshot of a device, which has its labels.)
            .filter(|_| pools.iter().any(|p| pool_devices(self, p).0.iter().any(|d| d == src)))
            .map(|l| (format!("ZFS pool {}", s(l, "name").unwrap_or_default()), RawUnder::Zfs))
            .collect()
    }

    /// Why a dump took SRC raw though volume group VG (named G) has it as
    /// a PV: only an active LV of the group on SRC is a holder a dump
    /// sees, so only that makes it a dump from before `stacked_in_use`.
    /// Else the group's LV segments, which name its PVs, tell an LV on SRC
    /// that wasn't active from a PV no LV has extents on.
    fn vg_under(&self, vg: &Value, g: &str, src: &str) -> RawUnder {
        let held = self.arr(&["storage", "dm_devices"]).iter().any(|d| {
            d.at(&["dm", "target"]).and_then(Value::as_str) == Some("lvm")
                && d.at(&["dm", "vg"]).and_then(Value::as_str) == Some(g)
                && self
                    .slaves(&s(d, "name").unwrap_or_default())
                    .iter()
                    .any(|x| x == src)
        });
        if held {
            return RawUnder::Older;
        }
        let pvs: Vec<String> = vg
            .get("physical_volumes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|p| s(p, "device").as_deref() == Some(src))
            .filter_map(|p| s(p, "name"))
            .collect();
        // A striped segment's stripes, and a pvmove mirror's mirrors, name
        // the PVs it sits on.
        let lvs: Vec<String> = vg
            .get("logical_volumes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|l| {
                l.get("segments")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .flat_map(|seg| {
                        ["stripes", "mirrors"].into_iter().flat_map(move |k| {
                            seg.get(k).and_then(Value::as_array).into_iter().flatten()
                        })
                    })
                    .any(|x| x.as_str().is_some_and(|n| pvs.iter().any(|p| p == n)))
            })
            .filter_map(|l| s(l, "name"))
            .collect();
        if lvs.is_empty() {
            RawUnder::Unused(g.to_string())
        } else {
            RawUnder::Inactive(g.to_string(), lvs)
        }
    }

    /// Whether load makes anything on raw volume SRC (`made_on_raw`): then
    /// nothing but another dump and backup answers a missing image of it,
    /// --accept-empty included (`Builder::raw_stack_problems`).
    pub(crate) fn under_made(&self, src: &str) -> bool {
        !self.made_on_raw(src).is_empty()
    }
}

/// What makes LV FULL, raw for WHY as its thin snapshots or its origin make it
/// so, one that a pool can be on; None for any other WHY.
pub(crate) fn not_thin(full: &str, why: &str) -> Option<String> {
    if let Some(origin) = why.strip_prefix("a thin snapshot of ") {
        return Some(format!("remove {origin} and any thin snapshots of {full} (lvremove), if nothing needs them"));
    }
    (why == "the origin of thin snapshots").then(|| format!("remove the thin snapshots of {full} (lvremove), if nothing needs them"))
}

/// `dump`'s warnings for the report V of what `Builder::raw_stack_problems`
/// refuses it for of ZFS, asked of the same two lists, for a backup that has
/// the volumes' images: each with what gives a dump that load takes.  Not of
/// a pool that isn't imported, one with an imported pool's name too, which the
/// dump says already (`report::idle_pool_warnings`).  Only a snapshot of a
/// device the pool is known to have is said to be a copy to remove: any other
/// volume may be the only one with its data.  Nor of one on a disk that load
/// refuses until it is left out, which the dump says too
/// (`unbacked::without_outside`).
pub(crate) fn dump_warnings(v: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if v.arr_at(&["storage", "zfs", "pools_from_labels"]).is_empty() {
        return out;
    }
    let Ok(l) = Layout::from_json(v.clone()) else {
        return out;
    };
    let l = super::unbacked::without_outside(&l).unwrap_or(l);
    let tree = crate::covered::tree_of(v);
    let pool = |p: &Value| format!("ZFS pool {}", s(p, "name").unwrap_or_default());
    let dm = l.arr(&["storage", "dm_devices"]);
    let zfs = l.v.at(&["storage", "zfs"]).unwrap_or(&Value::Null);
    let labels = zfs.arr_at(&["pools_from_labels"]);
    let imported = zfs.arr_at(&["tools", "imported_pools"]);
    // The LV that the thin LV FULL is a snapshot of, and its device.
    let origin_of = |full: &str| {
        let d = dm.iter().find(|d| raw_lv(d).as_deref() == Some(full))?;
        let o = d.at(&["raw_volume", "why"])?.as_str()?.strip_prefix("a thin snapshot of ")?;
        Some((o.to_string(), s(dm.iter().find(|d| raw_lv(d).as_deref() == Some(o))?, "name")?))
    };
    for d in l.raw_dms() {
        let Some(full) = raw_lv(&d) else { continue };
        let name = s(&d, "name").unwrap_or_default();
        let why = d.str_at(&["raw_volume", "why"]).unwrap_or_default();
        let partly = l.made_on_raw(&name).into_iter().map(|x| (x, false));
        let whole = l.imported_on_raw(&name).into_iter().map(|x| (x, true));
        for ((what, under), whole) in partly.chain(whole) {
            if !matches!(under, RawUnder::Zfs) {
                continue;
            }
            let has = |x: &&Value| x.arr_at(&["member_devices"]).iter().any(|m| m.as_str() == Some(&name));
            let Some(label) = labels.iter().find(|x| pool(x) == what && has(x)) else {
                continue;
            };
            let raw = format!("{full}, a raw volume ({why})");
            let refuses = "so load would take the volume for a part of it: bko-holt load refuses this layout";
            // (By the labels' GUID: another imported pool may have the name.)
            let p = match label_pool(label, imported) {
                LabelPool::NotImported | LabelPool::Namesake(_) => continue,
                LabelPool::Imported => imported.iter().find(|p| matches!(label_pool(label, std::slice::from_ref(*p)), LabelPool::Imported)),
                LabelPool::Aux => {
                    out.push(format!("the labels on {raw}, are a hot spare's or a cache device's, so load would take the volume for a part of a pool: bko-holt load refuses this layout; take it out of its pool (`zpool remove`), if it is in one, and clear its labels (`zpool labelclear`); then dump and back up again"));
                    continue;
                }
            };
            let Some(p) = p else { continue };
            let what = pool(p);
            let n = s(p, "name").unwrap_or_default();
            let (devs, unknown) = pool_devices(&l, p);
            if !devs.contains(&name) {
                let origins = std::iter::successors(origin_of(&full), |(o, _)| origin_of(o));
                let copy = origins.take(dm.len()).any(|(_, d)| devs.contains(&d));
                out.push(if devs.is_empty() && unknown.is_empty() {
                    format!("the dump doesn't know the devices of {what}, but its labels are on {raw}, {refuses}; make `zpool status -P {n}` work; then dump and back up again")
                } else if copy {
                    format!("{what} isn't on {raw}, but its labels are, {refuses}; remove {full} (lvremove), if nothing needs it; then dump and back up again")
                } else {
                    format!("the dump doesn't show {what} on {raw}, but its labels are, {refuses}; see what it is (`zpool status -P {n}`) before you change it")
                });
                continue;
            }
            let fix = not_thin(&full, why).unwrap_or_else(|| format!("take {full} out of the pool (`zpool replace` or `zpool detach`)"));
            let export = format!("if the system can do without the pool, export it (`zpool export {n}`) until the backup is made, which then has it in the volume's image");
            let ways = match tree {
                _ if !whole => fix,
                None => format!("{fix}, or, {export}"),
                // (That has none of its files otherwise.)
                Some((os, tree)) => format!("{export} (the backup of {os} is its own tree, {tree}, and has none of the pool's files), or, if it can't, {fix}"),
            };
            out.push(format!("{what} is on {raw}, whose image would be written over the pool load makes there: bko-holt load refuses this layout; {ways}; then dump and back up again"));
        }
    }
    out
}

impl Builder<'_> {
    /// A raw volume that assemble or format makes something on
    /// (`made_on_raw`).  Load would make that, restore its files through
    /// it, then write the LV's image under it, and the result is neither;
    /// refused, with or without --repo, as `rawpart_problems` refuses the
    /// same for a raw partition.  Each says what to do (`RawUnder`): only a
    /// dump from before `stacked_in_use` has an md array, a LUKS container,
    /// a group with an active LV on it or a mounted btrfs on one; a group
    /// whose LVs on it were inactive needs them activating before the dump,
    /// a btrfs nothing mounted mounting; a group with no LV on it (a PV of
    /// free space) or a ZFS pool any dump has.
    ///
    /// So too where the backup has no image of the volume, --accept-empty or
    /// not: such a volume isn't left empty, and load can't tell which of
    /// what it would make there the backup has files of.  The problem is
    /// `raw_image_missing` then, without the `lv` that offers --accept-empty
    /// (`rawlist::check` leaves the volume to this), and says that the
    /// source must be dumped and backed up again.
    pub(crate) fn raw_stack_problems(&mut self) {
        for d in self.raw_dms() {
            let (Some(vg), Some(lv)) = (
                d.at(&["dm", "vg"]).and_then(Value::as_str),
                d.at(&["dm", "lv"]).and_then(Value::as_str),
            ) else {
                continue;
            };
            let name = s(&d, "name").unwrap_or_default();
            let why = d
                .at(&["raw_volume", "why"])
                .and_then(Value::as_str)
                .unwrap_or_default();
            let image = d.at(&["raw_volume", "image"]).and_then(Value::as_str);
            let image = image.unwrap_or_default();
            let listed = self.opts.raw_images.as_ref();
            let missing = listed.is_some_and(|l| !l.holds(image));
            let mut made = self.layout.made_on_raw(&name);
            // (Not where no image is written: `accepted`, whose pool is made
            // and filled as any other.)
            if !missing && !self.accepted.contains(&format!("{vg}/{lv}")) {
                made.extend(self.layout.imported_on_raw(&name));
            }
            for (what, under) in made {
                let again = match under {
                    RawUnder::Zfs => "nothing else gives its content back",
                    _ => "the source must be dumped and backed up again",
                };
                let fix = match under {
                    RawUnder::Older => "(a dump from an older bko-holt, which didn't count what was open on an LV as using it; dump again)".to_string(),
                    RawUnder::OlderBtrfs => "(a dump from an older bko-holt, which didn't count a device of a mounted btrfs as using it, nor tell a thin snapshot of one from a device of it; dump again)".to_string(),
                    RawUnder::Inactive(g, lvs) => format!("(none of volume group {g}'s LVs on it ({}) was active when the dump was made, so the dump couldn't tell that the group uses {vg}/{lv}: activate them and dump again)", lvs.join(", ")),
                    RawUnder::Unused(g) => format!("(no LV of volume group {g} has extents on it, so no dump can tell that the group uses {vg}/{lv}, and a dump again gives the same: take it out of the group (vgreduce) before the dump)"),
                    RawUnder::Unmounted => format!("(nothing mounted the btrfs when the dump was made, so the dump couldn't tell that it uses {vg}/{lv}: mount it and dump again)"),
                    RawUnder::Zfs => format!("(ZFS shows nothing on a pool's members, so a dump takes {vg}/{lv} raw even with a pool on it, and a dump of the unchanged system gives the same: the dump's warning says what to change first; an older dump has no such warning: usually, remove the thin snapshots of the LV the pool is on (lvremove), if nothing needs them, then dump and back up again)"),
                };
                if missing {
                    let text = format!(
                        "raw volume {vg}/{lv} ({why}): its raw image {image} isn't in snapshot {}, and it can't come back empty, as load makes {what} on it: {again} {fix}",
                        self.opts.snapshot
                    );
                    self.coded(
                        Problem::new(ProblemCode::RawImageMissing, text)
                            .with("path", image)
                            .with("why", "missing"),
                    );
                    continue;
                }
                self.problems.push(format!(
                    "{vg}/{lv} is a raw volume ({why}), but load makes {what} on it: its image would be written under that while it is open, and what comes back is neither {fix}"
                ));
            }
        }
    }

    /// The plan's summary of a Qubes source's volumes (storage.qubes), by
    /// qube: which LVs come back as raw images, rather than a bare line per
    /// LV.
    pub(crate) fn qubes_note(&mut self) {
        let raw = self.raw_dms();
        let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
        // (Not those --accept-empty brings back empty.)
        let empty = |d: &Value| raw_lv(d).is_some_and(|f| self.accepted.contains(&f));
        for d in raw.iter().filter(|d| !empty(d)) {
            if let Some(q) = d.at(&["raw_volume", "qube"]).and_then(Value::as_str) {
                by.entry(q.to_string()).or_default().push(
                    d.at(&["dm", "lv"])
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                );
            }
        }
        if by.is_empty() {
            return;
        }
        let parts: Vec<String> = by
            .iter()
            .map(|(q, lvs)| format!("{q} ({})", lvs.len()))
            .collect();
        self.notes.push(format!("Qubes: {} volumes of {} qubes come back as raw images, base first and each revision as its changed chunks: {}", by.values().map(Vec::len).sum::<usize>(), by.len(), parts.join(", ")));
    }
}

// ---- bko-holt raw-write ---------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Stats {
    pub bytes: u64,
    pub written: u64,
    pub same: u64,
}

/// Reads INPUT to its end, comparing each CHUNK with the same range of DEV
/// and writing only those that differ.  Past the input's end (an image
/// shorter than the device), the device is made zero where it isn't.  With
/// SIZE, the input must be exactly that long (a short stream is an archiver
/// that failed part way).
pub fn write_diff(
    input: &mut dyn Read,
    dev: &File,
    size: Option<u64>,
    chunk: usize,
) -> Result<Stats, String> {
    write_diff_sha(input, dev, size, chunk, None)
}

/// `write_diff`, the input's SHA-256 checked against SHA's when given (and
/// whose that is: the dump's, a raw partition's, crate::rawpart; or the
/// sidecar's): another is an error, after the writes, so the device is then
/// known not to be the source's.
pub fn write_diff_sha(
    input: &mut dyn Read,
    dev: &File,
    size: Option<u64>,
    chunk: usize,
    sha: Option<(&str, &str)>,
) -> Result<Stats, String> {
    let mut hasher = crate::bytes::Sha256::new();
    let chunk = chunk.max(512);
    let dev_size = {
        use std::io::{Seek, SeekFrom};
        let mut f = dev.try_clone().map_err(|e| e.to_string())?;
        f.seek(SeekFrom::End(0)).map_err(|e| e.to_string())?
    };
    if let Some(n) = size {
        if n > dev_size {
            return Err(format!(
                "the image is {n} bytes, more than the device's {dev_size}"
            ));
        }
    }
    let mut st = Stats::default();
    let (mut img, mut cur) = (vec![0u8; chunk], vec![0u8; chunk]);
    let mut at = 0u64;
    loop {
        // A full chunk, unless the input ends.
        let mut n = 0;
        while n < chunk {
            match input.read(&mut img[n..]) {
                Ok(0) => break,
                Ok(k) => n += k,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(format!("reading the image: {e}")),
            }
        }
        if n == 0 {
            break;
        }
        if at + n as u64 > dev_size {
            return Err(format!(
                "the image is longer than the device ({dev_size} bytes)"
            ));
        }
        hasher.update(&img[..n]);
        same_or_write(dev, at, &img[..n], &mut cur[..n], &mut st)?;
        at += n as u64;
        if n < chunk {
            break;
        }
    }
    st.bytes = at;
    if let Some(want) = size {
        if at != want {
            return Err(format!(
                "the image ended after {at} bytes, not {want}: the archiver's dump stopped short"
            ));
        }
    }
    // The rest of the device reads zeros, as the source's did past its image.
    let zero = vec![0u8; chunk];
    while at < dev_size {
        let n = chunk.min((dev_size - at) as usize);
        same_or_write(dev, at, &zero[..n], &mut cur[..n], &mut st)?;
        at += n as u64;
    }
    dev.sync_all().map_err(|e| format!("sync: {e}"))?;
    if let Some((want, whose)) = sha {
        let got = hasher.hex();
        if !got.eq_ignore_ascii_case(want) {
            return Err(format!(
                "the image's SHA-256 is {got}, not {whose} {want}: the device now holds an image that isn't {whose}"
            ));
        }
    }
    Ok(st)
}

fn same_or_write(
    dev: &File,
    at: u64,
    want: &[u8],
    cur: &mut [u8],
    st: &mut Stats,
) -> Result<(), String> {
    dev.read_exact_at(cur, at)
        .map_err(|e| format!("reading the device at {at}: {e}"))?;
    if cur == want {
        st.same += 1;
    } else {
        dev.write_all_at(want, at)
            .map_err(|e| format!("writing the device at {at}: {e}"))?;
        st.written += 1;
    }
    Ok(())
}

/// The SHA-256 in FILE, an image's sidecar: the first word of its first
/// line, as sha256sum prints it (which puts a backslash before it when it
/// had to escape the file's name).
fn sidecar_sha(file: &str) -> Result<String, String> {
    let mut body = Vec::new();
    File::open(file)
        .and_then(|f| f.take(64 << 10).read_to_end(&mut body))
        .map_err(|e| format!("{file}: {e}"))?;
    let body = String::from_utf8_lossy(&body);
    let line = body.lines().next().unwrap_or_default();
    let word = line.split_whitespace().next().unwrap_or_default();
    let word = word.strip_prefix('\\').unwrap_or(word);
    if crate::rawpart::is_sha256(word) {
        Ok(word.to_string())
    } else {
        Err(format!(
            "{file} (the image's .sha256 in the backup) doesn't start with a SHA-256 (64 hex digits)"
        ))
    }
}

/// `bko-holt raw-write [--size BYTES] [--sha256 HEX | --sha256-file FILE]
/// [--chunk BYTES] DEV`: the image on standard input written to DEV, only
/// where it differs (load's restore stage runs it; docs/design/qubes.md).
pub fn main(args: &[String]) -> u8 {
    let usage = "usage: bko-holt raw-write [--size BYTES] [--sha256 HEX | --sha256-file FILE] [--chunk BYTES] DEV < IMAGE";
    let (mut size, mut chunk, mut dev) = (None, 64usize << 10, None);
    let mut sha: Option<(String, &str)> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--size" => match it.next().and_then(|v| v.parse::<u64>().ok()) {
                Some(n) => size = Some(n),
                None => {
                    eprintln!("{usage}");
                    return 2;
                }
            },
            "--sha256" if sha.is_none() => match it
                .next()
                .filter(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                Some(h) => sha = Some((h.clone(), "the dump's")),
                None => {
                    eprintln!("{usage}");
                    return 2;
                }
            },
            // Before DEV is opened: no sidecar that can't be read leads to
            // an unchecked write.
            "--sha256-file" if sha.is_none() => match it.next().map(|f| sidecar_sha(f)) {
                Some(Ok(h)) => sha = Some((h, "its .sha256 file's")),
                Some(Err(e)) => {
                    eprintln!("bko-holt raw-write: {e}");
                    return 1;
                }
                None => {
                    eprintln!("{usage}");
                    return 2;
                }
            },
            "--chunk" => match it
                .next()
                .and_then(|v| v.parse::<usize>().ok())
                .filter(|&n| n >= 512)
            {
                Some(n) => chunk = n,
                None => {
                    eprintln!("{usage}");
                    return 2;
                }
            },
            d if dev.is_none() && !d.starts_with('-') => dev = Some(d.to_string()),
            _ => {
                eprintln!("{usage}");
                return 2;
            }
        }
    }
    let Some(dev) = dev else {
        eprintln!("{usage}");
        return 2;
    };
    let f = match std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&dev)
    {
        Ok(f) => f,
        Err(e) => {
            eprintln!("bko-holt raw-write: {dev}: {e}");
            return 1;
        }
    };
    match write_diff_sha(
        &mut std::io::stdin().lock(),
        &f,
        size,
        chunk,
        sha.as_ref().map(|(h, whose)| (h.as_str(), *whose)),
    ) {
        Ok(st) => {
            eprintln!(
                "bko-holt raw-write: {dev}: {} bytes; {} chunks written, {} already as the image",
                st.bytes, st.written, st.same
            );
            0
        }
        Err(e) => {
            eprintln!("bko-holt raw-write: {dev}: {e}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(bytes: &[u8]) -> (std::path::PathBuf, File) {
        let p = std::env::temp_dir().join(format!(
            "bko-raw-write-{}-{}",
            std::process::id(),
            rand_suffix()
        ));
        std::fs::write(&p, bytes).unwrap();
        let f = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&p)
            .unwrap();
        (p, f)
    }

    fn rand_suffix() -> u64 {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        N.fetch_add(1, Ordering::SeqCst)
    }

    /// Only the chunks that differ are written; a base image's zero chunks
    /// on a zeroed device are left alone; the device ends as the image.
    #[test]
    fn writes_only_what_differs() {
        let (p, f) = dev(&[0u8; 4096]);
        let mut img = vec![0u8; 4096];
        img[1024..1030].copy_from_slice(b"qubes!");
        let st = write_diff(&mut &img[..], &f, Some(4096), 512).unwrap();
        assert_eq!(
            st,
            Stats {
                bytes: 4096,
                written: 1,
                same: 7
            }
        );
        assert_eq!(std::fs::read(&p).unwrap(), img);
        // A snapshot of it: one more chunk differs, and one goes back to zero.
        let mut snap = img.clone();
        snap[3000] = 7;
        snap[1024..1030].fill(0);
        let st = write_diff(&mut &snap[..], &f, Some(4096), 512).unwrap();
        assert_eq!((st.written, st.same), (2, 6));
        assert_eq!(std::fs::read(&p).unwrap(), snap);
        std::fs::remove_file(p).unwrap();
    }

    /// A short image: the rest of the device is zeroed; with --size, a
    /// stream that stops short is an error.
    #[test]
    fn short_and_long_images() {
        let (p, f) = dev(&[9u8; 2048]);
        let st = write_diff(&mut &[1u8; 1000][..], &f, None, 512).unwrap();
        assert_eq!(st.bytes, 1000);
        let got = std::fs::read(&p).unwrap();
        assert!(got[..1000].iter().all(|&b| b == 1) && got[1000..].iter().all(|&b| b == 0));
        assert!(
            write_diff(&mut &[1u8; 1000][..], &f, Some(2048), 512)
                .unwrap_err()
                .contains("stopped short")
        );
        assert!(
            write_diff(&mut &[1u8; 4096][..], &f, None, 512)
                .unwrap_err()
                .contains("longer than the device")
        );
        assert!(
            write_diff(&mut &[1u8; 10][..], &f, Some(4096), 512)
                .unwrap_err()
                .contains("more than the device")
        );
        std::fs::remove_file(p).unwrap();
    }

    /// --sha256: the image's own is fine, another is an error (after the
    /// writes); the script passes it.
    #[test]
    fn sha256_checked() {
        let (p, f) = dev(&[0u8; 4096]);
        let img = vec![5u8; 4096];
        let good = crate::bytes::sha256_hex(&img);
        assert!(
            write_diff_sha(
                &mut &img[..],
                &f,
                Some(4096),
                512,
                Some((&good, "the dump's"))
            )
            .is_ok()
        );
        let bad = "0".repeat(64);
        assert!(
            write_diff_sha(
                &mut &img[..],
                &f,
                Some(4096),
                512,
                Some((&bad, "the dump's"))
            )
            .unwrap_err()
            .contains("not the dump's")
        );
        // An empty slot: no image, the device made zero.
        let st = write_diff(&mut std::io::empty(), &f, Some(0), 512).unwrap();
        assert_eq!(st.written, 8);
        assert!(std::fs::read(&p).unwrap().iter().all(|&b| b == 0));
        std::fs::remove_file(p).unwrap();
        let sc = raw_write_script(
            &["d".into()],
            "/b",
            "/dev/vda3",
            4096,
            1 << 20,
            "/x.img",
            &ImageSha::Dump(good.clone()),
        );
        assert!(
            sc.contains(&format!(
                "raw-write --size 4096 --sha256 {good} --chunk 1048576 /dev/vda3"
            )),
            "{sc}"
        );
    }

    /// The sidecar's SHA-256: what sha256sum prints (a backslash first for
    /// a name it escaped), and loud about anything else; raw-write checks
    /// the image by it, and writes nothing when it can't be read.
    #[test]
    fn sidecar_checked() {
        let img = vec![6u8; 4096];
        let good = crate::bytes::sha256_hex(&img);
        let (side, _) = dev(b"");
        let side = side.to_str().unwrap().to_string();
        for (body, ok) in [
            (format!("{good}  lv.img\n"), true),
            (format!("{good}\n"), true),
            (good.to_ascii_uppercase(), true),
            (format!("\\{good}  a\\nb\n"), true),
            (format!("\n{good}\n"), false),
            (good[..63].to_string(), false),
            (format!("{good}0"), false),
            (String::new(), false),
        ] {
            std::fs::write(&side, &body).unwrap();
            let got = sidecar_sha(&side);
            assert_eq!(got.is_ok(), ok, "{body:?}: {got:?}");
            if let Ok(h) = got {
                assert!(h.eq_ignore_ascii_case(&good), "{body:?}");
            }
        }
        let (p, f) = dev(&[0u8; 4096]);
        let bad = "1".repeat(64);
        let e = write_diff_sha(
            &mut &img[..],
            &f,
            Some(4096),
            512,
            Some((&bad, "its .sha256 file's")),
        )
        .unwrap_err();
        assert!(e.contains("not its .sha256 file's 1111"), "{e}");
        // Before the device is opened, let alone written: exit 1 (standard
        // input is never read).
        std::fs::write(&side, "no hash").unwrap();
        std::fs::write(&p, [0u8; 4096]).unwrap();
        let a = |x: &[&str]| main(&x.iter().map(ToString::to_string).collect::<Vec<_>>());
        let at = p.to_str().unwrap();
        assert_eq!(a(&["--sha256-file", &side, at]), 1);
        assert_eq!(a(&["--sha256-file", "/nonexistent/x", at]), 1);
        assert_eq!(a(&["--sha256-file"]), 2);
        assert_eq!(
            a(&["--sha256", &good, "--sha256-file", &side, at]),
            2,
            "one or the other"
        );
        assert!(std::fs::read(&p).unwrap().iter().all(|&b| b == 0));
        std::fs::remove_file(&p).unwrap();
        std::fs::remove_file(&side).unwrap();
        // The script: the sidecar's dump first, its failure the stage's.
        let sc = raw_write_script(
            &["d".into(), "IMG".into()],
            "/b",
            "/dev/x",
            4096,
            512,
            "/r/x.img",
            &ImageSha::Sidecar(
                vec!["d".into(), "latest:/r/it's.sha256".into()],
                "/r/it's.sha256".into(),
            ),
        );
        assert!(
            sc.contains(&format!(
                "raw-write --size 4096 --sha256-file {RUN_DIR}/raw.sha256 --chunk 512 /dev/x"
            )),
            "{sc}"
        );
        let (a, b) = (
            sc.find("raw.sha256 ||").unwrap(),
            sc.find("{ d IMG;").unwrap(),
        );
        assert!(a < b, "{sc}");
        let ok = std::process::Command::new("sh")
            .args(["-n", "-c", &sc])
            .status()
            .unwrap();
        assert!(ok.success(), "sh -n: {sc}");
    }

    #[test]
    fn dump_commands() {
        let pre = vec!["rustic-bko".to_string(), "--repository".into(), "/r".into()];
        assert_eq!(
            dump_argv(&pre, "rustic-bko", "latest", "/.bko-holt/raw/vg/lv.img")
                .last()
                .unwrap(),
            "latest:/.bko-holt/raw/vg/lv.img"
        );
        assert_eq!(
            dump_argv(
                &pre,
                "rustic-bko",
                "1a2b:/mnt/src",
                "/.bko-holt/raw/vg/lv.img"
            )
            .last()
            .unwrap(),
            "1a2b:/mnt/src/.bko-holt/raw/vg/lv.img"
        );
        assert_eq!(snapshot_path("1a2b:/", "/x"), "1a2b:/x");
        let r = dump_argv(&pre, "/usr/bin/restic-bko", "latest", "/x.img");
        assert_eq!(&r[3..], ["dump", "latest", "/x.img"]);
        assert_eq!(
            mapper_name("qubes_dom0", "vm-work-private"),
            "qubes_dom0-vm--work--private"
        );
    }

    /// `RustAudit1` H7-02: the raw-write script quotes the layout's image in
    /// its failure message too.  A plain image's script is as before; a
    /// hostile one's parses (`sh -n`), and its message runs nothing and
    /// prints the image as it is.
    #[test]
    fn raw_write_script_quotes_the_image() {
        let pre = vec!["rustic-bko".to_string(), "--repository".into(), "/r".into()];
        let script = |image: &str| {
            raw_write_script(
                &dump_argv(&pre, "rustic-bko", "latest", image),
                "/usr/bin/bko-holt",
                "/dev/mapper/vg-lv",
                1 << 20,
                65536,
                image,
                &ImageSha::None,
            )
        };
        let plain = "/.bko-holt/raw/vg/lv.img";
        assert_eq!(
            script(plain),
            format!(
                "rm -f {RUN_DIR}/raw-dump.status; udevadm settle; {{ rustic-bko --repository /r dump latest:{plain}; echo $? > {RUN_DIR}/raw-dump.status; }} | /usr/bin/bko-holt raw-write --size 1048576 --chunk 65536 /dev/mapper/vg-lv; w=$?; [ \"$(cat {RUN_DIR}/raw-dump.status 2>/dev/null)\" = 0 ] || {{ echo \"the archiver's dump of {plain} failed\" >&2; exit 1; }}; exit $w"
            )
        );
        let mark = std::env::temp_dir().join(format!("bko-h7-02-{}", std::process::id()));
        let m = mark.display();
        for image in [
            format!("/.bko-holt/raw/vg/$(touch {m}).img"),
            format!("/.bko-holt/raw/vg/`touch {m}`.img"),
            format!("/.bko-holt/raw/vg/a\"; touch {m}; echo \".img"),
            format!("/.bko-holt/raw/vg/it's $HOME \\ ${{x}} !.img"),
            String::new(),
        ] {
            let sc = script(&image);
            let ok = std::process::Command::new("sh")
                .args(["-n", "-c", &sc])
                .status()
                .unwrap();
            assert!(ok.success(), "sh -n: {sc}");
            // The message alone, run: it prints the image and runs nothing.
            let (from, to) = (
                sc.find("echo \"the archiver's").unwrap(),
                sc.find(" >&2; exit 1;").unwrap(),
            );
            let out = std::process::Command::new("sh")
                .args(["-c", &sc[from..to]])
                .output()
                .unwrap();
            assert_eq!(
                String::from_utf8(out.stdout).unwrap(),
                format!("the archiver's dump of {image} failed\n"),
                "{sc}"
            );
            assert!(!mark.exists(), "{sc}");
        }
    }
}
