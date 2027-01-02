//! `bko-backup stick write [--manifest FILE] [--device /dev/X] IMAGE`: the
//! rescue image put on a USB stick, which is ERASED (docs/design/
//! distribution.md, "Writing the USB stick").
//!
//! The order is what makes it safe:
//!
//! 1. A terminal, and a signed image for this computer.
//! 2. One stick (`choose`); what is on it (`look`), and whether that forbids
//!    erasing it (`needed`, kept.rs).
//! 3. The question, which names the stick and what is on it.  Only `ERASE`,
//!    typed there, goes on.
//! 4. The desktop's mounts taken away, the disk taken for this program alone
//!    (`Media::take`), and only then the last look: still the same disk, with
//!    the same on it (`hold`).  From there on no other disk can take its name;
//!    another card in the same reader is noticed (raw.rs, `Taken`), but not by
//!    a kernel without `diskseq` (before 5.15).
//! 5. A `BackOtter` stick's own files saved (kept.rs).
//! 6. The image written and compared (raw.rs), the files put back, and this
//!    computer's record written (`cmd::stick_started`).
//!
//! Exits 0 written and all else done; 1 failed or stopped; 2 no terminal, or
//! the disk must be named; 3 refused, nothing erased; 4 busy, or no stick; 5
//! the image is good but something after it isn't.

use super::find::{self, Disk, Level, disks, marker_of};
use super::kept::{self, Own, Saved, is_linux};
use super::raw::{Bad, Failed, HEAD, Taken, put_image};
use super::{Media, cmd, failed, refused};
use crate::config::{Config, Target};
use crate::exit::{Exit, Stop};
use crate::release::manifest::Entry;
use crate::release::{Checked, Here, check_open, checked};
use crate::run::report::Report;
use crate::run::{Host, Start};
use crate::state;
use bko_holt::bytes::ByteSource as _;
use bko_holt::fatfs::Volume;
use bko_holt::mounts::unescape;
use bko_holt::probe::probe_all;
use bko_holt::stick::Marker;
use bko_holt::sys::Sys;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// What `stick write` was asked.
#[derive(Debug)]
pub struct Ask {
    pub image: PathBuf,
    /// The release's list; None: `latest.json` beside the image.
    pub manifest: Option<PathBuf>,
    pub device: Option<String>,
}

/// The least a rescue image has: raw.rs writes its first MiB apart.
pub(super) const LEAST: u64 = 2 << 20;
const NOTHING_ERASED: &str = "Nothing was erased";

/// A stop with exit status 2.
pub(super) fn usage(code: &'static str, text: impl Into<String>) -> Stop {
    Stop::new(Exit::Usage, code, text)
}

/// BYTES as `Disk::words` has them: `16.0 GB`.
fn gb(bytes: u64) -> String {
    #[allow(clippy::cast_precision_loss, reason = "a size to one decimal")]
    let gb = bytes as f64 / 1e9;
    format!("{gb:.1} GB")
}

/// TEXT from the stick (a label, a file's name) as it may be shown: nothing
/// that moves the terminal's cursor, or turns the text round.
pub(super) fn shown(text: &str) -> String {
    let plain = |c: char| c.is_alphanumeric() || c.is_ascii_graphic() || c == ' ';
    text.chars()
        .map(|c| if plain(c) { c } else { '?' })
        .collect()
}

/// `1 computer`, `2 computers`.
pub(super) fn computers(n: usize) -> String {
    format!("{n} computer{}", if n == 1 { "" } else { "s" })
}

/// This program's architecture, as a release names it.
pub(super) fn arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    }
}

/// E is a rescue image for a Linux computer of ARCH.  By the entry, never by
/// the file's name.
pub(super) fn right_image(e: &Entry, arch: &str) -> Result<(), Stop> {
    let what =
        if (e.kind.as_str(), e.platform.as_str(), e.arch.as_str()) != ("image", "linux", arch) {
            format!("of kind {} for {}, {}", e.kind, e.platform, e.arch)
        } else if e.size < LEAST {
            format!("only {} bytes", e.size)
        } else {
            return Ok(());
        };
    Err(refused(
        "wrong_image",
        format!(
            "{} is {what}, not a rescue image for this computer (linux, {arch})",
            e.name
        ),
    ))
}

// ---- Which stick

/// Whether AT is where a desktop mounts a stick.
fn desktops(at: &str) -> bool {
    // DECISION(stick-write-desktop-mount): only mounts below /media and /run/media are taken away,
    // after ERASE was typed; any other means that the disk is in use. Alternative: the user
    // unmounts those too. Default, not asked.
    at.starts_with("/media/") || at.starts_with("/run/media/")
}

/// Why D can't be written, an image of NEED bytes; None: it can.
pub(super) fn why_not(m: &dyn Media, d: &Disk, need: u64) -> Option<String> {
    let sys = m.sys();
    let base = format!("/sys/block/{}", d.name);
    if sys.read_u64(&format!("{base}/ro")) == Some(1) {
        return Some("it is read-only: a stick may have a switch for that".into());
    }
    if d.bytes < need {
        return Some(format!("it is too small: the image needs {}", gb(need)));
    }
    let sector = sys.read_u64(&format!("{base}/queue/logical_block_size"));
    if let Some(n) = sector.filter(|n| *n != 512) {
        return Some(format!(
            "it has sectors of {n} bytes, and the image needs 512"
        ));
    }
    // (The first phrases are the mounts', in the order of `mounted`.)
    let mut places = d.mounted.iter();
    let others: Vec<&str> = d
        .in_use
        .iter()
        .filter(|_| !places.next().is_some_and(|at| desktops(at)))
        .map(String::as_str)
        .collect();
    if !others.is_empty() {
        return Some(format!("it is in use ({})", others.join("; ")));
    }
    // DECISION(stick-write-fstab): a stick that fstab or crypttab names is refused, as a /boot or a
    // key may be on it. Alternative: show it in the question. Default, not asked.
    ["/etc/fstab", "/etc/crypttab"]
        .into_iter()
        .find(|table| names_it(m, &sys.read(table).unwrap_or_default(), d))
        .map(|table| {
            format!(
                "{table} names it, so this system may need it. If not, take that line out first"
            )
        })
}

/// Whether TABLE (an fstab or a crypttab) names D or a partition of it, by an
/// ID or a label.  Not by `/dev/sdb1`: that is whatever is plugged in, and old
/// installers left such lines.
fn names_it(m: &dyn Media, table: &str, d: &Disk) -> bool {
    let lines = table.lines().filter(|l| !l.trim_start().starts_with('#'));
    lines
        .flat_map(str::split_whitespace)
        // As it is; a key file's device, before its path or after it.
        .flat_map(|word| {
            let before = word.rsplit_once(":/").map(|(device, _)| device);
            let after = word.split_once(':').map(|(_, device)| device);
            [Some(word), before, after]
        })
        .flatten()
        .filter_map(by_link)
        .any(|link| is_on(m, &link, d))
}

/// The link in `/dev/disk` that WORD means: itself, or that of a `UUID=`.
fn by_link(word: &str) -> Option<String> {
    if word.starts_with("/dev/disk/by-") {
        return Some(word.into());
    }
    let (tag, value) = word.split_once('=')?;
    let by = match tag {
        "UUID" => "uuid",
        "LABEL" => "label",
        "PARTUUID" => "partuuid",
        "PARTLABEL" => "partlabel",
        _ => return None,
    };
    let value = unescape(value.trim_matches(['"', '\'']));
    Some(format!("/dev/disk/by-{by}/{}", udev_name(&value)))
}

/// VALUE as udev writes it in a link's name: `MY KEY` is `MY\x20KEY`.
fn udev_name(value: &str) -> String {
    let as_it_is = |c: char| c.is_ascii_alphanumeric() || "#+-.:=@_".contains(c) || !c.is_ascii();
    value
        .chars()
        .map(|c| match c {
            c if as_it_is(c) => c.to_string(),
            c => format!("\\x{:02x}", u32::from(c)),
        })
        .collect()
}

/// Whether LINK leads to D or a partition of it.
fn is_on(m: &dyn Media, link: &str, d: &Disk) -> bool {
    let dev = m.resolve(link);
    let name = dev.strip_prefix("/dev/");
    name.is_some_and(|n| n == d.name || d.parts.iter().any(|p| p.name == n))
}

/// The disk to write an image of NEED bytes to, and a line for each other USB
/// disk that was left alone: the person may have meant that one.
fn choose(m: &dyn Media, device: Option<&str>, need: u64) -> Result<(Disk, Vec<String>), Stop> {
    let mut all = disks(m.sys(), None);
    // (No CD and no floppy drives.)
    all.retain(|d| !d.name.starts_with("sr") && !d.name.starts_with("fd"));
    let cant = |d: &Disk, why: &str| {
        refused(
            "disk_refused",
            format!("{} can't be used: {why}", d.words()),
        )
    };
    if let Some(device) = device {
        let dev = m.resolve(device);
        let name = dev.strip_prefix("/dev/").unwrap_or_default();
        if let Some(whole) = all.iter().find(|d| d.parts.iter().any(|p| p.name == name)) {
            let text = format!(
                "{device} is a partition: name its disk, /dev/{}",
                whole.name
            );
            return Err(usage("no_such_disk", text));
        }
        let Some(d) = all.into_iter().find(|d| d.name == name) else {
            return Err(usage("no_such_disk", format!("{device} isn't a disk here")));
        };
        // DECISION(stick-write-usb-only): only a disk on USB is ever erased, so none in a built-in
        // card reader. Alternative: --allow-fixed-disk, as `stick` has. Default, not asked.
        if !d.usb {
            let text = format!(
                "{} isn't on USB: this command never erases such a disk",
                d.words()
            );
            return Err(refused("fixed_disk", text));
        }
        return match why_not(m, &d, need) {
            Some(why) => Err(cant(&d, &why)),
            None => Ok((d, Vec::new())),
        };
    }

    // (0 bytes: a card reader with no card.  Never by `removable` alone: Linux says that of internal
    // disks on a hot-plug port too.)
    all.retain(|d| d.usb && d.bytes > 0);
    // DECISION(stick-write-hard-disk): a USB disk that doesn't call itself removable, a hard disk
    // or an SSD as a rule, must be named with --device. Alternative: offer it like a stick.
    // Default, not asked.
    let (sticks, fixed): (Vec<Disk>, Vec<Disk>) = all.into_iter().partition(|d| d.removable);
    let list = |disks: &[Disk]| {
        let words: Vec<String> = disks.iter().map(Disk::words).collect();
        words.join("; ")
    };
    if sticks.is_empty() {
        return Err(if fixed.is_empty() {
            let text = "no USB stick is plugged in";
            Stop::new(Exit::Deferred, "no_disk", text)
        } else {
            let text = format!(
                "no USB stick was found, but these USB disks: {}. To erase one, name it: --device /dev/X",
                list(&fixed)
            );
            usage("name_the_disk", text)
        });
    }
    let (mut good, mut bad) = (Vec::new(), Vec::new());
    for d in sticks {
        match why_not(m, &d, need) {
            None => good.push(d),
            Some(why) => bad.push((d, why)),
        }
    }
    if good.len() > 1 {
        let text = format!(
            "{} USB sticks are plugged in: {}. Take the others out, or name one: --device /dev/X",
            good.len(),
            list(&good)
        );
        return Err(usage("several_disks", text));
    }
    let Some(d) = good.pop() else {
        let whys: Vec<String> = bad.iter().map(|(d, why)| cant(d, why).text).collect();
        return Err(refused("disk_refused", whys.join("; ")));
    };
    let named = "a USB hard disk: name it with --device".to_string();
    bad.extend(fixed.into_iter().map(|d| (d, named.clone())));
    let left = bad
        .iter()
        .map(|(d, why)| format!("Left alone: {} ({why})", d.words()));
    Ok((d, left.collect()))
}

// ---- What is on it

/// What bko-holt's probe names: (kind, UUID, label).
type Found = (String, Option<String>, Option<String>);

/// A disk or partition, and what is on it.  None: it can't be read.
#[derive(Debug, PartialEq)]
struct On {
    dev: String,
    bytes: u64,
    found: Option<Vec<Found>>,
}

impl On {
    fn holds(&self, kind: &str) -> bool {
        self.found.iter().flatten().any(|(k, _, _)| k == kind)
    }
}

/// What is on D and on each of its partitions.
fn on_it(sys: &Sys, d: &Disk) -> Vec<On> {
    let on = |name: &str, bytes| {
        let dev = format!("/dev/{name}");
        let found = sys.open_dev(&dev).and_then(|src| {
            let all = probe_all(&src).into_iter();
            let all = all.map(|c| (c.kind, c.uuid, c.label)).collect();
            src.read_error().is_none().then_some(all)
        });
        On { dev, bytes, found }
    };
    let parts = d.parts.iter().map(|p| on(&p.name, p.bytes));
    std::iter::once(on(&d.name, d.bytes)).chain(parts).collect()
}

/// Where DEV of D is mounted.
fn places<'a>(d: &'a Disk, dev: &str) -> Vec<&'a str> {
    let start = format!("{dev} is mounted at ");
    d.in_use
        .iter()
        .zip(&d.mounted)
        .filter(|(phrase, _)| phrase.starts_with(&start))
        .map(|(_, at)| at.as_str())
        .collect()
}

const STORE: &str = "backotter/store.json";

/// Whether the FAT on DEV holds a backup store; None: it can't be looked into.
fn store_on_fat(sys: &Sys, dev: &str) -> Option<bool> {
    let src = sys.open_dev(dev)?;
    let store = Volume::open(&src).ok()?.find(STORE).ok()?;
    Some(store.is_some())
}

/// Refuses D when it is the backup drive, may be it, or holds backups.  ON:
/// what is on it.  MARKER: `marker_of`'s answer, an error too.  CONFIG: this
/// computer's settings, if it has some.
fn needed(
    m: &dyn Media,
    d: &Disk,
    on: &[On],
    marker: &Result<Option<Marker>, String>,
    config: Option<&Config>,
) -> Result<(), Stop> {
    let s = d.words();
    if let Some(Target::Local { uuid }) = config.map(|c| &c.target) {
        let link = format!("/dev/disk/by-uuid/{uuid}");
        let mut found = on.iter().flat_map(|o| o.found.iter().flatten());
        let its = |id: &Option<String>| id.as_ref().is_some_and(|i| i.eq_ignore_ascii_case(uuid));
        if found.any(|(_, id, _)| its(id)) || is_on(m, &link, d) {
            return Err(refused(
                "backup_drive",
                format!("{s} is the backup drive of this computer: it is never erased here"),
            ));
        }
        // DECISION(stick-write-locked-drive): while the backup drive isn't found, a disk with a
        // volume that can't be looked into (LUKS, LVM, md, bcache) is refused: it may be that
        // drive. Alternative: show it, and let the user decide. Default, not asked.
        let closed = ["crypto_LUKS", "LVM2_member", "linux_raid_member", "bcache"];
        let what = on.iter().find_map(|o| match &o.found {
            None => Some(format!("{} can't be read", o.dev)),
            Some(_) => closed.iter().find(|k| o.holds(k)).map(ToString::to_string),
        });
        // (Not followed: there is no such link.)
        if let Some(what) = what.filter(|_| m.resolve(&link) == link) {
            return Err(refused(
                "maybe_backup_drive",
                format!(
                    "{s} holds something that BackOtter can't look into ({what}), and the backup drive isn't found: this may be it. Open that volume, or plug the backup drive in, then run this again"
                ),
            ));
        }
    }
    if let Some(o) = on.iter().find(|o| o.holds("zfs_member")) {
        let text = format!("{s} can't be used: {} is part of a ZFS pool", o.dev);
        return Err(refused("disk_refused", text));
    }
    match backups(m.sys(), d, on, marker) {
        Some(at) => Err(refused(
            "has_backups",
            format!(
                "{s} holds backups ({at}), or may hold some: this command never erases them. Use another stick"
            ),
        )),
        None => Ok(()),
    }
}

/// Where D holds backups, or may: a device or a folder.
fn backups(
    sys: &Sys,
    d: &Disk,
    on: &[On],
    marker: &Result<Option<Marker>, String>,
) -> Option<String> {
    const LABEL: &str = "BKOBACKUP";
    let mut found = on
        .iter()
        .flat_map(|o| o.found.iter().flatten().map(move |f| (o, f)));
    if let Some((o, _)) = found.find(|(_, (_, _, label))| label.as_deref() == Some(LABEL)) {
        return Some(o.dev.clone());
    }
    // The last partition that is the image's own; a stick's backups are in one after it.
    let last = match marker {
        Ok(Some(marker)) if is_linux(marker) => Some(marker.number),
        Ok(_) => None,
        Err(_) => Some(3),
    };
    let named = |name: &str| {
        let about = sys.read(&format!("/sys/block/{}/{name}/uevent", d.name));
        let is_it = |l: &str| l.strip_prefix("PARTNAME=") == Some(LABEL);
        about.is_some_and(|text| text.lines().any(is_it))
    };
    let after = |number: u32| last.is_some_and(|last| number > last);
    let part = d.parts.iter().find(|p| named(&p.name) || after(p.number));
    if let Some(p) = part {
        return Some(format!("/dev/{}", p.name));
    }
    let fat = |o: &&On| o.holds("vfat") && store_on_fat(sys, &o.dev) == Some(true);
    if let Some(o) = on.iter().find(fat) {
        return Some(o.dev.clone());
    }
    // (The desktop's mount may be in the system's namespace only.)
    let there = |at: &&String| {
        ["", "/proc/1/root"]
            .iter()
            .any(|root| sys.exists(&format!("{root}{at}/{STORE}")))
    };
    d.mounted.iter().find(there).cloned()
}

/// What the question tells of the disk.
struct Seen {
    disk: Disk,
    /// The kernel's number for this very disk, never used twice; None: an old
    /// kernel.
    seq: Option<String>,
    on: Vec<On>,
    /// It is a Linux rescue stick (its marker names no other platform).
    linux: bool,
    marker: Option<Marker>,
    own: Option<Own>,
    /// The copy of an erased stick's files that goes onto this one.
    saved: Option<Saved>,
}

/// D looked at, and refused when it must not be erased.  STATE: the state's
/// folder.
fn look(m: &mut dyn Media, d: Disk, state: &Path) -> Result<Seen, Stop> {
    // (First: a card put in while it is looked at is another.)
    let seq = diskseq(m.sys(), &d);
    let on = on_it(m.sys(), &d);
    let marker = marker_of(m, &d);
    let config = if set_up(state) {
        Some(state::load(state)?.config)
    } else {
        None
    };
    needed(m, &d, &on, &marker, config.as_ref())?;
    let marker = marker.ok().flatten();
    let own = kept::own(m.sys(), &d, marker.as_ref())?;
    let saved = goes_on(kept::saved(state)?, own.as_ref(), &d)?;
    Ok(Seen {
        seq,
        linux: marker.as_ref().is_some_and(is_linux),
        disk: d,
        on,
        marker,
        own,
        saved,
    })
}

/// Whether setup was done here.
fn set_up(state: &Path) -> bool {
    std::fs::symlink_metadata(state.join(state::CONFIG)).is_ok()
}

pub(super) fn diskseq(sys: &Sys, d: &Disk) -> Option<String> {
    sys.read_trim(&format!("/sys/block/{}/diskseq", d.name))
}

/// The copy SAVED when it goes onto the disk D, whose own files are OWN: it has
/// none, or only the image's (a put-back that was cut).  None: OWN is saved
/// anew, if there are any.
fn goes_on(saved: Option<Saved>, own: Option<&Own>, d: &Disk) -> Result<Option<Saved>, Stop> {
    match (saved, own) {
        // That very stick: it was never erased, or has all its files back.
        (Some(saved), Some(own)) if own.stick_id.as_ref() == Some(&saved.stick_id) => Ok(None),
        (Some(saved), Some(own)) if !own.fresh => Err(refused(
            "other_saved",
            format!(
                "the files of a stick ({}) are still saved in {}, and {} has other files of its own. To put the saved ones on a stick, use an empty one, or clear this one, which loses what is on it: wipefs -a {} /dev/{}. If you don't need them, move that folder away",
                saved.disk,
                saved.dir.display(),
                d.words(),
                own.dev,
                d.name
            ),
        )),
        (saved, _) => Ok(saved),
    }
}

// ---- The question

/// The question before SEEN is erased for the image ENTRY of RELEASE.  ALONE:
/// `choose`'s lines.
fn question(sys: &Sys, seen: &Seen, release: &Checked, entry: &Entry, alone: &[String]) -> String {
    let d = &seen.disk;
    let mut lines = vec![
        format!("This stick will be erased: {}", shown(&d.words())),
        "On it now:".into(),
    ];
    let mut on: Vec<String> = seen.on.iter().filter_map(|o| on_line(d, o)).collect();
    if on.is_empty() {
        on.push("  nothing that BackOtter knows".into());
    }
    lines.append(&mut on);
    if let Some(saved) = &seen.saved {
        lines.push(format!(
            "The files saved on {} from a stick ({}) are put on this one. To stop that, answer no and move {} away.",
            saved.time,
            shown(&saved.disk),
            saved.dir.display()
        ));
        if seen.own.is_some() {
            lines.push("What is in this stick's settings partition now isn't kept.".into());
        }
    } else if let Some(own) = &seen.own {
        lines.push(format!(
            "It is a BackOtter stick. Its settings and the records of {} are saved first and put back.",
            computers(own.machines)
        ));
    }
    let others = seen.own.as_ref().map_or(&[][..], |own| &own.others);
    if !others.is_empty() {
        let mut names: Vec<String> = others.iter().take(5).map(|n| shown(n)).collect();
        if others.len() > names.len() {
            let more = format!("and {} more", others.len() - names.len());
            names.push(more);
        }
        lines.push(format!(
            "Lost from its settings partition: {}",
            names.join(", ")
        ));
    }
    for o in &seen.on {
        if let Some(what) = closed(sys, d, o) {
            lines.push(format!(
                "BackOtter can't look into {} ({what}): be sure that it is no backup drive.",
                o.dev
            ));
        }
    }
    // DECISION(stick-write-hidden-backups): backups that an earlier `dd` of an image hid aren't
    // looked for; the question warns of them. Alternative: search the disk, as bko-stick-backup
    // does. Default, not asked.
    if seen.linux {
        lines.push("Was a whole computer ever backed up onto this stick itself, and the stick written again since? Those backups may still be there. Then stop here.".into());
    }
    lines.push(format!(
        "It gets: BackOtter's rescue image {} for {}, {}, of {}.",
        release.version(),
        entry.arch,
        gb(entry.size),
        release.date()
    ));
    if let Some(older) = release.older() {
        lines.push(format!("It is older than {older}."));
    }
    lines.push("Everything on the stick is lost. Nothing brings it back.".into());
    lines.extend(alone.iter().map(|l| shown(l)));
    lines.push("Type ERASE to go on. Anything else stops: ".into());
    lines.join("\n")
}

/// Whether O is D itself, no partition.
fn is_whole(d: &Disk, o: &On) -> bool {
    o.dev.strip_prefix("/dev/") == Some(d.name.as_str())
}

/// O's line in the question; None: a disk with nothing around its partitions.
fn on_line(d: &Disk, o: &On) -> Option<String> {
    let whole = is_whole(d, o);
    let what = match &o.found {
        None => return Some(format!("  {}: can't be read", o.dev)),
        Some(all) if all.is_empty() && whole => return None,
        Some(all) if all.is_empty() => "nothing that BackOtter knows".into(),
        Some(all) => {
            let named = all.iter().map(|(kind, _, label)| match label {
                Some(label) => format!("{kind}, named {}", shown(label)),
                None => kind.clone(),
            });
            named.collect::<Vec<_>>().join(" and ")
        }
    };
    let open = match places(d, &o.dev)[..] {
        [] => String::new(),
        ref at => format!(
            ", open at {} (it is closed first)",
            shown(&at.join(" and "))
        ),
    };
    Some(format!("  {}: {what}, {}{open}", o.dev, gb(o.bytes)))
}

/// Why nothing can be said of the files on O; None: it was looked into (one
/// that is mounted, at its place), or holds none.
fn closed(sys: &Sys, d: &Disk, o: &On) -> Option<String> {
    if !places(d, &o.dev).is_empty() {
        return None;
    }
    let Some(found) = &o.found else {
        return Some("it can't be read".into());
    };
    // (A disk with partitions has their table there.)
    let has_table = is_whole(d, o) && !d.parts.is_empty();
    if found.is_empty() && !has_table && !starts_blank(sys, &o.dev) {
        return Some("data it doesn't know".into());
    }
    let known = |kind: &str| match kind {
        "vfat" => store_on_fat(sys, &o.dev).is_some(),
        kind => matches!(kind, "iso9660" | "swap"),
    };
    found
        .iter()
        .map(|f| &f.0)
        .find(|kind| !known(kind))
        .cloned()
}

/// Whether DEV's first MiB is all zeros.
fn starts_blank(sys: &Sys, dev: &str) -> bool {
    sys.open_dev(dev).is_some_and(|src| {
        let start = src.read_at(0, HEAD);
        src.read_error().is_none() && start.iter().all(|&b| b == 0)
    })
}

// ---- The stick taken

fn disk_changed(d: &Disk) -> Stop {
    let text = format!(
        "{}: another disk, or changed, since the question. {NOTHING_ERASED}",
        d.words()
    );
    refused("disk_changed", text)
}

/// The disk SEEN as it is now: the same one, and nothing speaks against writing
/// NEED bytes to it.
///
/// # Errors
///
/// `disk_changed`.
fn same(m: &dyn Media, seen: &Seen, need: u64) -> Result<Disk, Stop> {
    same_disk(m, &seen.disk, seen.seq.as_ref(), need)
}

/// `same` of the disk D, whose `diskseq` was SEQ.
///
/// # Errors
///
/// `disk_changed`.
pub(super) fn same_disk(
    m: &dyn Media,
    d: &Disk,
    seq: Option<&String>,
    need: u64,
) -> Result<Disk, Stop> {
    let id = |d: &Disk| {
        let words = (d.model.clone(), d.serial.clone());
        let parts = d.parts.clone();
        (d.devno.clone(), d.bytes, words, d.removable, d.usb, parts)
    };
    disks(m.sys(), None)
        .into_iter()
        .find(|now| now.name == d.name)
        .filter(|now| id(now) == id(d) && diskseq(m.sys(), now).as_ref() == seq)
        .filter(|now| why_not(m, now, need).is_none())
        .ok_or_else(|| disk_changed(d))
}

pub(super) fn stopped(stop: Option<&AtomicBool>) -> Result<(), Stop> {
    if stop.is_some_and(|f| f.load(Ordering::SeqCst)) {
        return Err(failed("interrupted", format!("stopped. {NOTHING_ERASED}")));
    }
    Ok(())
}

/// The disk SEEN taken, for an image of NEED bytes, and still what the question
/// showed; and its own files now.
///
/// # Errors
///
/// It isn't, or it couldn't be taken: nothing was erased.
fn hold(m: &mut dyn Media, seen: &Seen, need: u64) -> Result<(Taken, Option<Own>), Stop> {
    let d = &seen.disk;
    let now = same(m, seen, need)?;
    // Only what the question named, and what is still there.
    for at in d.mounted.iter().rev().filter(|at| now.mounted.contains(at)) {
        m.unmount_for_all(at).map_err(|why| {
            let text = format!(
                "{at} couldn't be closed: {}. Close the windows and programs that use it, then run this again. {NOTHING_ERASED}",
                unended(&why)
            );
            refused("unmount_failed", text)
        })?;
    }
    let taken = m.take(d).map_err(|why| in_use(d, &why))?;
    // The last look, with the disk open: from here on no other can take its number, and `taken`
    // notices another card.
    same(m, seen, need)?;
    if on_it(m.sys(), d) != seen.on {
        return Err(disk_changed(d));
    }
    // The desktop may have written to it until it was unmounted.  Two sticks with one image differ
    // only here.
    let own = kept::own(m.sys(), d, seen.marker.as_ref())?;
    let id = |own: Option<&Own>| own.map(|o| (o.stick_id.clone(), o.fresh));
    if id(own.as_ref()) != id(seen.own.as_ref()) {
        return Err(disk_changed(d));
    }
    Ok((taken, own))
}

/// WHY without its full stop, to go into a sentence: a tool's own words may end
/// with one.
pub(super) fn unended(why: &str) -> &str {
    why.trim_end_matches('.')
}

fn in_use(d: &Disk, why: &str) -> Stop {
    let text = format!("{} {why}. {NOTHING_ERASED}", d.words());
    refused("in_use", text)
}

/// D's OWN files saved in STATE at TIME, and noted there that it may be erased
/// from now on.
fn save(
    m: &mut dyn Media,
    d: &Disk,
    own: &Own,
    state: &Path,
    time: &str,
    stop: Option<&AtomicBool>,
) -> Result<Saved, Stop> {
    let words = format!(
        "{}, {} bytes, serial {}",
        d.model.as_deref().unwrap_or("no model"),
        d.bytes,
        d.serial.as_deref().unwrap_or("none")
    );
    let bad = |why: String| {
        let at = state.join(kept::SAVED);
        let text = format!(
            "the stick's own files couldn't be saved in {}: {why}. {NOTHING_ERASED}",
            at.display()
        );
        failed("save_failed", text)
    };
    let saved = kept::save(m, own, state, &words, time).map_err(bad)?;
    stopped(stop)?;
    kept::erasing(&saved).map_err(bad)?;
    Ok(saved)
}

/// Why the image isn't on the stick (F), and what that leaves.
fn torn(f: &Failed, saved: Option<&Saved>) -> Stop {
    let (code, why) = match &f.bad {
        Bad::Stopped => ("interrupted", "stopped.".to_string()),
        Bad::Write(at, why) => (
            "write_failed",
            format!(
                "the stick couldn't be written near byte {at}: {why}. If you pulled it out, plug it in again. If not, it may be worn out: try another."
            ),
        ),
        Bad::Compare(why) => (
            "compare_failed",
            format!(
                "the stick doesn't give back what was written: {why}. It is broken, or smaller than it says. Use another."
            ),
        ),
        Bad::Image(why) => (
            "image_changed",
            format!("the image changed while it was read, or can't be read: {why}."),
        ),
    };
    let left = if f.empty {
        "The stick is erased and doesn't start a computer. Run the same command again."
    } else {
        "The stick may still hold what was on it before. Don't give it away as empty. Run the same command again, or use another stick."
    };
    let files = saved.map_or_else(String::new, |s| {
        format!(
            " Its own files are saved in {}, and that run puts them back.",
            s.dir.display()
        )
    });
    failed(code, format!("{why} {left}{files}"))
}

// ---- The command

/// `bko-backup stick write` on this machine.
///
/// # Errors
///
/// As `write`; off Linux, refused.
pub fn write_this_machine(ask: &Ask, rep: &mut Report) -> Result<Exit, Stop> {
    #[cfg(target_os = "linux")]
    {
        let mut host = crate::run::live::System::default();
        write(&mut host, &Here::this_machine, ask, rep)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (ask, rep);
        Err(refused("not_linux", "writes a stick on Linux only"))
    }
}

/// `bko-backup stick write`: as the module says.  HERE: what the release is
/// checked by.
///
/// # Errors
///
/// As the module says.  Exit 5 is no error: what isn't done was said.
pub fn write<'a>(
    h: &mut dyn Host,
    here: &dyn Fn() -> Result<Here<'a>, Stop>,
    ask: &Ask,
    rep: &mut Report,
) -> Result<Exit, Stop> {
    h.start(Start::Check, &mut |l| rep.say(l))?;
    let state = h.paths().state.clone();
    let stop = h.stop_flag();
    let time = bko_holt::report::rfc3339(u64::try_from(h.now()).unwrap_or(0));
    let m = h.stick_media().ok_or_else(cmd::no_media)?;
    if !m.at_terminal() {
        let text = "this erases a stick, so it asks at a terminal, and there is none. No option skips the question";
        return Err(usage("no_terminal", text));
    }

    let image = ask.image.display();
    if ask.image.to_string_lossy().ends_with(".xz") {
        let text = format!(
            "{image} is packed: unpack it with xz -d, or get the plain one with backotter-get image"
        );
        return Err(refused("packed_image", text));
    }
    // DECISION(stick-write-signed-only): only an image of a release that BackOtter signed is
    // written, not one that a person built. Alternative: an option for that, said loudly. Default,
    // not asked.
    let beside = ask.image.with_file_name("latest.json");
    let list = ask.manifest.as_ref().unwrap_or(&beside);
    // (An older release is fine here: the image kept on this computer may be one.)
    let release = checked(list, true, &here()?)?;
    rep.say(&format!("checking {image}"));
    let (mut file, entry) = check_open(&release, &ask.image)?;
    right_image(entry, arch())?;

    let (disk, alone) = choose(m, ask.device.as_deref(), entry.size)?;
    let seen = look(m, disk, &state)?;
    if seen.disk.mounted.is_empty() {
        // A use that no table shows is told before the question.
        let dev = format!("/dev/{}", seen.disk.name);
        m.claim(&dev, &seen.disk.devno)
            .map_err(|why| in_use(&seen.disk, &why))?;
    }
    stopped(stop)?;
    // DECISION(stick-write-no-skip): only ERASE, typed at a terminal, starts it; no option does.
    // Alternative: an option for scripts. Default, not asked.
    let question = question(m.sys(), &seen, &release, entry, &alone);
    if !m.confirm(&question, "ERASE") {
        let text = format!("ERASE wasn't typed. {NOTHING_ERASED}");
        return Err(refused("not_confirmed", text));
    }
    stopped(stop)?;

    let (mut taken, own) = hold(m, &seen, entry.size)?;
    stopped(stop)?;
    let Seen { disk, saved, .. } = seen;
    let saved = match (saved, own) {
        (None, Some(own)) => Some(save(m, &disk, &own, &state, &time, stop)?),
        // (Files saved earlier go onto it, not its own; or it has none.)
        (earlier, _) => earlier,
    };
    let mut say = |l: &str| rep.say(l);
    let put = put_image(
        &mut taken,
        &mut file,
        entry.size,
        &entry.sha256,
        stop,
        &mut say,
    );
    taken.written();
    if let Err(f) = put {
        let _ = m.reread(&disk, false);
        return Err(torn(&f, saved.as_ref()));
    }

    // DECISION(stick-write-status-5): exit 5 when the image is good but the stick's files or this
    // computer's record aren't on it. Alternative: 0 with a warning. Default, not asked.
    if let Err(why) = files_back(m, &disk, &taken, saved.as_ref(), rep) {
        let why = unended(&why);
        rep.say(&match &saved {
            None => format!(
                "The image is on the stick, and compared, but this computer doesn't see it as a BackOtter stick: {why}. Take it out, plug it in again, then run: bko-backup stick"
            ),
            Some(s) => format!(
                "The image is on the stick, but its earlier settings aren't back: {why}. They are saved in {}. Run the same command again.",
                s.dir.display()
            ),
        });
        return Ok(Exit::Partial);
    }
    rep.say(&format!(
        "The rescue image {} is on the stick, and compared: {}",
        release.version(),
        disk.words()
    ));
    if let Some(s) = &saved {
        rep.say(&format!(
            "The stick's settings and the records of {} are back on it.",
            computers(s.machines())
        ));
        // (One left there does no harm: the next run knows the stick by its ID.)
        if let Err(why) = kept::forget(s) {
            rep.say(&format!("The saved copy couldn't be removed: {why}"));
        }
    }

    let exit = this_computers_record(h, &disk, &state, rep);
    // Held until here, so that no desktop mounted the stick meanwhile.
    drop(taken);
    Ok(exit)
}

/// The written disk D, TAKEN, found again as a rescue stick, and the files SAVED
/// put back on it.
///
/// # Errors
///
/// Why not, in words.
fn files_back(
    m: &mut dyn Media,
    d: &Disk,
    taken: &Taken,
    saved: Option<&Saved>,
    rep: &mut Report,
) -> Result<(), String> {
    m.reread(d, true)?;
    let stick = cmd::pick(m, &named(d), Level::Write, &mut |l| rep.say(l)).map_err(|e| e.text)?;
    // (Another card may be a rescue stick too, with files of its own.)
    taken.unchanged()?;
    match saved {
        Some(saved) => kept::put_back(m, &stick, saved),
        None => Ok(()),
    }
}

/// `stick`'s choice of D, by its kernel name: that can't change while D is
/// open.
fn named(d: &Disk) -> find::Ask {
    find::Ask {
        stick: Some(d.name.clone()),
        allow_fixed: None,
    }
}

/// This computer's record written to the stick D, when it is set up; and the
/// last lines.
fn this_computers_record(h: &mut dyn Host, d: &Disk, state: &Path, rep: &mut Report) -> Exit {
    if !set_up(state) {
        rep.say("BackOtter isn't set up here yet, so the stick doesn't know this computer. After bko-backup setup, each backup writes it to the stick when it is plugged in.");
    } else if let Err(e) = cmd::stick_started(h, &named(d), rep) {
        if e.code != "no_checked_backup" {
            rep.say(&format!(
                "The stick starts a computer, but this computer's record isn't on it: {}. Then run: bko-backup stick",
                e.text
            ));
            return Exit::Partial;
        }
        rep.say("There is no checked backup yet. The next one writes this computer's record to the stick, if it is plugged in.");
    }
    rep.say("You can take the stick out. Try it once: start this computer from it.");
    Exit::Checked
}

#[cfg(test)]
mod tests {
    use super::super::fixture::{BadFat, Busy, Fixture, NEW_ID, STICK_B, StickKind, marker};
    use super::*;
    use bko_holt::fatfs::testimg::{dir, fat16, file};
    use bko_holt::testutil::TempDir;

    const NEED: u64 = 3 << 20;
    const SDB: &str = "/dev/sdb (Cruzer Blade, 0.0 GB, serial AA0001)";
    const SDC: &str = "/dev/sdc (Cruzer Blade, 0.0 GB, serial BB0001)";
    /// The drive of `config()`.
    const DRIVE: &str = "1b2c3d4e-0000-4000-8000-000000000001";

    fn code<T>(r: Result<T, Stop>) -> (i32, &'static str, String) {
        let e = r.err().expect("no stop");
        (e.exit as i32, e.code, e.text)
    }

    /// A FAT stick, sdb.
    fn fat() -> Fixture {
        Fixture::with_fat("sdb", "PHOTOS", &[file("a.jpg", "x")])
    }

    fn a_disk(fx: &Fixture, name: &str) -> Disk {
        let mut all = disks(fx.sys(), None);
        all.retain(|d| d.name == name);
        all.remove(0)
    }

    fn why(fx: &Fixture) -> Option<String> {
        why_not(fx, &a_disk(fx, "sdb"), NEED)
    }

    /// Something of KIND, with UUID and LABEL.
    fn holds(kind: &str, uuid: Option<&str>, label: Option<&str>) -> On {
        On {
            dev: "/dev/sdb1".into(),
            bytes: 512,
            found: Some(vec![(
                kind.into(),
                uuid.map(Into::into),
                label.map(Into::into),
            )]),
        }
    }

    fn config() -> Config {
        Config::parse(&crate::config::tests::minimal()).unwrap()
    }

    /// `needed` for sdb, with what is really on it.
    fn needed_now(fx: &mut Fixture, config: Option<&Config>) -> Result<(), Stop> {
        let d = a_disk(fx, "sdb");
        let marker = marker_of(fx, &d);
        needed(fx, &d, &on_it(fx.sys(), &d), &marker, config)
    }

    #[test]
    fn the_right_image_by_its_entry() {
        let entry = |kind: &str, platform: &str, arch: &str, size| Entry {
            kind: kind.into(),
            platform: platform.into(),
            arch: arch.into(),
            version: "0.4.0".into(),
            name: "NAME".into(),
            size,
            sha256: String::new(),
            url: String::new(),
        };
        assert_eq!(
            right_image(&entry("image", "linux", "amd64", LEAST), "amd64").ok(),
            Some(())
        );
        for (kind, platform, arch, size, what) in [
            (
                "deb",
                "linux",
                "amd64",
                LEAST,
                "of kind deb for linux, amd64",
            ),
            (
                "image",
                "freebsd",
                "amd64",
                LEAST,
                "of kind image for freebsd, amd64",
            ),
            (
                "image",
                "linux",
                "arm64",
                LEAST,
                "of kind image for linux, arm64",
            ),
            ("image", "linux", "amd64", LEAST - 1, "only 2097151 bytes"),
        ] {
            let text =
                format!("NAME is {what}, not a rescue image for this computer (linux, amd64)");
            let stop = code(right_image(&entry(kind, platform, arch, size), "amd64"));
            assert_eq!(stop, (3, "wrong_image", text));
        }
        assert!(["amd64", "arm64"].contains(&arch()));
    }

    #[test]
    fn why_a_disk_cant_be_written() {
        assert_eq!(why(&fat()), None);
        for (what, text, want) in [
            (
                "ro",
                "1",
                "it is read-only: a stick may have a switch for that",
            ),
            ("size", "4096", "it is too small: the image needs 0.0 GB"),
            (
                "queue/logical_block_size",
                "4096",
                "it has sectors of 4096 bytes, and the image needs 512",
            ),
        ] {
            let fx = fat();
            fx.tree.file(&format!("/sys/block/sdb/{what}"), text);
            assert_eq!(why(&fx).as_deref(), Some(want));
        }
        let fx = fat();
        fx.tree
            .file("/sys/block/sdb/queue/logical_block_size", "512\n");
        fx.tree.file("/sys/block/sdb/ro", "0\n");
        assert_eq!(why(&fx), None);
        assert_eq!(
            why_not(&fx, &a_disk(&fx, "sdb"), 37 << 20).as_deref(),
            Some("it is too small: the image needs 0.0 GB")
        );
    }

    #[test]
    fn a_desktops_mount_alone_is_no_reason() {
        let in_use = |at: &str| format!("it is in use (/dev/sdb1 is mounted at {at})");
        for (at, taken_away) in [
            ("/media/anna/PHOTOS", true),
            ("/run/media/anna/PHOTOS", true),
            ("/srv", false),
            ("/", false),
            ("/media", false),
            ("/mnt/media/x", false),
        ] {
            for table in ["self", "1"] {
                let mut fx = fat();
                fx.mounted_at(table, "sdb", 1, at);
                let want = (!taken_away).then(|| in_use(at));
                assert_eq!(why(&fx), want, "{at} {table}");
            }
        }
        // Two places: the one that isn't the desktop's is told.
        let mut fx = fat();
        fx.mounted_at("self", "sdb", 1, "/media/a");
        fx.mounted_at("self", "sdb", 1, "/srv");
        assert_eq!(why(&fx), Some(in_use("/srv")));

        for (busy, want) in [
            (Busy::Mounted, None),
            (Busy::SystemMounted, None),
            (Busy::Claimed, None),
            // (Only this tool mounts there, and it has one mount at a time.)
            (Busy::Own, None),
            (
                Busy::Holder,
                Some("it is in use (/dev/sdb3 is held by dm-3)"),
            ),
            (Busy::Swap, Some("it is in use (/dev/sdb2 is swap in use)")),
            (
                Busy::Zfs,
                Some("it is in use (/dev/sdb2 is part of a ZFS pool)"),
            ),
        ] {
            let mut fx = Fixture::with_stick("sdb", StickKind::Usb);
            fx.busy("sdb", busy);
            assert_eq!(why(&fx).as_deref(), want, "{busy:?}");
            // The desktop's mount beside it changes nothing.
            fx.busy("sdb", Busy::Mounted);
            assert_eq!(why(&fx).as_deref(), want, "{busy:?}");
        }
    }

    #[test]
    fn named_in_fstab_or_crypttab() {
        let mut fx = fat();
        let links = [
            ("/dev/disk/by-uuid/AB-12", "/dev/sdb1"),
            ("/dev/disk/by-label/MY\\x20KEY", "/dev/sdb1"),
            ("/dev/disk/by-partuuid/p-1", "/dev/sdb1"),
            ("/dev/disk/by-partlabel/key", "/dev/sdb1"),
            ("/dev/disk/by-id/usb-Cruzer", "/dev/sdb"),
            ("/dev/disk/by-uuid/root", "/dev/nvme0n1p1"),
            ("/dev/disk/by-uuid/long", "/dev/sdb12"),
        ];
        fx.links = links.map(|(a, b)| (a.into(), b.into())).into();
        let says = |table: &str| {
            format!(
                "{table} names it, so this system may need it. If not, take that line out first"
            )
        };
        for (line, named) in [
            ("UUID=AB-12 /boot vfat noauto 0 0", true),
            ("  UUID=\"AB-12\"\t/boot vfat noauto 0 0", true),
            ("LABEL=MY\\040KEY /key vfat noauto 0 0", true),
            ("PARTUUID=p-1 /key vfat noauto 0 0", true),
            ("PARTLABEL='key' /key vfat noauto 0 0", true),
            ("/dev/disk/by-id/usb-Cruzer /key vfat noauto 0 0", true),
            // crypttab's key files: Debian's form, and systemd's.
            ("root UUID=x /dev/disk/by-uuid/AB-12:/root.key luks", true),
            (
                "root UUID=x /root.key:UUID=AB-12 luks,keyfile-timeout=9",
                true,
            ),
            ("root UUID=x UUID=AB-12:/root.key luks", true),
            ("# UUID=AB-12 /boot vfat noauto 0 0", false),
            ("UUID=root / ext4 defaults 0 1", false),
            ("UUID=long /srv ext4 defaults 0 1", false),
            ("UUID=none /srv ext4 defaults 0 1", false),
            ("/dev/sdb1 /media/usb0 auto noauto 0 0", false),
            ("tmpfs /tmp tmpfs size=1G 0 0", false),
        ] {
            for table in ["/etc/fstab", "/etc/crypttab"] {
                fx.tree.file("/etc/fstab", "").file("/etc/crypttab", "");
                fx.tree.file(table, format!("# a table\n{line}\n"));
                assert_eq!(why(&fx), named.then(|| says(table)), "{line}");
            }
        }
    }

    /// The disk chosen, and the lines on others.
    fn chosen(fx: &Fixture, device: Option<&str>) -> Result<(String, Vec<String>), Stop> {
        choose(fx, device, NEED).map(|(d, alone)| (d.name, alone))
    }

    #[test]
    fn one_stick_or_none() {
        assert_eq!(chosen(&fat(), None).unwrap(), ("sdb".into(), vec![]));

        // Not removable: named only.
        let mut fx = fat();
        fx.set_removable("sdb", false);
        let text = format!(
            "no USB stick was found, but these USB disks: {SDB}. To erase one, name it: --device /dev/X"
        );
        assert_eq!(code(chosen(&fx, None)), (2, "name_the_disk", text));
        assert_eq!(chosen(&fx, Some("/dev/sdb")).unwrap().0, "sdb");

        // Two; then one of them is refused, or a hard disk.
        let mut fx = fat();
        fx.add_stick("sdc", StickKind::Usb, None);
        let hard = format!("Left alone: {SDC} (a USB hard disk: name it with --device)");
        assert_eq!(chosen(&fx, None).unwrap(), ("sdb".into(), vec![hard]));
        fx.set_removable("sdc", true);
        let text = format!(
            "2 USB sticks are plugged in: {SDB}; {SDC}. Take the others out, or name one: --device /dev/X"
        );
        assert_eq!(code(chosen(&fx, None)), (2, "several_disks", text));
        // (The person named it: no word of the other.)
        assert_eq!(
            chosen(&fx, Some("/dev/sdc")).unwrap(),
            ("sdc".into(), vec![])
        );
        fx.busy("sdc", Busy::Swap);
        let left = format!("Left alone: {SDC} (it is in use (/dev/sdc2 is swap in use))");
        assert_eq!(chosen(&fx, None).unwrap(), ("sdb".into(), vec![left]));

        // None passes.
        fx.tree.file("/sys/block/sdb/ro", "1\n");
        let both = format!(
            "{SDB} can't be used: it is read-only: a stick may have a switch for that; {SDC} can't be used: it is in use (/dev/sdc2 is swap in use)"
        );
        assert_eq!(code(chosen(&fx, None)), (3, "disk_refused", both));
        let one = format!("{SDC} can't be used: it is in use (/dev/sdc2 is swap in use)");
        assert_eq!(
            code(chosen(&fx, Some("/dev/sdc"))),
            (3, "disk_refused", one)
        );
    }

    #[test]
    fn disks_that_are_no_stick() {
        let none = (4, "no_disk", "no USB stick is plugged in".to_string());
        // `removable` alone is no stick: an internal disk on a hot-plug port says it too.
        for kind in [StickKind::Removable, StickKind::Fixed, StickKind::Loop] {
            let fx = Fixture::with_stick("sdb", kind);
            assert_eq!(code(chosen(&fx, None)), none, "{kind:?}");
        }
        for kind in [StickKind::Removable, StickKind::Fixed] {
            let fx = Fixture::with_stick("sdb", kind);
            let text = format!("{SDB} isn't on USB: this command never erases such a disk");
            assert_eq!(code(chosen(&fx, Some("/dev/sdb"))), (3, "fixed_disk", text));
        }
        // A CD drive, a floppy drive, a card reader with no card.
        for name in ["sr0", "fd0", "sdb"] {
            let mut fx = Fixture::with_stick(name, StickKind::Usb);
            fx.set_removable(name, true);
            if name == "sdb" {
                fx.tree.file("/sys/block/sdb/size", "0\n");
            }
            assert_eq!(code(chosen(&fx, None)), none, "{name}");
        }

        let mut fx = fat();
        fx.links
            .insert("/dev/disk/by-id/usb".into(), "/dev/sdb".into());
        assert_eq!(chosen(&fx, Some("/dev/disk/by-id/usb")).unwrap().0, "sdb");
        for (device, text) in [
            (
                "/dev/sdb1",
                "/dev/sdb1 is a partition: name its disk, /dev/sdb",
            ),
            ("/dev/sdx", "/dev/sdx isn't a disk here"),
            ("/dev/disk/by-id/no", "/dev/disk/by-id/no isn't a disk here"),
        ] {
            assert_eq!(
                code(chosen(&fx, Some(device))),
                (2, "no_such_disk", text.into())
            );
        }
    }

    #[test]
    fn the_backup_drive_is_never_erased() {
        let config = config();
        let its = format!("{SDB} is the backup drive of this computer: it is never erased here");
        let none = Ok(None);
        let mut fx = fat();
        let d = a_disk(&fx, "sdb");
        // By the UUID read off it, then by the link alone.
        let on = [holds("ext4", Some(&DRIVE.to_uppercase()), None)];
        let stop = needed(&fx, &d, &on, &none, Some(&config));
        assert_eq!(code(stop), (3, "backup_drive", its.clone()));
        assert!(needed(&fx, &d, &on, &none, None).is_ok());
        let link = format!("/dev/disk/by-uuid/{DRIVE}");
        for dev in ["/dev/sdb1", "/dev/sdb"] {
            fx.links.insert(link.clone(), dev.into());
            assert_eq!(
                code(needed_now(&mut fx, Some(&config))),
                (3, "backup_drive", its.clone())
            );
        }

        // Not found: what can't be looked into may be it.
        let maybe = |what: &str| {
            format!(
                "{SDB} holds something that BackOtter can't look into ({what}), and the backup drive isn't found: this may be it. Open that volume, or plug the backup drive in, then run this again"
            )
        };
        let mut unread = holds("ext4", None, None);
        unread.found = None;
        let locked = |kind: &str| holds(kind, None, None);
        for (on, what) in [
            (locked("crypto_LUKS"), "crypto_LUKS"),
            (locked("LVM2_member"), "LVM2_member"),
            (locked("linux_raid_member"), "linux_raid_member"),
            (locked("bcache"), "bcache"),
            (unread, "/dev/sdb1 can't be read"),
        ] {
            let on = [on];
            fx.links.clear();
            let stop = needed(&fx, &d, &on, &none, Some(&config));
            assert_eq!(code(stop), (3, "maybe_backup_drive", maybe(what)));
            // It is another disk; or none is known.
            fx.links.insert(link.clone(), "/dev/sdz1".into());
            assert!(needed(&fx, &d, &on, &none, Some(&config)).is_ok());
            fx.links.clear();
            assert!(needed(&fx, &d, &on, &none, None).is_ok());
        }
        let on = [holds("ext4", None, None)];
        assert!(needed(&fx, &d, &on, &none, Some(&config)).is_ok());
        let on = [holds("zfs_member", None, None)];
        let text = format!("{SDB} can't be used: /dev/sdb1 is part of a ZFS pool");
        assert_eq!(
            code(needed(&fx, &d, &on, &none, None)),
            (3, "disk_refused", text)
        );
    }

    fn has_backups(at: &str) -> (i32, &'static str, String) {
        let text = format!(
            "{SDB} holds backups ({at}), or may hold some: this command never erases them. Use another stick"
        );
        (3, "has_backups", text)
    }

    #[test]
    fn backups_are_never_erased() {
        let store = [dir("backotter", vec![file("store.json", "{}")])];
        // A backup drive's label or name; its folder, on a FAT or where the desktop mounted it.
        let mut fx = Fixture::with_fat("sdb", "BKOBACKUP", &[]);
        assert_eq!(code(needed_now(&mut fx, None)), has_backups("/dev/sdb1"));
        let mut fx = fat();
        fx.tree.file(
            "/sys/block/sdb/sdb1/uevent",
            "PARTN=1\nPARTNAME=BKOBACKUP\n",
        );
        assert_eq!(code(needed_now(&mut fx, None)), has_backups("/dev/sdb1"));
        let mut fx = Fixture::with_fat("sdb", "DRIVE", &store);
        assert_eq!(code(needed_now(&mut fx, None)), has_backups("/dev/sdb1"));
        for root in ["", "/proc/1/root"] {
            let mut fx = fat();
            fx.mounted_at("1", "sdb", 1, "/media/m/D");
            assert!(needed_now(&mut fx, None).is_ok());
            fx.tree
                .file(&format!("{root}/media/m/D/backotter/store.json"), "{}");
            assert_eq!(code(needed_now(&mut fx, None)), has_backups("/media/m/D"));
        }

        // A partition after the image's own, whatever it holds.
        let mut fx = Fixture::with_stick("sdb", StickKind::Usb);
        assert!(needed_now(&mut fx, None).is_ok());
        fx.set_partition("sdb", 4, &[0; 4096]);
        assert_eq!(code(needed_now(&mut fx, None)), has_backups("/dev/sdb4"));
        fx.marker_text("/dev/sdb1", "{");
        assert_eq!(code(needed_now(&mut fx, None)), has_backups("/dev/sdb4"));
        // No marker, or another platform's (its settings may be on partition 4).
        fx.no_marker("/dev/sdb1");
        assert!(needed_now(&mut fx, None).is_ok());
        fx.marker_text("/dev/sdb1", &marker().replace("\"linux\"", "\"illumos\""));
        assert!(needed_now(&mut fx, None).is_ok());
    }

    #[test]
    fn files_that_cant_be_kept() {
        let state = TempDir::new("bko-backup-image");
        // Another platform's stick, and one whose marker can't be read.
        for text in [marker().replace("\"linux\"", "\"illumos\""), "{".into()] {
            let mut fx = Fixture::with_stick("sdb", StickKind::Usb);
            fx.marker_text("/dev/sdb1", &text);
            let d = a_disk(&fx, "sdb");
            let stop = code(look(&mut fx, d, state.path()));
            let text = format!(
                "{SDB} has BackOtter settings (/dev/sdb3), but isn't a Linux rescue stick that can be read here, so they can't be kept. Copy what you need. Then clear it yourself: wipefs -a /dev/sdb3"
            );
            assert_eq!(stop, (3, "other_backotter", text));
        }
        let mut fx = Fixture::with_stick("sdb", StickKind::Usb);
        fx.bad_fat("sdb", BadFat::NotFat);
        let d = a_disk(&fx, "sdb");
        let (exit, code, text) = code(look(&mut fx, d, state.path()));
        assert_eq!((exit, code), (3, "config_unreadable"));
        let start =
            format!("{SDB} is a BackOtter stick, but its settings (/dev/sdb3) can't be read: ");
        let end = ". Try bko-backup stick repair. If you need nothing on it, clear it yourself: wipefs -a /dev/sdb3 /dev/sdb";
        assert!(text.starts_with(&start) && text.ends_with(end), "{text}");
    }

    type Change = fn(&mut Fixture);

    /// A stick swapped for another between the question and the write.
    #[test]
    fn only_the_disk_of_the_question_is_held() {
        let state = TempDir::new("bko-backup-image");
        let seen = |fx: &mut Fixture| {
            let d = a_disk(fx, "sdb");
            look(fx, d, state.path()).unwrap()
        };
        let changed =
            format!("{SDB}: another disk, or changed, since the question. Nothing was erased");
        let mut fx = Fixture::with_stick("sdb", StickKind::Usb);
        fx.tree.file("/sys/block/sdb/diskseq", "9\n");
        let s = seen(&mut fx);
        assert!(hold(&mut fx, &s, NEED).is_ok());

        let changes: [(&str, Change); 12] = [
            // A backup drive's, say: the question didn't name it.
            ("one partition more", |fx| {
                fx.set_partition("sdb", 4, &fat16(8192, 7, "BKOBACKUP", &[]));
            }),
            ("a partition of another size", |fx| {
                fx.resize_config_partition("sdb", 32760);
            }),
            ("another diskseq", |fx| {
                fx.tree.file("/sys/block/sdb/diskseq", "10\n");
            }),
            ("another size", |fx| {
                fx.tree.file("/sys/block/sdb/size", "36927\n");
            }),
            ("another model", |fx| {
                fx.tree.file("/sys/block/sdb/device/model", "Cruzer Edge\n");
            }),
            ("another serial", |fx| fx.set_serial("sdb", "ZZ")),
            ("another number", |fx| {
                fx.tree.file("/sys/block/sdb/dev", "8:48\n");
            }),
            ("not removable any more", |fx| fx.set_removable("sdb", true)),
            ("in use now", |fx| fx.busy("sdb", Busy::Swap)),
            ("gone", |fx| {
                fx.tree.file("/sys/block/sdb/dev", "");
                std::fs::remove_file(fx.tree.p("/sys/block/sdb/dev")).unwrap();
            }),
            ("other contents", |fx| {
                fx.set_partition("sdb", 2, &fat16(8192, 7, "OTHER", &[]));
            }),
            ("another stick of the same image", |fx| {
                fx.set_stick_id("sdb", Some(STICK_B));
            }),
        ];
        for (what, change) in changes {
            // At the question, in `unmount_for_all`, and in `take`.
            for when in 0..3 {
                let mut fx = Fixture::with_stick("sdb", StickKind::Usb);
                fx.tree.file("/sys/block/sdb/diskseq", "9\n");
                fx.busy("sdb", Busy::SystemMounted);
                let s = seen(&mut fx);
                match when {
                    0 => change(&mut fx),
                    1 => fx.at_close = Some(Box::new(change)),
                    _ => fx.at_take = Some(Box::new(change)),
                }
                let stop = code(hold(&mut fx, &s, NEED).map(drop));
                if (what, when) == ("in use now", 1) {
                    let text = format!("{SDB} is in use: mounted or held. Nothing was erased");
                    assert_eq!(stop, (3, "in_use", text));
                } else {
                    assert_eq!(stop, (3, "disk_changed", changed.clone()), "{what} {when}");
                }
            }
        }
    }

    /// Another rescue card in the reader, once the image is written: its own
    /// files stay as they are.
    #[test]
    fn no_files_go_onto_another_card() {
        let mut fx = Fixture::with_stick("sdb", StickKind::Usb);
        fx.tree.file("/sys/block/sdb/diskseq", "9\n");
        std::fs::write(fx.tree.p("/dev/sdb"), [7; 8192]).unwrap();
        let d = a_disk(&fx, "sdb");
        let taken = fx.take(&d).unwrap();
        let mut rep = Report::default();
        assert_eq!(files_back(&mut fx, &d, &taken, None, &mut rep), Ok(()));
        fx.tree.file("/sys/block/sdb/diskseq", "10\n");
        let why = "it was taken out, or another is in its place";
        let done = files_back(&mut fx, &d, &taken, None, &mut rep);
        assert_eq!(done, Err(why.into()));
    }

    #[test]
    fn the_desktops_mounts_go_first() {
        let state = TempDir::new("bko-backup-image");
        let mut fx = fat();
        for (table, at) in [("1", "/media/a"), ("self", "/media/a"), ("1", "/media/a/b")] {
            fx.mounted_at(table, "sdb", 1, at);
        }
        let d = a_disk(&fx, "sdb");
        let s = look(&mut fx, d, state.path()).unwrap();
        // One more, since the question: `take` finds it.
        fx.mounted_at("1", "sdb", 1, "/media/new");
        let text = format!("{SDB} is in use: mounted or held. Nothing was erased");
        assert_eq!(code(hold(&mut fx, &s, NEED).map(drop)), (3, "in_use", text));
        assert_eq!(fx.closed, ["/media/a/b", "/media/a"]);
        fx.unmount_for_all("/media/new").unwrap();
        fx.closed.clear();
        assert!(hold(&mut fx, &s, NEED).is_ok());
        assert_eq!(fx.closed, [""; 0], "they are gone");

        let mut fx = fat();
        fx.mounted_at("1", "sdb", 1, "/media/a");
        // (A tool's own full stop isn't said twice.)
        fx.close_fails = Some("busy.".into());
        let d = a_disk(&fx, "sdb");
        let s = look(&mut fx, d, state.path()).unwrap();
        let text = "/media/a couldn't be closed: busy. Close the windows and programs that use it, then run this again. Nothing was erased";
        let stop = code(hold(&mut fx, &s, NEED).map(drop));
        assert_eq!(stop, (3, "unmount_failed", text.into()));
    }

    #[test]
    fn what_a_failed_write_says() {
        let saved = Saved {
            dir: "/s/stick-saved".into(),
            disk: String::new(),
            time: String::new(),
            stick_id: NEW_ID.into(),
        };
        let empty = "The stick is erased and doesn't start a computer. Run the same command again.";
        let not = "The stick may still hold what was on it before. Don't give it away as empty. Run the same command again, or use another stick.";
        let files = " Its own files are saved in /s/stick-saved, and that run puts them back.";
        for (bad, code, why) in [
            (Bad::Stopped, "interrupted", "stopped."),
            (
                Bad::Write(512, "I/O error".into()),
                "write_failed",
                "the stick couldn't be written near byte 512: I/O error. If you pulled it out, plug it in again. If not, it may be worn out: try another.",
            ),
            (
                Bad::Compare("other bytes came back".into()),
                "compare_failed",
                "the stick doesn't give back what was written: other bytes came back. It is broken, or smaller than it says. Use another.",
            ),
            (
                Bad::Image("it is shorter than when it was checked".into()),
                "image_changed",
                "the image changed while it was read, or can't be read: it is shorter than when it was checked.",
            ),
        ] {
            let mut f = Failed { bad, empty: true };
            let e = torn(&f, None);
            assert_eq!(
                (e.exit, e.code, e.text),
                (Exit::Failed, code, format!("{why} {empty}"))
            );
            f.empty = false;
            assert_eq!(torn(&f, Some(&saved)).text, format!("{why} {not}{files}"));
        }
    }

    #[test]
    fn text_from_the_stick_is_made_harmless() {
        assert_eq!(shown("a\x1b[2Jb\n\u{202e}é 日"), "a?[2Jb??é 日");
    }

    #[test]
    fn what_cant_be_looked_into() {
        let mut fx = fat();
        let d = a_disk(&fx, "sdb");
        let what = |fx: &Fixture, d: &Disk, on: &On| closed(fx.sys(), d, on);
        for (kind, want) in [
            ("ext4", Some("ext4")),
            ("crypto_LUKS", Some("crypto_LUKS")),
            ("vfat", None),
            ("iso9660", None),
            ("swap", None),
        ] {
            let on = holds(kind, None, None);
            assert_eq!(what(&fx, &d, &on).as_deref(), want);
        }
        let mut on = holds("vfat", None, None);
        on.found = None;
        assert_eq!(what(&fx, &d, &on).as_deref(), Some("it can't be read"));
        // A FAT that says it is one, but can't be listed.
        fx.set_partition("sdb", 1, &[0; 4096]);
        let on = holds("vfat", None, None);
        assert_eq!(what(&fx, &d, &on).as_deref(), Some("vfat"));
        // Mounted: it is looked into there.
        fx.mounted_at("1", "sdb", 1, "/media/a");
        let d = a_disk(&fx, "sdb");
        assert_eq!(what(&fx, &d, &holds("ext4", None, None)), None);
    }

    /// A Mac's backup disk, say, or an encrypted one: not to be taken for empty.
    #[test]
    fn data_without_a_name_is_told() {
        let mut fx = fat();
        let told = |fx: &Fixture| {
            let d = a_disk(fx, "sdb");
            let on = on_it(fx.sys(), &d).into_iter();
            let on = on.filter_map(|o| Some((o.dev.clone(), closed(fx.sys(), &d, &o)?)));
            on.collect::<Vec<_>>()
        };
        let unknown = |dev: &str| vec![(dev.to_string(), "data it doesn't know".to_string())];
        let mut b = vec![0; 2 << 20];
        fx.set_partition("sdb", 1, &b);
        assert_eq!(told(&fx), []);
        b[(1 << 20) - 1] = 0x5a;
        fx.set_partition("sdb", 1, &b);
        assert_eq!(told(&fx), unknown("/dev/sdb1"));
        // The whole disk: its table when it has partitions, else data too.
        fx.set_partition("sdb", 1, &[0; 4096]);
        assert_eq!(told(&fx), []);
        fx.tree.file("/dev/sdb", &b);
        assert_eq!(told(&fx), []);
        fx.drop_partitions("sdb");
        assert_eq!(told(&fx), unknown("/dev/sdb"));
        fx.tree.file("/dev/sdb", [0; 4096]);
        assert_eq!(told(&fx), []);
    }
}
