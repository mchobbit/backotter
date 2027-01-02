//! A `BackOtter` stick's own files, kept over `stick write` (image.rs): found on
//! the config partition (`own`), saved on this computer's disk before the stick
//! is erased (`save`), and put on the new image's config partition (`put_back`).
//!
//! The stick isn't trusted: its FAT is read by bko-holt's reader, and a name on
//! it becomes a path here only when it is a plain one.
//!
//! The saved copy, `/var/lib/backotter/stick-saved/`:
//!
//! ```text
//! about.json     the stick in words, when, and its stick_id
//! files/...      the files, by their paths
//! erased         empty; there once erasing may have begun
//! ```
//!
//! A later run goes by the `stick_id` in it (image.rs, `goes_on`): `put_back`
//! writes `stick.json` last, so a stick that has that ID has all its files.

use super::find::{self, Disk, Stick};
use super::write::{gone, put, sync_dir};
use super::{DIR, MACHINES, Media, SMALL_MAX, STICK_JSON, failed, refused};
use crate::exit::{Exit, Stop};
use crate::state;
use bko_holt::bytes::ByteSource as _;
use bko_holt::fatfs::{Entry, Volume, boot_ids};
use bko_holt::json::Obj;
use bko_holt::stick::Marker;
use bko_holt::sys::Sys;
use std::collections::BTreeSet;
use std::fs;
use std::io::Write as _;
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};

/// The saved copy's folder, in the state's.
pub const SAVED: &str = "stick-saved";
/// The most that is saved, in bytes: what surely fits beside a new image's own
/// files in its 256 MiB.
const MOST: u64 = 192 << 20;
/// More names than this, or a longer path, and the folders are damaged (one in
/// itself, say).
const NAMES_MAX: usize = 20_000;
const PATH_LEN_MAX: usize = 1024;

const ABOUT: &str = "about.json";
const FORMAT: &str = "bko-backup-stick-saved";
const FILES: &str = "files";
const ERASED: &str = "erased";
/// The config partition's label, whatever the platform.
const LABEL: &str = "BACKOTTER";

// DECISION(stick-write-keeps): from a Linux stick, everything in backotter/ is kept but what is
// here; what else is on the stick is lost, and named. Alternative: keep all its files; keep other
// platforms' too. Default, not asked.
/// What isn't saved, and whether it is a folder: `stick.json` names the old
/// image (its `stick_id` is kept), the next is a cut-off write's rest, `bin/`
/// comes with the image, and `stick-backup/` is about a partition 4 that isn't
/// there.
const NOT_SAVED: [(&str, bool); 4] = [
    (STICK_JSON, false),
    (super::write::STICK_NEW, false),
    ("backotter/bin", true),
    ("backotter/stick-backup", true),
];

/// A `BackOtter` stick's own files, as the FAT reader lists them.
#[derive(Debug)]
pub struct Own {
    /// The config partition.
    pub dev: String,
    /// Paths below the partition's root, and sizes: what is saved.
    pub files: Vec<(String, u64)>,
    pub machines: usize,
    /// What else is at the root, which is lost.  Not the image's own
    /// `README.txt`.
    pub others: Vec<String>,
    pub stick_id: Option<String>,
    /// `stick.json` is the image's own and has no `stick_id` yet: nothing wrote
    /// to this stick, or a put-back was cut.  A damaged one isn't fresh.
    pub fresh: bool,
}

/// D's own files, when it is a Linux stick (MARKER) with a `backotter` folder;
/// else None.
///
/// # Errors
///
/// Refused (3): they are there and can't be kept.
pub fn own(sys: &Sys, d: &Disk, marker: Option<&Marker>) -> Result<Option<Own>, Stop> {
    let marker = marker.filter(|m| is_linux(m));
    let mut found = None;
    if other_config(sys, &d.name) {
        return Err(not_ours(d, &d.name));
    }
    for part in &d.parts {
        match marker.filter(|m| m.number == part.number) {
            Some(marker) => found = files_of(sys, d, &part.name, marker)?,
            None if other_config(sys, &part.name) => return Err(not_ours(d, &part.name)),
            None => {}
        }
    }
    Ok(found)
}

/// Whether M is a Linux image's.
pub fn is_linux(m: &Marker) -> bool {
    m.platform.as_deref().is_none_or(|p| p == "linux")
}

fn not_ours(d: &Disk, name: &str) -> Stop {
    refused(
        "other_backotter",
        format!(
            "{} has BackOtter settings (/dev/{name}), but isn't a Linux rescue stick that can be read here, so they can't be kept. Copy what you need. Then clear it yourself: wipefs -a /dev/{name}",
            d.words()
        ),
    )
}

/// Whether the device NAME is a FAT labelled `BACKOTTER` that has a folder
/// `backotter`, or can't be read.
fn other_config(sys: &Sys, name: &str) -> bool {
    let Some(src) = sys.open_dev(&format!("/dev/{name}")) else {
        return false;
    };
    let ours = |label: Option<String>| label.is_some_and(|l| l.eq_ignore_ascii_case(LABEL));
    match Volume::open(&src) {
        Ok(vol) => {
            let there = match vol.find(DIR) {
                Ok(found) => found.is_some_and(|e| e.dir),
                Err(_) => true,
            };
            there && (ours(vol.boot_label.clone()) || ours(vol.dir_label()))
        }
        // (`wipefs` takes the FAT's signatures away, and leaves the label.)
        Err(_) => src.read_exact_at(0, 512).is_some_and(|b| {
            let fat = matches!(b[0], 0xeb | 0xe9) && b[510..] == [0x55, 0xaa];
            fat && ours(boot_ids(&b).1)
        }),
    }
}

/// The own files on the config partition NAME of D, whose marker is MARKER;
/// None: no `backotter` folder.
fn files_of(sys: &Sys, d: &Disk, name: &str, marker: &Marker) -> Result<Option<Own>, Stop> {
    let dev = format!("/dev/{name}");
    let unreadable = |why: String| {
        refused(
            "config_unreadable",
            format!(
                "{} is a BackOtter stick, but its settings ({dev}) can't be read: {why}. Try bko-backup stick repair. If you need nothing on it, clear it yourself: wipefs -a {dev} /dev/{}",
                d.words(),
                d.name
            ),
        )
    };
    let src = sys
        .open_dev(&dev)
        .ok_or_else(|| unreadable("it can't be opened".into()))?;
    let vol = Volume::open(&src).map_err(unreadable)?;
    let Some((files, others)) = listed(&vol).map_err(|no| unreadable(no.why()))? else {
        return Ok(None);
    };
    not_too_big(&d.words(), &files)?;
    let id = find::read_config(sys, &dev, marker);
    Ok(Some(Own {
        machines: machines(files.iter().map(|(path, _)| path.as_str())),
        files,
        others,
        fresh: id == Ok(None),
        stick_id: id.unwrap_or_else(|_| find::any_stick_id(sys, &dev)),
        dev,
    }))
}

/// What is saved: paths below the partition's root, and sizes.
pub(super) type Files = Vec<(String, u64)>;

/// Why the files of a config partition can't be saved, in words.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum NotListed {
    /// It can't be read.
    Unreadable(String),
    /// It can be read, and something on it can't be kept as it is.
    NotKept(String),
}

impl NotListed {
    pub(super) fn why(self) -> String {
        match self {
            NotListed::Unreadable(why) | NotListed::NotKept(why) => why,
        }
    }
}

impl From<String> for NotListed {
    fn from(why: String) -> Self {
        NotListed::Unreadable(why)
    }
}

/// What of the config partition VOL is saved, and the names at its root that
/// are lost; None: it has no `backotter` folder.
///
/// # Errors
///
/// It can't be read, or a name on it can't be kept.
pub(super) fn listed(vol: &Volume<'_>) -> Result<Option<(Files, Vec<String>)>, NotListed> {
    let root = vol.read_dir(None)?;
    let is_dir = |e: &Entry| e.dir && e.name.eq_ignore_ascii_case(DIR);
    let Some(dir) = root.iter().find(|e| is_dir(e)) else {
        return Ok(None);
    };
    let others = root
        .iter()
        .filter(|e| !is_dir(e) && !e.name.eq_ignore_ascii_case("README.txt"))
        .map(|e| e.name.clone())
        .collect();
    Ok(Some((files_below(vol, dir)?, others)))
}

/// Refuses FILES of the stick WORDS when they are more than is kept.
pub(super) fn not_too_big(words: &str, files: &Files) -> Result<(), Stop> {
    let bytes: u64 = files.iter().map(|(_, size)| size).sum();
    if bytes > MOST {
        return Err(refused(
            "config_too_big",
            format!(
                "{words}: its settings partition holds {} MB of files, and {} MB can be kept. Move old folders in backotter/realworld or backotter/reports away first",
                bytes.div_ceil(1 << 20),
                MOST >> 20
            ),
        ));
    }
    Ok(())
}

/// The files below VOL's folder DIR (`backotter`) that are saved: their paths
/// and sizes.
fn files_below(vol: &Volume<'_>, dir: &Entry) -> Result<Files, NotListed> {
    let not_kept = |why: String| Err(NotListed::NotKept(why));
    let mut files = Vec::new();
    let mut seen = BTreeSet::new();
    let mut to_look_in = vec![(DIR.to_string(), dir.clone())];
    while let Some((at, dir)) = to_look_in.pop() {
        for e in vol.read_dir(Some(&dir))? {
            if !can_be_kept(&e.name) {
                return not_kept(format!(
                    "the name {:?} in {at} can't be kept (only plain letters, digits and signs can)",
                    e.name
                ));
            }
            let path = format!("{at}/{}", e.name);
            if seen.len() == NAMES_MAX || path.len() > PATH_LEN_MAX {
                let why = "its folders are damaged, or hold too much";
                return Err(NotListed::Unreadable(why.into()));
            }
            if !seen.insert(path.to_ascii_lowercase()) {
                return not_kept(format!("{path} is there twice"));
            }
            let named = |(p, _): &&(&str, bool)| path.eq_ignore_ascii_case(p);
            match NOT_SAVED.iter().find(named) {
                Some(&(_, folder)) if folder == e.dir => {}
                Some(_) => {
                    return not_kept(format!("{path} is a file for a folder, or the reverse"));
                }
                None if e.dir => to_look_in.push((path, e)),
                None => files.push((path, e.size.into())),
            }
        }
    }
    files.sort();
    Ok(files)
}

/// Whether NAME, from the stick, can be a file's name here and on the new
/// stick: printable ASCII, and nothing that a path or Linux's vfat makes
/// something else of.
fn can_be_kept(name: &str) -> bool {
    !name.is_empty()
        && !name.ends_with(['.', ' '])
        && name
            .chars()
            .all(|c| (c == ' ' || c.is_ascii_graphic()) && !r#"/\:*?"<>|"#.contains(c))
}

/// How many machines have a file among PATHS.
pub(super) fn machines<'a>(paths: impl Iterator<Item = &'a str>) -> usize {
    let folder = |path: &'a str| {
        let (top, rest) = path.split_at_checked(MACHINES.len())?;
        let (machine, _) = rest.strip_prefix('/')?.split_once('/')?;
        top.eq_ignore_ascii_case(MACHINES).then_some(machine)
    };
    paths.filter_map(folder).collect::<BTreeSet<_>>().len()
}

/// A saved copy whose stick may have been erased.
#[derive(Debug)]
pub struct Saved {
    pub dir: PathBuf,
    /// The stick in words.  For people only: cheap sticks share serials.
    pub disk: String,
    pub time: String,
    pub stick_id: String,
}

impl Saved {
    /// How many machines it has files of.
    pub fn machines(&self) -> usize {
        let files = paths_below(&self.dir.join(FILES)).unwrap_or_default();
        machines(files.iter().filter_map(|p| p.to_str()))
    }
}

/// The saved copy in the state folder STATE, if its stick may have been erased.
/// One whose stick wasn't is removed: that stick has its files.
///
/// # Errors
///
/// It can't be read (2) or removed (1).
pub fn saved(state: &Path) -> Result<Option<Saved>, Stop> {
    // DECISION(stick-write-saved): there is one saved copy, root's, until it is back on a stick, and
    // that may be another stick. Alternative: one for each stick. Default, not asked.
    let dir = state.join(SAVED);
    let cant = |e: std::io::Error| failed("state", format!("{}: {e}", dir.display()));
    match fs::symlink_metadata(dir.join(ERASED)) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            remove(&dir).map_err(cant)?;
            return Ok(None);
        }
        // (It may be there: this may be the only copy of the files.)
        Err(e) => return Err(cant(e)),
    }
    let bad = |why: String| {
        let text = format!(
            "{why}. The files of a stick that was erased are saved in {}: move that folder away, then run this again",
            dir.display()
        );
        Stop::new(Exit::Usage, "bad_state", text)
    };
    let text = state::read_own(&dir, ABOUT, SMALL_MAX)
        .map_err(bad)?
        .unwrap_or_default();
    let about = bko_holt::json::parse(&text).ok();
    about
        .filter(|v| v.get_str("format") == Some(FORMAT) && v.get_u64("schema") == Some(1))
        .and_then(|v| {
            let member = |key| v.get_str(key).map(str::to_string);
            Some(Saved {
                dir: dir.clone(),
                disk: member("disk")?,
                time: member("time")?,
                stick_id: member("stick_id")?,
            })
        })
        .map(Some)
        .ok_or_else(|| bad(format!("{} can't be used", dir.join(ABOUT).display())))
}

/// OWN's files saved in the state folder STATE, in place of a copy there.
/// DISK: the stick in words.
///
/// # Errors
///
/// Why they couldn't be.
pub fn save(
    m: &mut dyn Media,
    own: &Own,
    state: &Path,
    disk: &str,
    time: &str,
) -> Result<Saved, String> {
    // DECISION(stick-write-same-id): the stick keeps its stick_id, or gets one with its files.
    // Alternative: always a new one. Default, not asked.
    let stick_id = match &own.stick_id {
        Some(id) => id.clone(),
        None => m.new_uuid()?,
    };
    state::ensure_dir(state)?;
    let saved = Saved {
        dir: state.join(SAVED),
        disk: disk.into(),
        time: time.into(),
        stick_id,
    };
    let part = state.join(format!("{SAVED}.part"));
    remove(&part).map_err(|e| format!("{}: {e}", part.display()))?;
    fill(m.sys(), own, &part, &saved)
        .and_then(|()| {
            remove(&saved.dir)
                .and_then(|()| fs::rename(&part, &saved.dir))
                .and_then(|()| sync_dir(state))
                .map_err(|e| e.to_string())
        })
        .inspect_err(|_| {
            // No room, say: nothing of it is left behind.
            let _ = remove(&part);
        })?;
    Ok(saved)
}

/// The folder PART made to hold what SAVED says and OWN's files, all synced.
fn fill(sys: &Sys, own: &Own, part: &Path, saved: &Saved) -> Result<(), String> {
    let at = |p: &Path| {
        let p = p.display().to_string();
        move |e: std::io::Error| format!("{p}: {e}")
    };
    let src = sys
        .open_dev(&own.dev)
        .ok_or_else(|| format!("{} can't be opened", own.dev))?;
    new_folder(part).map_err(at(part))?;
    copy_out(&Volume::open(&src)?, &own.files, &part.join(FILES))?;
    let about = Obj::new()
        .set("format", FORMAT)
        .set("schema", 1u64)
        .set("disk", saved.disk.as_str())
        .set("time", saved.time.as_str())
        .set("stick_id", saved.stick_id.as_str())
        .build();
    let to = part.join(ABOUT);
    new_file(&to, about.pretty().as_bytes()).map_err(at(&to))?;
    sync_dir(part).map_err(at(part))
}

/// VOL's FILES copied into the new folder TO, all synced.
///
/// # Errors
///
/// Why they couldn't be.
pub(super) fn copy_out(vol: &Volume<'_>, files: &Files, to: &Path) -> Result<(), String> {
    let names = files.iter().map(|(path, _)| Path::new(path));
    put_in(to, names, &|path| {
        let path = path.to_str().ok_or("a name isn't text")?;
        let entry = vol.find(path)?.ok_or_else(|| format!("{path} is gone"))?;
        vol.read_file(&entry, MOST)
    })
}

/// The files NAMES, which READ gives, put in the new folder TO.
pub(super) fn put_in<'a>(
    to: &Path,
    names: impl Iterator<Item = &'a Path>,
    read: &dyn Fn(&Path) -> Result<Vec<u8>, String>,
) -> Result<(), String> {
    let at = |p: &Path| {
        let p = p.display().to_string();
        move |e: std::io::Error| format!("{p}: {e}")
    };
    new_folder(to).map_err(at(to))?;
    let mut folders = BTreeSet::from([to.to_path_buf()]);
    for path in names {
        let bytes = read(path)?;
        let file = to.join(path);
        let above = file.ancestors().skip(1);
        folders.extend(above.take_while(|p| *p != to).map(Path::to_path_buf));
        new_folder(file.parent().unwrap_or(to)).map_err(at(&file))?;
        new_file(&file, &bytes).map_err(at(&file))?;
    }
    for folder in &folders {
        sync_dir(folder).map_err(at(folder))?;
    }
    Ok(())
}

/// The folder P and those above it that aren't there, for root alone.
pub(super) fn new_folder(p: &Path) -> std::io::Result<()> {
    let mut make = fs::DirBuilder::new();
    make.recursive(true).mode(0o700).create(p)
}

/// The new file P, for root alone (it may be a private key), holding B, synced.
pub(super) fn new_file(p: &Path, b: &[u8]) -> std::io::Result<()> {
    let mut make = fs::File::options();
    let mut f = make.write(true).create_new(true).mode(0o600).open(p)?;
    f.write_all(b)?;
    f.sync_all()
}

/// The saved copy DIR removed, if it is there.  `erased` goes first: what a cut
/// leaves without it counts as no copy.
fn remove(dir: &Path) -> std::io::Result<()> {
    remove_marked(dir, ERASED)
}

/// The folder DIR removed, if it is there; its file MARK, which makes it
/// count, first.
pub(super) fn remove_marked(dir: &Path, mark: &str) -> std::io::Result<()> {
    if fs::symlink_metadata(dir).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        return Ok(());
    }
    gone(&dir.join(mark))?;
    sync_dir(dir)?;
    fs::remove_dir_all(dir)?;
    dir.parent().map_or(Ok(()), sync_dir)
}

/// Notes in S that its stick may be erased from now on: right before the first
/// byte is.
///
/// # Errors
///
/// It couldn't be noted.
pub fn erasing(s: &Saved) -> Result<(), String> {
    let p = s.dir.join(ERASED);
    put(&p, b"")
        .and_then(|()| sync_dir(&s.dir))
        .map_err(|e| format!("{}: {e}", p.display()))
}

/// S's files put on STICK's config partition, over the image's own, and
/// compared; then its `stick.json` with S's `stick_id`.
///
/// # Errors
///
/// They aren't all back.
pub fn put_back(m: &mut dyn Media, stick: &Stick, s: &Saved) -> Result<(), String> {
    let from = s.dir.join(FILES);
    let read = |p: &Path| fs::read(from.join(p)).map_err(|e| format!("{}: {e}", p.display()));
    let files = paths_below(&from).map_err(|e| format!("{}: {e}", from.display()))?;
    mounted(m, stick, true, |_, at| {
        for p in &files {
            let (to, bytes) = (at.join(p), read(p)?);
            let folder = to.parent().unwrap_or(at);
            fs::create_dir_all(folder)
                .and_then(|()| put(&to, &bytes))
                .and_then(|()| sync_dir(folder))
                .map_err(|e| format!("{}: {e}", p.display()))?;
        }
        Ok(())
    })?;
    // Mounted again, it shows what the stick holds, not what was cached.
    mounted(m, stick, false, |_, at| {
        for p in &files {
            let there = fs::read(at.join(p)).map_err(|e| format!("{}: {e}", p.display()))?;
            if there != read(p)? {
                return Err(format!("{} came back as other bytes", p.display()));
            }
        }
        Ok(())
    })?;
    mounted(m, stick, true, |m, at| {
        let new = super::cmd::stick_json(stick, Some(&s.stick_id));
        super::write::put_stick_json(m, at, &new).map_err(|e| format!("{STICK_JSON}: {e}"))
    })?;
    match find::read_config(m.sys(), &stick.config_dev, &stick.marker) {
        Ok(id) if id.as_deref() == Some(&s.stick_id) => Ok(()),
        Ok(_) => Err(format!("{STICK_JSON} came back with another stick_id")),
        Err(bad) => Err(format!("{} {}", stick.config_dev, bad.text)),
    }
}

/// ACT with STICK's config partition mounted (RW: to write it), and where.
fn mounted(
    m: &mut dyn Media,
    stick: &Stick,
    rw: bool,
    act: impl FnOnce(&mut dyn Media, &Path) -> Result<(), String>,
) -> Result<(), String> {
    let at = m.mount(&stick.config_dev, rw)?;
    let done = act(m, &at);
    // Unmounted whatever became of it, whose own error comes first.
    let off = m.unmount();
    done.and(off)
}

/// The files in the folder DIR and below, by their paths from it.
pub(super) fn paths_below(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    let mut to_look_in = vec![PathBuf::new()];
    while let Some(at) = to_look_in.pop() {
        for e in fs::read_dir(dir.join(&at))? {
            let e = e?;
            let path = at.join(e.file_name());
            if e.file_type()?.is_dir() {
                to_look_in.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files.sort();
    Ok(files)
}

/// The copy S removed: its files are on a stick again.
///
/// # Errors
///
/// It couldn't be removed.
pub fn forget(s: &Saved) -> Result<(), String> {
    remove(&s.dir).map_err(|e| format!("{}: {e}", s.dir.display()))
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{
        BABBAGE, BadFat, Fixture, IMAGE_ID, LOVELACE, NEW_ID, STICK_B, StickKind,
    };
    use super::*;
    use bko_holt::testutil::TempDir;
    use std::os::unix::fs::PermissionsExt as _;

    const TIME: &str = "2027-01-15T08:00:00Z";

    fn stick() -> Fixture {
        Fixture::with_stick("sdc", StickKind::Usb)
    }

    fn own_of(fx: &mut Fixture) -> Result<Option<Own>, Stop> {
        let d = find::disks(fx.sys(), None).remove(1);
        assert_eq!(d.name, "sdc");
        let marker = find::marker_of(fx, &d).ok().flatten();
        own(fx.sys(), &d, marker.as_ref())
    }

    fn its(fx: &mut Fixture) -> Own {
        own_of(fx).unwrap().unwrap()
    }

    /// Why its files can't be kept: the code, and what the words hold.
    fn refused_for(fx: &mut Fixture, code: &str, words: &str) {
        let e = own_of(fx).unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Refused, code), "{}", e.text);
        assert!(e.text.contains(words), "{}", e.text);
    }

    #[test]
    fn what_is_kept() {
        let mut fx = stick();
        let own = its(&mut fx);
        assert_eq!(own.dev, "/dev/sdc3");
        assert_eq!((own.machines, own.fresh, own.stick_id), (0, true, None));
        assert_eq!(own.others, [""; 0], "its README.txt is the image's");
        let names = |own: &Own| -> Vec<String> { own.files.iter().map(|f| f.0.clone()).collect() };

        for (path, b) in [
            ("backotter/bin/bko-holt", "xx"),
            ("backotter/stick-backup/gpt", "xx"),
            ("backotter/stick.json.new", "xx"),
            ("backotter/.hidden/deep/er", "123"),
            ("backotter/BIN2", ""),
            ("photo.jpg", "x"),
        ] {
            fx.put("sdc", path, b.as_bytes());
        }
        for id in [LOVELACE, BABBAGE] {
            for name in ["system.json", "system.prev.json"] {
                fx.put("sdc", &format!("{MACHINES}/{id}/{name}"), b"{}");
            }
        }
        fx.set_stick_id("sdc", Some(STICK_B));
        let own = its(&mut fx);
        let machine = |id, name| format!("{MACHINES}/{id}/{name}");
        let mut want = vec![
            "backotter/.hidden/deep/er".into(),
            "backotter/BIN2".into(),
            machine(LOVELACE, "system.json"),
            machine(LOVELACE, "system.prev.json"),
            machine(BABBAGE, "system.json"),
            machine(BABBAGE, "system.prev.json"),
            "backotter/settings.json".into(),
        ];
        want.sort();
        assert_eq!(names(&own), want);
        assert!(own.files.contains(&("backotter/.hidden/deep/er".into(), 3)));
        assert_eq!((own.machines, own.fresh), (2, false));
        assert_eq!(own.others, ["photo.jpg"]);
        assert_eq!(own.stick_id.as_deref(), Some(STICK_B));

        // A damaged one isn't fresh, whether its ID can be read or not.
        fx.bad_fat("sdc", BadFat::OtherImage);
        let own = its(&mut fx);
        assert_eq!((own.fresh, own.stick_id.as_deref()), (false, Some(STICK_B)));
        fx.put("sdc", STICK_JSON, b"{");
        let own = its(&mut fx);
        assert_eq!((own.fresh, own.stick_id), (false, None));
    }

    #[test]
    fn no_files_of_its_own() {
        // No partition, no folder, or no `BackOtter` stick.
        let mut fx = stick();
        fx.drop_config_partition("sdc");
        assert!(own_of(&mut fx).unwrap().is_none());
        let mut fx = stick();
        fx.remove("sdc", DIR);
        assert!(own_of(&mut fx).unwrap().is_none());
        fx.no_marker("/dev/sdc1");
        assert!(own_of(&mut fx).unwrap().is_none(), "a label alone");
        let mut fx = stick();
        fx.no_marker("/dev/sdc1");
        fx.bad_fat("sdc", BadFat::Label);
        assert!(own_of(&mut fx).unwrap().is_none(), "a folder alone");
        fx.bad_fat("sdc", BadFat::NotFat);
        assert!(own_of(&mut fx).unwrap().is_none());
    }

    #[test]
    fn files_that_cant_be_kept() {
        let mut fx = stick();
        fx.no_marker("/dev/sdc1");
        refused_for(&mut fx, "other_backotter", "wipefs -a /dev/sdc3");
        // Its label, but its FAT can't be read.
        let p3 = fx.tree.p("/dev/sdc3");
        let mut b = fs::read(&p3).unwrap();
        b.truncate(512);
        fs::write(&p3, &b).unwrap();
        refused_for(&mut fx, "other_backotter", "wipefs -a /dev/sdc3");
        // That command then clears it: it zeroes the signatures, and leaves the label.  A
        // FAT32's record is 28 bytes further on, and its 16-bit FAT size 0.
        let mut fat32 = b.clone();
        fat32.copy_within(36..62, 64);
        fat32[22..24].fill(0);
        for (mut b, kind) in [(b, 0x36), (fat32, 0x52)] {
            fs::write(&p3, &b).unwrap();
            refused_for(&mut fx, "other_backotter", "wipefs -a /dev/sdc3");
            for wiped in [0..1, 510..512, kind..kind + 8] {
                b[wiped].fill(0);
            }
            assert_eq!(boot_ids(&b).1.as_deref(), Some(LABEL), "the label stays");
            fs::write(&p3, &b).unwrap();
            assert!(own_of(&mut fx).unwrap().is_none(), "wiped");
        }

        let mut fx = stick();
        fx.bad_fat("sdc", BadFat::NotFat);
        refused_for(&mut fx, "config_unreadable", "(/dev/sdc3) can't be read: ");
        for (path, why) in [
            ("backotter/caf\u{e9}", "can't be kept"),
            (
                "backotter/machines/a\u{e9}/x",
                "in backotter/machines can't be kept",
            ),
            (
                "backotter/bin",
                "backotter/bin is a file for a folder, or the reverse",
            ),
        ] {
            let mut fx = stick();
            fx.put("sdc", path, b"x");
            refused_for(&mut fx, "config_unreadable", why);
        }

        // A file of 193 MiB, by its entry in the folder.
        let mut fx = stick();
        fx.put("sdc", "backotter/big", &[b'x'; 4321]);
        let p3 = fx.tree.p("/dev/sdc3");
        let mut b = fs::read(&p3).unwrap();
        let size = b.windows(4).position(|w| w == 4321u32.to_le_bytes());
        b[size.unwrap()..][..4].copy_from_slice(&(193u32 << 20).to_le_bytes());
        fs::write(&p3, b).unwrap();
        refused_for(
            &mut fx,
            "config_too_big",
            ": its settings partition holds 194 MB of files, and 192 MB can be kept. Move old folders in backotter/realworld or backotter/reports away first",
        );
    }

    #[test]
    fn names_that_are_no_paths() {
        for good in ["a", "A b (1).txt", ".hidden", "~x", "a..b", "$&'"] {
            assert!(can_be_kept(good), "{good}");
        }
        for bad in [
            "", ".", "..", "a/b", "/", "a\\b", "a\0", "a\n", "\x1b[2J", "\u{e9}", "a:b", "a ", "a.",
        ] {
            assert!(!can_be_kept(bad), "{bad:?}");
        }
    }

    fn mode(p: &Path) -> u32 {
        fs::metadata(p).unwrap().permissions().mode() & 0o7777
    }

    #[test]
    fn saved_for_root_alone() {
        let tmp = TempDir::new("bko-backup-kept");
        // (Where setup never ran, the state's folder is made.)
        let state = tmp.path().join("state");
        let mut fx = stick();
        fx.put("sdc", "backotter/reports/2027/a b", b"r");
        // One that a cut-off save left.
        fs::create_dir_all(state.join("stick-saved.part/x")).unwrap();
        fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
        let own = its(&mut fx);
        let s = save(&mut fx, &own, &state, "WORDS", TIME).unwrap();
        assert_eq!(s.dir, state.join(SAVED));
        assert_eq!(s.stick_id, NEW_ID);
        assert_eq!(s.machines(), 0);
        let about = fs::read_to_string(s.dir.join(ABOUT)).unwrap();
        let want = format!(
            "{{\n  \"format\": \"bko-backup-stick-saved\",\n  \"schema\": 1,\n  \"disk\": \"WORDS\",\n  \"time\": \"{TIME}\",\n  \"stick_id\": \"{NEW_ID}\"\n}}\n"
        );
        assert_eq!(about, want);
        let files = s.dir.join(FILES);
        assert_eq!(
            paths_below(&s.dir).unwrap(),
            [
                "about.json",
                "files/backotter/reports/2027/a b",
                "files/backotter/settings.json"
            ]
            .map(PathBuf::from)
        );
        assert_eq!(
            fs::read(files.join("backotter/reports/2027/a b")).unwrap(),
            b"r"
        );
        for folder in [
            "",
            "files",
            "files/backotter",
            "files/backotter/reports/2027",
        ] {
            assert_eq!(mode(&s.dir.join(folder)), 0o700, "{folder}");
        }
        for file in [ABOUT, "files/backotter/settings.json"] {
            assert_eq!(mode(&s.dir.join(file)), 0o600, "{file}");
        }

        // It can't be saved anew: the old copy stays, and nothing of the new one.
        erasing(&s).unwrap();
        let mut gone = its(&mut fx);
        gone.files.push(("backotter/none".into(), 1));
        let e = save(&mut fx, &gone, &state, "OTHER", TIME).unwrap_err();
        assert_eq!(e, "backotter/none is gone");
        assert!(!state.join("stick-saved.part").exists());
        assert_eq!(saved(&state).unwrap().unwrap().disk, "WORDS");
        // Saved anew: not a file of the old copy is left, nor `erased`.
        fx.remove("sdc", "backotter/reports");
        let own = its(&mut fx);
        let s = save(&mut fx, &own, &state, "OTHER", TIME).unwrap();
        assert_eq!(paths_below(&s.dir).unwrap().len(), 2);
    }

    #[test]
    fn a_copy_counts_once_erasing_began() {
        let tmp = TempDir::new("bko-backup-kept");
        let state = &tmp.path().join("state");
        assert!(saved(state).unwrap().is_none());
        let mut fx = stick();
        fx.set_stick_id("sdc", Some(STICK_B));
        let own = its(&mut fx);
        let s = save(&mut fx, &own, state, "WORDS", TIME).unwrap();
        assert!(saved(state).unwrap().is_none());
        assert!(!s.dir.exists());

        let s = save(&mut fx, &own, state, "WORDS", TIME).unwrap();
        erasing(&s).unwrap();
        let got = saved(state).unwrap().unwrap();
        assert_eq!(
            (got.dir, got.disk, got.time, got.stick_id),
            (s.dir.clone(), "WORDS".into(), TIME.into(), STICK_B.into())
        );
        forget(&s).unwrap();
        assert!(!s.dir.exists());
        forget(&s).unwrap();

        // Not this program's any more.
        let s = save(&mut fx, &own, state, "WORDS", TIME).unwrap();
        erasing(&s).unwrap();
        for bad in [
            "{",
            "{}",
            "{\"format\": \"bko-backup-stick-saved\", \"schema\": 2}",
        ] {
            fs::write(s.dir.join(ABOUT), bad).unwrap();
            let e = saved(state).unwrap_err();
            assert_eq!((e.exit, e.code), (Exit::Usage, "bad_state"));
        }
        fs::remove_file(s.dir.join(ABOUT)).unwrap();
        assert_eq!(saved(state).unwrap_err().code, "bad_state");
        assert!(s.dir.join("files/backotter/settings.json").exists());
    }

    #[test]
    fn put_back_with_stick_json_last() {
        let tmp = TempDir::new("bko-backup-kept");
        let mut fx = stick();
        fx.put("sdc", "backotter/settings.json", b"changed");
        fx.put("sdc", "backotter/reports/a/b", b"r");
        let own = its(&mut fx);
        let s = save(&mut fx, &own, &tmp.path().join("state"), "WORDS", TIME).unwrap();

        let mut new = stick();
        let to = new.the_stick();
        put_back(&mut new, &to, &s).unwrap();
        assert_eq!(
            new.mounts(),
            ["/dev/sdc3 rw", "/dev/sdc3 ro", "/dev/sdc3 rw"]
        );
        let files = new.files("sdc");
        assert_eq!(files["backotter/settings.json"], b"changed");
        assert_eq!(files["backotter/reports/a/b"], b"r");
        let doc = std::str::from_utf8(&files[STICK_JSON]).unwrap();
        assert!(doc.contains(NEW_ID) && doc.contains(IMAGE_ID), "{doc}");
        // Before each step of it, all else was there already.
        assert_eq!(new.stick_json_steps.len(), 3);
        for (step, was) in &new.stick_json_steps {
            assert_eq!(was["backotter/reports/a/b"], b"r", "{step:?}");
            assert_eq!(was["backotter/settings.json"], b"changed", "{step:?}");
        }

        // The partition doesn't pass as the image's any more.
        let mut new = stick();
        let to = new.the_stick();
        new.bad_fat("sdc", BadFat::Serial);
        let e = put_back(&mut new, &to, &s).unwrap_err();
        assert!(e.starts_with("/dev/sdc3 has FAT serial 1234-5678"), "{e}");
    }
}
