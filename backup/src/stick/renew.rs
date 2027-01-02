//! `bko-backup stick update [--manifest FILE | --sha256 SUM] --serial SERIAL
//! IMAGE`: a stick's rescue system (partitions 1 to 3) replaced, its settings
//! kept, and its backups (partition 4) never written to (docs/design/
//! stick-update.md).
//!
//! The order is what makes it safe:
//!
//! 1. The stick, by its serial number, and what is on it (`scan`); the image
//!    (`Image::open`); whether the two fit.  The backups are mounted read-only
//!    and opened with the password (proof.rs).
//! 2. The question.  Only `UPDATE`, typed there, goes on.  The disk is taken for
//!    this program alone, and looked at again: the same, with the same on it.
//! 3. Its settings and tables saved on this computer (pending.rs), and the new
//!    partition 3 made there as a file (`prepare`).
//! 4. The writes (carry.rs), each through its guard.
//! 5. The backups' edges compared and the backups opened again.  Only then is the
//!    saved copy removed.
//!
//! Nothing is written to the stick before 4.  A run that was stopped in 4 or 5
//! is finished by the next one (`way`): it knows the stick by partition 4's
//! entry, its file system and the `stick_id` there.  What the backups were when
//! the first of these runs began is noted (`Began`), and each later one is
//! measured by that.
//!
//! Exits 0 updated; 1 failed or stopped; 2 no terminal, or a wrong command; 3
//! refused, nothing written; 4 busy, or no stick; 5 the rescue system is good,
//! but the backups couldn't be looked at again.

use super::carry::{Checked, NoFit, Plan, Reader, Torn, carry_out};
use super::find::{self, Disk, disks};
use super::gpt::{self, BACKUPS, BACKUPS_NAME, Copy, Entry, SECTOR, Table};
use super::image::{
    LEAST, arch, computers as machines_in_words, diskseq, right_image, same_disk, shown, stopped,
    unended, usage, why_not,
};
use super::kept::{self, Files, NotListed, is_linux};
use super::pending::{self, Began, Beside, Edges, Noted, Pending, Which};
use super::proof::{self, Computer, Known, Opener, Why};
use super::raw::{Bad, PIECE, Raw, Taken};
use super::{Media, SMALL_MAX, STICK_JSON, cmd, failed, iso, refused};
use crate::exit::{Exit, Stop};
use crate::release::{Here, check_open, checked};
use crate::run::report::Report;
use crate::run::{Host, Start};
use bko_holt::bytes::{ByteSource, FileSource, OffsetSource, sha256_hex};
use bko_holt::fatfs::Volume;
use bko_holt::load::shell_quote;
use bko_holt::probe::probe_all;
use bko_holt::stick::{Marker, marker_path, parse_marker};
use std::cell::RefCell;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

/// What `stick update` was asked.
#[derive(Debug, Default)]
pub struct Ask {
    /// None: only list the sticks.
    pub serial: Option<String>,
    pub image: Option<PathBuf>,
    /// The release's list; None: `latest.json` beside the image.
    pub manifest: Option<PathBuf>,
    /// The sum of an image that isn't signed.
    pub sha256: Option<String>,
}

const NOTHING: &str = "Nothing was written to the stick";
const MIB: u64 = 1 << 20;
/// The word that goes on without the stick's settings.
const WITHOUT: &str = "NOSETTINGS";
/// The word that puts back settings that were saved for a disk with another
/// serial number or size, or were set aside.
const WITH: &str = "SETTINGS";

// ---- The image

/// The new rescue image, checked.
struct Image {
    file: Checked,
    table: Table,
    marker: Marker,
    sum: String,
    /// Which one it is, for the question.
    words: String,
    signed: bool,
}

fn wrong_image(path: &Path, why: &str) -> Stop {
    let text = format!(
        "{} can't be put on the stick: {why}. {NOTHING}",
        path.display()
    );
    refused("wrong_image", text)
}

impl Image {
    /// The image at PATH, as ASK says it is to be trusted.
    ///
    /// # Errors
    ///
    /// It isn't to be, or is no rescue image for this computer.
    fn open<'a>(
        ask: &Ask,
        path: &Path,
        here: &dyn Fn() -> Result<Here<'a>, Stop>,
        stop: Option<&AtomicBool>,
        rep: &mut Report,
    ) -> Result<Self, Stop> {
        let at = path.display();
        if path.to_string_lossy().ends_with(".xz") {
            let text = format!(
                "{at} is packed: unpack it with xz -d, or get the plain one with backotter-get image"
            );
            return Err(refused("packed_image", text));
        }
        let (file, want, words) = if let Some(sum) = &ask.sha256 {
            let bad = |why: String| failed("bad_file", format!("{at}: {why}"));
            let file = std::fs::File::open(path).map_err(|e| bad(e.to_string()))?;
            let md = file.metadata().map_err(|e| bad(e.to_string()))?;
            if !md.is_file() || md.len() < LEAST {
                return Err(wrong_image(path, "it is no image file"));
            }
            rep.say(&format!("checking {at}"));
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            (file, sum.to_ascii_lowercase(), shown(&name))
        } else {
            let beside = path.with_file_name("latest.json");
            let list = ask.manifest.as_ref().unwrap_or(&beside);
            let release = checked(list, true, &here()?)?;
            rep.say(&format!("checking {at}"));
            let (file, entry) = check_open(&release, path)?;
            right_image(entry, arch())?;
            let words = format!("{} of {}", release.version(), release.date());
            (file, entry.sha256.clone(), words)
        };
        // Its pieces' sums too, so that what is written later is what was checked now.
        let (file, sum) = Checked::new(file, stop).map_err(|bad| match bad {
            Bad::Stopped => failed("interrupted", format!("stopped. {NOTHING}")),
            bad => failed("bad_file", format!("{at} can't be read: {bad:?}")),
        })?;
        if !sum.eq_ignore_ascii_case(&want) {
            let text = format!(
                "{at} isn't the file you mean: its SHA-256 sum is {sum}, not {want}. {NOTHING}"
            );
            return Err(failed("wrong_sum", text));
        }
        let signed = ask.sha256.is_none();
        if !signed {
            rep.say("This image isn't signed. Only its SHA-256 sum was checked, so use it only if you trust where that sum comes from.");
        }
        let (table, marker) = look_into(&file).map_err(|why| wrong_image(path, &why))?;
        Ok(Image {
            file,
            table,
            marker,
            sum,
            words,
            signed,
        })
    }

    fn boot(&self) -> Result<Vec<u8>, Stop> {
        let b = self.file.get(0, 512);
        b.map_err(|_| failed("image_changed", format!("the image changed. {NOTHING}")))
    }
}

/// The table and the marker of the image FILE: a Linux rescue image for this
/// computer.
fn look_into(file: &Checked) -> Result<(Table, Marker), String> {
    let table = gpt::of_image(file)?;
    let p1 = table.part(1).on(file);
    let small = |name| {
        let read = iso::read_file(&p1, &[".disk", name], 64 << 10);
        let b = read.map_err(|e| format!("its partition 1 can't be read: {e}"))?;
        let b = b.ok_or_else(|| format!("it has no .disk/{name}, so it is no BackOtter image"))?;
        String::from_utf8(b).map_err(|_| format!("its .disk/{name} isn't text"))
    };
    let marker = parse_marker(&small("backotter.json")?)
        .map_err(|e| format!("its marker is damaged: {e}"))?;
    if marker.platform.as_deref() != Some("linux") {
        let platform = marker.platform.as_deref().unwrap_or("an unknown system");
        return Err(format!("it is for {}, not Linux", shown(platform)));
    }
    let info = small("info")?;
    let its = info
        .split_whitespace()
        .find(|w| matches!(*w, "amd64" | "arm64"))
        .unwrap_or("an unknown processor");
    if its != arch() {
        return Err(format!("it is for {its}, and this computer is {}", arch()));
    }
    let p3 = table.part(3);
    if marker.number != 3 || marker.sectors * SECTOR != p3.end() - p3.start() {
        return Err("its settings partition isn't where its marker says".into());
    }
    find::config_on(&p3.on(file), &marker)
        .map_err(|e| format!("its settings partition {}", e.text))?;
    Ok((table, marker))
}

// ---- The stick

/// A stick's settings partition.
#[derive(Debug, PartialEq, Eq)]
enum Settings {
    There {
        files: Files,
        /// What is lost: names at its root, and the old tables' folder.
        others: Vec<String>,
        stick_id: Option<String>,
    },
    /// The table lists no partition 3: an update was stopped.
    Gone,
    /// Why it can't be read.
    Bad(String),
}

/// What is on a stick that has backups.
#[derive(Debug, PartialEq, Eq)]
struct Scan {
    tables: gpt::Both,
    /// The one in force.
    table: Table,
    boot: Vec<u8>,
    /// Partition 4's file system: its UUID.
    fs: String,
    /// The sums of partition 4's first and last MiB.
    ends: [String; 2],
    settings: Settings,
    /// When its rescue system was built, if that can be told.
    built: Option<String>,
}

impl Scan {
    fn backups(&self) -> Entry {
        self.table.part(BACKUPS)
    }

    /// Whether P was saved for a stick with these backups.
    fn is_of(&self, p: &Pending) -> bool {
        p.backups == self.backups() && p.fs == self.fs
    }

    /// Why the stick may not start a computer as it is, if it may not.
    fn stopped(&self) -> Option<&'static str> {
        // (The boot sector is written last.)
        let no_code = self.boot.iter().take(446).all(|b| *b == 0);
        match &self.tables.start {
            Err(_) => Some("its first partition table is damaged, or its update was stopped"),
            Ok(t) if no_code || !t.part(3).is_used() => {
                Some("its rescue system is incomplete, as an update was stopped")
            }
            Ok(_) => None,
        }
    }
}

/// The sums of the first and the last MiB of partition P on SRC.
fn ends(src: &dyn ByteSource, p: &Entry) -> Option<[String; 2]> {
    let size = p.end() - p.start();
    let n = usize::try_from(size.min(MIB)).ok()?;
    let sum = |at| src.read_exact_at(at, n).map(|b| sha256_hex(&b));
    Some([sum(p.start())?, sum(p.end() - n as u64)?])
}

/// The UUID of the btrfs on SRC, when it is labelled as the backups' is.
fn backups_fs(src: &dyn ByteSource) -> Option<String> {
    let all = probe_all(src);
    let ours = |c: &&bko_holt::probe::Content| {
        c.kind == "btrfs" && c.label.as_deref() == Some(BACKUPS_NAME)
    };
    all.iter().find(ours)?.uuid.clone()
}

/// What is on the stick SRC, D.
///
/// # Errors
///
/// Refused (3): this command can't update it.
fn scan(src: &dyn ByteSource, d: &Disk) -> Result<Scan, Stop> {
    let words = d.words();
    let no = |code, why: &str| refused(code, format!("{words}: {why}. {NOTHING}"));
    let tables = gpt::both(src);
    let first = gpt::copy(src, 1).ok();
    let has_backups = |c: &&Copy| c.table.part(BACKUPS).is_used();
    let moved = |c: &&Copy| c.other != src.size() / SECTOR - 1;
    if first
        .as_ref()
        .filter(has_backups)
        .is_some_and(|c| moved(&c))
    {
        return Err(no(
            "copied_stick",
            "its second partition table isn't at its end, where the first one should have it. So it was copied from a stick of another size, and this command can't update it. Update the stick that it was copied from, or make a new one with bko-backup stick write",
        ));
    }
    let Some(table) = tables.table().cloned() else {
        return Err(if first.as_ref().is_some_and(|c| has_backups(&c)) {
            no(
                "no_table",
                "its partition table isn't laid out as BackOtter does it, and there is no second one",
            )
        } else if hidden(src, src.size()) {
            no("hidden_backups", HIDDEN)
        } else {
            no(
                "no_table",
                "it has no partition table of a BackOtter stick for Linux. (A BSD stick can't be updated here.) To make a new stick, which erases all that is on it: bko-backup stick write",
            )
        });
    };
    // An image that was put over the stick with another tool has a good table of its own at the
    // start, without the backups, and leaves the old one at the end.
    if first.as_ref().is_some_and(|c| !has_backups(&c)) && table.part(BACKUPS).is_used()
        || tables.at_odds() && !table.part(BACKUPS).is_used()
    {
        return Err(no("hidden_backups", HIDDEN));
    }
    // (Also a good copy that isn't laid out as this program does it: Linux goes by it.)
    let last = gpt::copy(src, src.size() / SECTOR - 1).ok();
    let another = |c: &Copy| c.table.part(BACKUPS) != table.part(BACKUPS);
    if first.iter().chain(&last).any(another) {
        return Err(no(
            "tables_differ",
            "its two partition tables name different backups, so it isn't clear where they are",
        ));
    }
    if tables.is_odd() {
        return Err(no(
            "tables_differ",
            "its two partition tables differ in a way that no stopped update leaves, so it isn't clear which of them is right",
        ));
    }
    let p4 = table.part(BACKUPS);
    if !p4.is_used() {
        return Err(if hidden(src, src.size()) {
            no("hidden_backups", HIDDEN)
        } else {
            no(
                "no_backups",
                "it has no partition 4 with backups, so there is nothing to keep. Use bko-backup stick write, which erases the stick and keeps its settings",
            )
        });
    }
    if table.numbers().iter().any(|&n| n > BACKUPS) {
        return Err(no(
            "other_partitions",
            "it has partitions after number 4, which BackOtter didn't make",
        ));
    }
    let fs = backups_fs(&p4.on(src)).filter(|_| p4.name() == BACKUPS_NAME);
    let Some(fs) = fs else {
        return Err(no(
            "not_our_backups",
            "its partition 4 wasn't made by bko-stick-backup, or is damaged",
        ));
    };
    let unreadable = || no("unreadable", "its partition 4 can't be read");
    let p1 = table.part(1);
    let marker = p1.is_used().then(|| {
        let b = iso::read_file(&p1.on(src), &[".disk", "backotter.json"], 64 << 10);
        let text = String::from_utf8(b.ok()??).ok()?;
        parse_marker(&text).ok()
    });
    let marker = marker.flatten();
    if marker.as_ref().is_some_and(|m| !is_linux(m)) {
        return Err(no(
            "other_platform",
            "it is a stick for another system than Linux",
        ));
    }
    Ok(Scan {
        boot: src.read_exact_at(0, 512).ok_or_else(unreadable)?,
        ends: ends(src, &p4).ok_or_else(unreadable)?,
        settings: settings(src, &table.part(3), &words)?,
        built: marker.and_then(|m| m.built),
        fs,
        table,
        tables,
    })
}

const HIDDEN: &str = "it holds backups that its partition table doesn't list. Another image may have been written over it. This command could overwrite them. Copy what you need off it, or use another stick";

fn settings(src: &dyn ByteSource, p3: &Entry, words: &str) -> Result<Settings, Stop> {
    if !p3.is_used() {
        return Ok(Settings::Gone);
    }
    let p3 = p3.on(src);
    let read = || {
        let vol = Volume::open(&p3)?;
        let (files, mut others) =
            kept::listed(&vol)?.ok_or_else(|| "it has no folder backotter".to_string())?;
        if vol.find("backotter/stick-backup")?.is_some() {
            others.push("backotter/stick-backup".into());
        }
        Ok::<_, NotListed>((files, others, find::stick_id_on(&vol)))
    };
    match read() {
        Ok((files, others, stick_id)) => {
            kept::not_too_big(words, &files)?;
            Ok(Settings::There {
                files,
                others,
                stick_id,
            })
        }
        Err(NotListed::Unreadable(why)) => Ok(Settings::Bad(why)),
        // (The settings can be read: to go on without them would lose them for one name.)
        Err(NotListed::NotKept(why)) => Err(refused(
            "not_kept",
            format!(
                "{words}: in its settings partition, {why}. Rename it, or move it off the stick, then run this again. If that doesn't work, the partition may be damaged. {REPAIR} {NOTHING}"
            ),
        )),
    }
}

/// Whether there is a file system of backups on SRC below the byte END that no
/// table lists: bko-stick-backup starts one at a whole MiB, at most 9 GiB in.
fn hidden(src: &dyn ByteSource, end: u64) -> bool {
    let starts = (1..9 << 10).map(|n| n * MIB);
    let mut starts = starts.take_while(|at| at + MIB <= end);
    starts.any(|at| {
        // (Its first block is 64 KiB in, and its magic 64 bytes into that.)
        let magic = src.read_exact_at(at + (64 << 10) + 64, 8);
        let there = OffsetSource {
            inner: src,
            start: at,
            len: src.size() - at,
        };
        magic.is_some_and(|m| m == b"_BHRfS_M") && backups_fs(&there).is_some()
    })
}

/// D's bytes, as it has them now.
fn source(m: &dyn Media, d: &Disk) -> Result<FileSource, Stop> {
    let dev = format!("/dev/{}", d.name);
    // (A partition's device has a cache of its own.)
    for p in &d.parts {
        m.sys().flush(&format!("/dev/{}", p.name));
    }
    m.sys().flush(&dev);
    let src = m.sys().open_dev(&dev);
    src.ok_or_else(|| refused("unreadable", format!("{} can't be read", d.words())))
}

/// The name that the person gave the stick whose partition 3 is P3.
fn given_name(p3: &dyn ByteSource) -> Option<String> {
    let vol = Volume::open(p3).ok()?;
    let e = vol.find("backotter/settings.json").ok()??;
    let b = vol.read_file(&e, SMALL_MAX).ok()?;
    let doc = bko_holt::json::parse(std::str::from_utf8(&b).ok()?).ok()?;
    Some(shown(doc.get_str("name")?))
}

/// The disks on USB.
fn sticks(m: &dyn Media) -> Vec<Disk> {
    let mut all = disks(m.sys(), None);
    // (0 bytes: a card reader with no card.)
    all.retain(|d| d.usb && d.bytes > 0 && !d.name.starts_with("sr") && !d.name.starts_with("fd"));
    all
}

/// The two disks that have one serial number: refused, one of them must go.
fn twins(serial: &str, all: &[&Disk]) -> Stop {
    let words: Vec<String> = all.iter().map(|d| d.words()).collect();
    refused(
        "same_serial",
        format!(
            "{} disks have the serial number {}: {}. Take all but the right one out, then run this again. {NOTHING}",
            all.len(),
            shown(serial),
            words.join("; ")
        ),
    )
}

/// Lists the `BackOtter` sticks plugged in, and what to type.
///
/// # Errors
///
/// There is none, or two have one serial number.
fn list(m: &mut dyn Media, ask: &Ask, rep: &mut Report) -> Result<Exit, Stop> {
    let all = sticks(m);
    let mut lines = Vec::new();
    let mut with_backups: Vec<&Disk> = Vec::new();
    for d in &all {
        let Ok(src) = source(m, d) else { continue };
        let Some(table) = gpt::both(&src).table().cloned() else {
            continue;
        };
        let p4 = table.part(BACKUPS);
        let what = if p4.is_used() && p4.name() == BACKUPS_NAME {
            with_backups.push(d);
            if table.part(3).is_used() {
                "a BackOtter stick with backups"
            } else {
                "a BackOtter stick with backups, whose update was stopped"
            }
        } else if iso::read_file(
            &table.part(1).on(&src),
            &[".disk", "backotter.json"],
            64 << 10,
        )
        .is_ok_and(|b| b.is_some())
        {
            "a BackOtter stick without backups: use bko-backup stick write"
        } else {
            continue;
        };
        let name = given_name(&table.part(3).on(&src));
        let name = name.map_or(String::new(), |n| format!(", named \"{n}\""));
        lines.push(format!("{}{name}: {what}", shown(&d.words())));
    }
    if lines.is_empty() {
        let text = "no BackOtter stick for Linux is plugged in";
        return Err(Stop::new(Exit::Deferred, "no_disk", text));
    }
    for line in &lines {
        rep.say(line);
    }
    for d in &with_backups {
        let Some(serial) = &d.serial else {
            rep.say(&format!(
                "{} has no serial number, so it can't be updated here.",
                shown(&d.words())
            ));
            continue;
        };
        let same: Vec<&Disk> = all.iter().filter(|o| o.serial == d.serial).collect();
        if same.len() > 1 {
            return Err(twins(serial, &same));
        }
        let trust = match (&ask.manifest, &ask.sha256) {
            (Some(p), _) => format!("--manifest {} ", quoted(p)),
            (_, Some(sum)) => format!("--sha256 {} ", shell_quote(sum)),
            _ => String::new(),
        };
        let image = ask.image.as_deref().map_or("IMAGE".into(), quoted);
        rep.say(&format!(
            "To update it: sudo bko-backup stick update {trust}--serial {} {image}",
            shell_quote(&shown(serial))
        ));
    }
    Ok(Exit::Checked)
}

/// P as it is typed in a shell.
fn quoted(p: &Path) -> String {
    shell_quote(&p.display().to_string())
}

/// The disk with the serial number SERIAL, which can be updated as far as can
/// be told without reading it.
fn chosen(m: &mut dyn Media, serial: &str) -> Result<Disk, Stop> {
    let all = disks(m.sys(), None);
    let its: Vec<&Disk> = all
        .iter()
        .filter(|d| d.serial.as_deref() == Some(serial))
        .collect();
    let d = match its[..] {
        [] => {
            let text = format!(
                "no disk with the serial number {} is plugged in. Without --serial, this command lists the sticks",
                shown(serial)
            );
            return Err(Stop::new(Exit::Deferred, "no_disk", text));
        }
        [d] => d.clone(),
        ref several => return Err(twins(serial, several)),
    };
    let cant = |code, why: &str| {
        let text = format!("{} can't be updated: {why}. {NOTHING}", d.words());
        refused(code, text)
    };
    // DECISION(stick-update-usb-only): only a disk on USB, as `stick write`. Alternative: cards in
    // a built-in reader too. Default, not asked.
    if !d.usb {
        return Err(cant("fixed_disk", "it isn't on USB"));
    }
    // DECISION(stick-update-mounted): a stick that is mounted anywhere is refused; this command
    // takes no mount away. Alternative: take away the desktop's, as `stick write` does after its
    // question. The design says that such a stick isn't taken.
    if !d.in_use.is_empty() {
        let why = format!(
            "it is in use ({}). Close the windows and programs that use it, and unmount its partitions (not with \"eject\", which switches the stick off)",
            d.in_use.join("; ")
        );
        return Err(cant("in_use", &why));
    }
    if let Some(why) = why_not(m, &d, 0) {
        return Err(cant("disk_refused", &why));
    }
    // A use that no table shows.
    m.claim(&format!("/dev/{}", d.name), &d.devno)
        .map_err(|why| cant("in_use", &format!("it {}", unended(&why))))?;
    Ok(d)
}

// ---- What is to be done

/// How the stick gets its settings back.
enum Way {
    /// It has them: they are saved first.  The copy an earlier run left, if any.
    Fresh(Option<Pending>),
    /// An update was stopped, and this computer has them.
    Resume(Pending),
    /// They are lost: why; and the copy an earlier run left, which hasn't them
    /// either.
    Without(String, Option<Pending>),
    /// The rescue system is complete; only the proof is missing.
    Prove(Pending),
}

impl Way {
    /// What an earlier run left here.
    fn earlier(&self) -> Option<&Pending> {
        match self {
            Way::Fresh(p) | Way::Without(_, p) => p.as_ref(),
            Way::Resume(p) | Way::Prove(p) => Some(p),
        }
    }
}

/// The way for the stick S of SEEN, whose backups name the stick ID.  PENDING:
/// what an earlier run left here.  WHOLE: the stick is as that run wanted it.
/// OTHERS: what else this computer has of such a stick, in words.
fn way(
    seen: &Scan,
    id: &str,
    pending: Option<Pending>,
    whole: bool,
    others: Option<&str>,
    d: &Disk,
) -> Result<Way, Stop> {
    let words = d.words();
    let also = others.map(|o| format!(" {o}")).unwrap_or_default();
    if let Some(p) = &pending
        && !seen.is_of(p)
    {
        return Err(refused(
            "other_saved",
            format!(
                "{words}: this computer has saved settings for a stick with the same ID, but with other backups. They are in {}. Move that folder away if you don't need them. {NOTHING}",
                p.dir.display()
            ),
        ));
    }
    match (&seen.settings, pending) {
        (Settings::There { stick_id, .. }, pending) => {
            // DECISION(stick-update-no-id): settings that name no stick, or none that can be read,
            // get the ID that the backups name. `stick repair` can leave them so. Alternative:
            // refuse. Asked for by the review of this command.
            if let Some(other) = stick_id.as_ref().filter(|other| *other != id) {
                return Err(refused(
                    "other_stick_id",
                    format!(
                        "{words}: its settings name the stick {other}, and its backups name the stick {id}. They don't belong together. {NOTHING}"
                    ),
                ));
            }
            Ok(match pending {
                Some(p) if whole => Way::Prove(p),
                pending => Way::Fresh(pending),
            })
        }
        (Settings::Gone, Some(p)) if p.settings => Ok(Way::Resume(p)),
        (Settings::Gone, Some(p)) => Ok(Way::Without(
            format!(
                "An earlier run went on without this stick's settings, on {}.{also}",
                p.time
            ),
            Some(p),
        )),
        (Settings::Gone, None) => Ok(Way::Without(
            match others {
                None => "An update of this stick was stopped, and this computer has no copy of its settings. If it was started on another computer, finish it there: that one has them.".into(),
                Some(others) => format!(
                    "An update of this stick was stopped. {others} If it was started on another computer, finish it there: that one has them."
                ),
            },
            None,
        )),
        // The stick isn't a stopped one: it may have been used since, and have newer settings.
        (Settings::Bad(why), Some(p)) if p.settings => Err(refused(
            "settings_unreadable",
            format!(
                "{words}: its settings can't be read: {why}. This computer has older ones, which an update that wasn't finished saved on {}. They may lack what was changed since, so they aren't used. {REPAIR} To go on without the stick's settings, move the older ones away first, and keep them: {}. {NOTHING}",
                p.time,
                p.dir.display()
            ),
        )),
        (Settings::Bad(why), earlier) => Ok(Way::Without(
            format!("They can't be read: {why}. {REPAIR}{also}"),
            earlier,
        )),
    }
}

/// The copy B, for a person.
fn copy_in_words(b: &Beside) -> String {
    let dir = b.dir.display();
    match &b.pending {
        Some(p) => format!("{dir}, saved on {} from {}", p.time, shown(&p.disk)),
        None => format!("{dir}, whose note can't be read"),
    }
}

/// What this computer has beside the stick's own copy, ALL of it that has, or
/// may have, settings, in words.  Those that FIT can take the own one's place,
/// which is the folder OWN.
fn others_in_words(all: &[Beside], own: &Path, fit: &dyn Fn(&Beside) -> bool) -> Option<String> {
    let has = |b: &&Beside| b.pending.as_ref().is_none_or(|p| p.settings);
    let (fits, rest): (Vec<&Beside>, Vec<&Beside>) = all.iter().filter(has).partition(|b| fit(b));
    let list = |all: &[&Beside]| {
        let all: Vec<String> = all.iter().map(|b| copy_in_words(b)).collect();
        all.join("; ")
    };
    let mut text = Vec::new();
    if !fits.is_empty() {
        text.push(format!(
            "This computer has saved settings that may be its: {}. To use them, stop here, and give that folder the name {}. If there is a folder with that name, move it away first.",
            list(&fits),
            own.display()
        ));
    }
    if !rest.is_empty() {
        text.push(format!(
            "This computer has saved settings of a stick with the same ID, which can't be put back on this one as it is now: {}.",
            list(&rest)
        ));
    }
    (!text.is_empty()).then(|| text.join(" "))
}

/// What may help settings that can't be read.  (`stick repair` mends the FAT, or
/// asks for YES and makes it anew, empty.)
const REPAIR: &str = "You can first try bko-backup stick repair, which may mend them. If it asks for YES to make the partition again, stop there: that removes every file on it.";

/// The GUIDs for partitions 1 to 3: the stick's own, else those noted before,
/// else new ones.
fn guids(m: &mut dyn Media, table: &Table, p: Option<&Pending>) -> Result<[[u8; 16]; 3], Stop> {
    let mut all = [[0; 16]; 3];
    for (n, guid) in (1..).zip(&mut all) {
        let old = table.part(n);
        *guid = match p {
            _ if old.is_used() => old.guid(),
            Some(p) => p.guids[n - 1],
            None => {
                let new = m.new_uuid().ok().and_then(|id| gpt::guid_of(&id));
                new.ok_or_else(|| failed("random", "no new ID could be made"))?
            }
        };
    }
    Ok(all)
}

fn plan(d: &Disk, seen: &Scan, image: &Image, guids: &[[u8; 16]; 3]) -> Result<Plan, Stop> {
    let plan = Plan::new(
        d.bytes / SECTOR,
        &seen.table,
        &image.table,
        guids,
        image.boot()?,
    );
    plan.map_err(|why| match why {
        NoFit::Room(bytes) => refused(
            "no_room",
            format!(
                "{}: the new rescue system doesn't fit before the backups: {} MiB are missing. Make a new stick from this image, which keeps 5 GiB free for the rescue system, and go on with your backups there. Keep this stick as long as you need its backups: it still restores them. {NOTHING}",
                d.words(),
                bytes.div_ceil(MIB)
            ),
        ),
        NoFit::Table => refused(
            "no_room",
            format!(
                "{}: its partition table has no room for the new rescue system. {NOTHING}",
                d.words()
            ),
        ),
    })
}

/// Whether this computer's disk has room for what is saved.
fn room(m: &dyn Media, state: &Path, need: u64) -> Result<(), Stop> {
    let there = state.ancestors().find(|p| p.exists());
    let free = there.and_then(|p| m.free(p));
    // (A margin, for folders and a log that grows meanwhile.)
    let need = need + 32 * MIB;
    match free {
        Some(free) if free < need => Err(refused(
            "pc_full",
            format!(
                "{} needs {} MiB free for the stick's settings, and has {}. {NOTHING}",
                state.display(),
                need.div_ceil(MIB),
                free / MIB
            ),
        )),
        _ => Ok(()),
    }
}

// ---- The question

/// What was found out before the question.
struct Seen {
    disk: Disk,
    seq: Option<String>,
    /// This computer's folder for such things.
    state: PathBuf,
    scan: Scan,
    stick_id: String,
    way: Way,
    plan: Plan,
    computers: Vec<Computer>,
    known: Vec<Known>,
    /// What the backups were when the first run began that isn't finished.
    began: Began,
    /// Why they weren't that any more, before this run wrote anything.
    changed: Option<String>,
    /// The copies for other serial numbers or sizes that tell such a thing too.
    told_by: Vec<Pending>,
    /// Copies that were set aside, in words.
    aside: Vec<String>,
    /// The folder whose settings the person chose for this stick.
    from: Option<PathBuf>,
}

impl Seen {
    fn which(&self) -> Which {
        which(&self.disk, &self.stick_id)
    }
}

/// The disk D, whose backups name the stick `STICK_ID`.
fn which(d: &Disk, stick_id: &str) -> Which {
    Which {
        stick_id: stick_id.into(),
        serial: d.serial.clone().unwrap_or_default(),
        bytes: d.bytes,
    }
}

/// The day of an image's `built`.
fn day(built: Option<&str>) -> &str {
    built.map_or("unknown date", |b| b.get(..10).unwrap_or(b))
}

fn question(s: &Seen, image: &Image) -> String {
    let mut lines = vec![
        format!(
            "This stick's rescue system will be replaced: {}",
            shown(&s.disk.words())
        ),
        "Its backups are kept, and not written to:".into(),
    ];
    if s.computers.is_empty() {
        lines.push("  there are none on it yet".into());
    }
    for (c, known) in s.computers.iter().zip(&s.known) {
        let newest = match &c.newest {
            Some(newest) => format!("newest backup {newest}"),
            None => "its newest backup isn't listed".into(),
        };
        let open = match known {
            Known::Open(..) => "opened with the password",
            Known::Skipped => "NOT opened, as no password was given",
        };
        lines.push(format!("  {}: {newest}; {open}", c.name));
    }
    let (old, new) = (s.scan.built.as_deref(), image.marker.built.as_deref());
    lines.push(format!(
        "The rescue system on it now: {}",
        match (&s.scan.settings, old) {
            (Settings::Gone, _) => "incomplete, as an update was stopped".into(),
            (_, None) => "unknown, or damaged".into(),
            (_, Some(old)) => format!("built {}", shown(day(Some(old)))),
        }
    ));
    lines.push(format!(
        "The new one: {}, built {}, {}",
        image.words,
        shown(day(new)),
        if image.signed {
            "signed by BackOtter"
        } else {
            "NOT signed"
        }
    ));
    // (Both as `2027-01-02T10:00:00Z`.)
    if let (Some(old), Some(new)) = (old, new)
        && new < old
    {
        lines.push("WARNING: the new one is OLDER than the one on the stick.".into());
    }
    if let Some(why) = &s.changed {
        lines.push(format!(
            "WARNING: some of its backups changed since its update began: {why}. This run finishes the rescue system, and then ends with an error."
        ));
    }
    match &s.way {
        Way::Fresh(_) => {
            if let Settings::There {
                files,
                others,
                stick_id,
            } = &s.scan.settings
            {
                let n = kept::machines(files.iter().map(|(p, _)| p.as_str()));
                lines.push(format!(
                    "Kept from its settings partition: the folder backotter, with the settings, the keys and the records of {}.",
                    machines_in_words(n)
                ));
                if !others.is_empty() {
                    let names: Vec<String> = others.iter().map(|n| shown(n)).collect();
                    lines.push(format!(
                        "LOST from its settings partition: {}",
                        names.join(", ")
                    ));
                }
                if stick_id.is_none() {
                    lines.push(
                        "Its settings don't name the stick's ID, so it gets the one that its backups name.".into(),
                    );
                }
            }
        }
        Way::Resume(p) => {
            lines.push(format!(
                "An update of it was stopped. Its settings, saved here on {}, are put back.",
                p.time
            ));
            if !s.aside.is_empty() {
                lines.push(format!(
                    "WARNING: this computer also has: {}. If another stick has the same serial number and size, those may be this one's. To use them, stop here, move the folder {} away, and give the other one that name.",
                    s.aside.join("; "),
                    pending::place(&s.state, &s.which()).display()
                ));
            }
        }
        Way::Without(..) => lines.push("Its settings are LOST: it gets new ones.".into()),
        Way::Prove(_) => {}
    }
    lines.push("Until this is finished, the stick may not start a computer. If it is stopped, run the same command again.".into());
    lines.push("Type UPDATE to go on. Anything else stops: ".into());
    lines.join("\n")
}

// ---- The work

/// The new partition 3, made in P's folder: the image's, with P's files and
/// `stick_id`, and checked with bko-holt's FAT reader.
fn prepare(m: &mut dyn Media, image: &Image, p: &Pending) -> Result<Checked, String> {
    use std::io::Write as _;
    let part = image.table.part(3);
    let path = p.config();
    super::write::gone(&path).map_err(|e| e.to_string())?;
    kept::new_file(&path, b"").map_err(|e| e.to_string())?;
    let mut file = std::fs::File::options()
        .append(true)
        .open(&path)
        .map_err(|e| e.to_string())?;
    let mut at = part.start();
    while at < part.end() {
        let n = usize::try_from((part.end() - at).min(4 * MIB)).unwrap_or(1 << 20);
        let b = image
            .file
            .get(at, n)
            .map_err(|_| "the image changed while it was read".to_string())?;
        file.write_all(&b).map_err(|e| e.to_string())?;
        at += n as u64;
    }
    file.sync_all().map_err(|e| e.to_string())?;
    drop(file);

    let files = p.files()?;
    let mounted = m.mount_file(&path)?;
    let fill = || {
        for f in &files {
            let to = mounted.join(f);
            let folder = to.parent().unwrap_or(&mounted);
            std::fs::create_dir_all(folder)
                .and_then(|()| super::write::put(&to, &p.read(f).map_err(std::io::Error::other)?))
                .map_err(|e| format!("{}: {e}", f.display()))?;
        }
        let at = mounted.join(STICK_JSON);
        let text = std::fs::read_to_string(&at).map_err(|e| format!("{STICK_JSON}: {e}"))?;
        let mut doc = bko_holt::json::parse(&text).map_err(|e| format!("{STICK_JSON}: {e}"))?;
        doc.put("stick_id", p.which.stick_id.as_str());
        super::write::put(&at, doc.pretty().as_bytes()).map_err(|e| format!("{STICK_JSON}: {e}"))
    };
    let filled = fill();
    // Unmounted whatever became of it, whose own error comes first.
    let off = m.unmount();
    filled.and(off)?;

    let file = std::fs::File::open(&path).map_err(|e| e.to_string())?;
    let (made, _) = Checked::new(file, None).map_err(|e| format!("{e:?}"))?;
    right(&made, image, p, &files).map(|()| made)
}

/// Whether MADE is the image's partition 3 with P's FILES and `stick_id`, and
/// nothing else is another than the image's.
fn right(made: &Checked, image: &Image, p: &Pending, files: &[PathBuf]) -> Result<(), String> {
    let part = image.table.part(3);
    if made.size() != part.end() - part.start() {
        return Err("it has another size than the image's".into());
    }
    match find::config_on(made, &image.marker) {
        Ok(Some(id)) if id == p.which.stick_id => {}
        Ok(_) => return Err("it has another stick_id".into()),
        Err(bad) => return Err(bad.text),
    }
    let (new, its) = (Volume::open(made)?, part.on(&image.file));
    let its = Volume::open(&its)?;
    let read = |vol: &Volume<'_>, path: &str| {
        let e = vol
            .find(path)?
            .ok_or_else(|| format!("{path} is missing"))?;
        vol.read_file(&e, u64::MAX)
    };
    let mut saved = Vec::new();
    for f in files {
        let path = f.to_str().ok_or("a name isn't text")?;
        if read(&new, path)? != p.read(f)? {
            return Err(format!("{path} came back as other bytes"));
        }
        saved.push(path.to_ascii_lowercase());
    }
    let mut folders = vec![(String::new(), None)];
    while let Some((at, folder)) = folders.pop() {
        for e in its.read_dir(folder.as_ref())? {
            let path = format!("{at}{}", e.name);
            if e.dir {
                folders.push((format!("{path}/"), Some(e)));
            } else if path != STICK_JSON
                && !saved.contains(&path.to_ascii_lowercase())
                && read(&new, &path)? != its.read_file(&e, u64::MAX)?
            {
                return Err(format!("{path} isn't the image's"));
            }
        }
    }
    Ok(())
}

/// Whether every file that P saved is on the partition VOL too, as it was.
fn holds_all(vol: &Volume<'_>, p: &Pending) -> Result<bool, String> {
    for f in p.files()? {
        let path = f.to_str().ok_or("a name isn't text")?;
        let there = match vol.find(path)? {
            Some(e) if !e.dir => vol.read_file(&e, u64::MAX)?,
            _ => return Ok(false),
        };
        if there != p.read(&f)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The copy on this computer for the stick S, which RAW reads: made now, or an
/// earlier run's.
fn saved(raw: &mut dyn Raw, s: &Seen, to: &To<'_>, rep: &mut Report) -> Result<Pending, String> {
    let src = Reader(RefCell::new(raw));
    let p3 = s.scan.table.part(3).on(&src);
    let mut aside = |old: &Pending| -> Result<(), String> {
        let to = old.set_aside()?;
        rep.say(&format!(
            "The settings saved here on {} aren't those on the stick now. They are kept in {}.",
            old.time,
            to.display()
        ));
        Ok(())
    };
    let none = Files::new();
    let earlier = s.way.earlier();
    let (files, settings) = match (&s.way, &s.scan.settings) {
        // (Copied, not moved: it may be another stick's all the same.)
        (Way::Resume(_), _) if s.from.is_some() => (&none, true),
        (Way::Resume(p) | Way::Prove(p), _) => {
            let mut p = p.clone();
            // (Backups that weren't opened then, and were now.)
            if p.began != s.began {
                p.began = s.began.clone();
                p.note_again()?;
            }
            if let (None, Some(why)) = (&p.changed, &s.changed) {
                p.backups_changed(why)?;
                p.changed.clone_from(&s.changed);
            }
            return Ok(p);
        }
        (Way::Fresh(earlier), Settings::There { files, .. }) => {
            // The stick has its settings, maybe newer ones. What was saved before is thrown away
            // only when all of it is there.
            if let Some(old) = earlier.as_ref().filter(|old| old.settings)
                && !holds_all(&Volume::open(&p3)?, old)?
            {
                aside(old)?;
            }
            (files, true)
        }
        _ => (&none, false),
    };
    let edge = |at: u64, n: u64| {
        let n = usize::try_from(n * SECTOR).unwrap_or_default();
        src.read_exact_at(at, n).ok_or("the stick can't be read")
    };
    let edges = Edges {
        start: edge(0, 64)?,
        end: edge(src.size() - 63 * SECTOR, 63)?,
    };
    let mut guids = [[0; 16]; 3];
    for (n, guid) in (1..).zip(&mut guids) {
        *guid = s.plan.full().part(n).guid();
    }
    let d = &s.disk;
    let new = Pending {
        dir: PathBuf::new(),
        disk: format!(
            "{}, {} bytes, serial {}",
            d.model.as_deref().unwrap_or("no model"),
            d.bytes,
            d.serial.as_deref().unwrap_or("none")
        ),
        time: to.time.into(),
        which: s.which(),
        backups: s.scan.backups(),
        fs: s.scan.fs.clone(),
        guids,
        settings,
        lost: !settings || earlier.is_some_and(|p| p.lost),
        began: s.began.clone(),
        changed: s.changed.clone(),
    };
    pending::save(to.state, new, &edges, earlier.is_some(), &mut |to| {
        if let (Way::Resume(p), Some(_)) = (&s.way, &s.from) {
            let names = p.files()?;
            return kept::put_in(to, names.iter().map(PathBuf::as_path), &|f| p.read(f));
        }
        if files.is_empty() {
            return kept::new_folder(to).map_err(|e| e.to_string());
        }
        kept::copy_out(&Volume::open(&p3)?, files, to)
    })
}

/// Why the rescue system isn't on the stick, and what that leaves.  GONE: an
/// earlier run had begun to write it.
fn torn(torn: &Torn, p: &Pending, gone: bool) -> Stop {
    let (code, why) = match &torn.bad {
        Bad::Stopped => ("interrupted", "stopped.".to_string()),
        Bad::Write(at, why) => (
            "write_failed",
            format!(
                "the stick couldn't be written near byte {at}: {why}. If you pulled it out, plug it in again."
            ),
        ),
        Bad::Compare(why) if !torn.wrote => (
            "disk_changed",
            format!("the stick isn't as it was a moment before: {why}."),
        ),
        Bad::Compare(why) => (
            "compare_failed",
            format!(
                "the stick doesn't give back what was written: {why}. It may be worn out. Copy its backups to another drive."
            ),
        ),
        Bad::Image(why) => (
            "image_changed",
            format!("the image, or the new settings partition, changed while it was read: {why}."),
        ),
    };
    if !torn.wrote {
        let then = if gone {
            " The rescue system is still incomplete, as it was before. Run the same command again, on this computer: it finishes the update."
        } else {
            ""
        };
        return failed(code, format!("{why} {NOTHING}.{then}"));
    }
    let what = if p.settings {
        "Its settings are"
    } else {
        "What this command needs to finish is"
    };
    failed(
        code,
        format!(
            "{why} The rescue system isn't complete, so the stick may not start a computer. Its backups weren't written to. {what} saved in {}. Run the same command again, on this computer: it finishes the update.",
            p.dir.display()
        ),
    )
}

/// `bko-backup stick update` on this machine.
///
/// # Errors
///
/// As `renew`; off Linux, refused.
pub fn renew_this_machine(ask: &Ask, rep: &mut Report) -> Result<Exit, Stop> {
    #[cfg(target_os = "linux")]
    {
        let mut host = crate::run::live::System::default();
        renew(&mut host, &Here::this_machine, ask, rep)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (ask, rep);
        Err(refused("not_linux", "updates a stick on Linux only"))
    }
}

/// `bko-backup stick update`: as the module says.  HERE: what a release is
/// checked by.
///
/// # Errors
///
/// As the module says.  Exit 5 is no error: what isn't done was said.
pub fn renew<'a>(
    h: &mut dyn Host,
    here: &dyn Fn() -> Result<Here<'a>, Stop>,
    ask: &Ask,
    rep: &mut Report,
) -> Result<Exit, Stop> {
    let mut before = None;
    update(h, here, ask, &mut before, rep).map_err(|mut stop| {
        // Left as it was, and that is no good state.
        if let Some(why) = before
            && stop.text.contains("Nothing was written")
            && !stop.text.contains("still incomplete")
        {
            let text = unended(&stop.text);
            stop.text = format!("{text}. As it is now, the stick may not start a computer: {why}.");
        }
        stop
    })
}

/// `renew`.  BEFORE gets why the stick may not start a computer as it is, if
/// that is so.
fn update<'a>(
    h: &mut dyn Host,
    here: &dyn Fn() -> Result<Here<'a>, Stop>,
    ask: &Ask,
    before: &mut Option<&'static str>,
    rep: &mut Report,
) -> Result<Exit, Stop> {
    h.start(Start::Check, &mut |l| rep.say(l))?;
    let (state, work) = (h.paths().state.clone(), h.paths().work.clone());
    let stop = h.stop_flag();
    let time = bko_holt::report::rfc3339(u64::try_from(h.now()).unwrap_or(0));
    let m = h.stick_media().ok_or_else(cmd::no_media)?;
    // DECISION(stick-update-rescue-system): refused on any rescue system, also when it runs from
    // memory and its stick is free: the settings would be saved in memory only (U1).
    if m.sys().exists(marker_path(None)) {
        let text = "this computer was started from a rescue stick. Run this on a computer with its own system: it saves the stick's settings on its disk first";
        return Err(refused("rescue_system", text));
    }
    let Some(serial) = &ask.serial else {
        return list(m, ask, rep);
    };
    let Some(path) = &ask.image else {
        return Err(usage("no_image", "stick update: name the image last"));
    };
    if !m.at_terminal() {
        let text = "this asks for a password and for a word at a terminal, and there is none. No option skips that";
        return Err(usage("no_terminal", text));
    }
    let disk = chosen(m, serial)?;
    if !m.btrfs() {
        let text = format!(
            "this computer's Linux has no btrfs, so it can't open the backups on the stick. Use another computer. {NOTHING}"
        );
        return Err(refused("no_btrfs", text));
    }
    // (First: a card put in while it is looked at is another.)
    let seq = diskseq(m.sys(), &disk);
    let src = source(m, &disk)?;
    let seen = scan(&src, &disk)?;
    *before = seen.stopped();
    if hidden(&src, seen.backups().start()) {
        let text = format!("{}: {HIDDEN}. {NOTHING}", disk.words());
        return Err(refused("hidden_backups", text));
    }
    drop(src);

    let image = Image::open(ask, path, here, stop, rep)?;
    let programs = h.open_bundle(&mut |l| rep.say(l))?;
    let m = h.stick_media().ok_or_else(cmd::no_media)?;
    let opener = Opener {
        exe: &programs.rustic,
        work: &work,
        stop,
    };
    let to = To {
        state: &state,
        time: &time,
        stop,
    };
    let seen = with_backups(m, &disk, &seen.backups(), |m, top| {
        look(m, disk.clone(), seq, seen, &image, &to, top, &opener, rep)
    })
    .map_err(|why| {
        refused(
            "backups_dont_open",
            format!(
                "{}: its backups can't be opened: {why}. They may be in danger. Copy them off the stick first. {NOTHING}",
                disk.words()
            ),
        )
    })
    .flatten();
    // (First: a rustic-bko that was stopped didn't open them either.)
    stopped_here(stop)?;
    let seen = seen?;

    if let Way::Prove(p) = &seen.way {
        rep.say("The rescue system on the stick is complete already. Only the proof of its backups was missing.");
        if let Some(why) = &seen.changed {
            return Err(attention(&seen, why, p, WRITTEN));
        }
        let p = p.clone();
        return Ok(done(&seen, &image, &p, rep));
    }
    if let Way::Without(why, _) = &seen.way {
        let text = format!(
            "{}\nThis stick's settings are missing: its keys, its name and its records of computers. {why}\nYour backups aren't affected. To go on without the settings, type {WITHOUT}. Anything else stops: ",
            shown(&disk.words())
        );
        confirmed(m, &text, WITHOUT)?;
    }
    // DECISION(stick-update-no-skip): only UPDATE, typed at a terminal, starts it; no option does.
    confirmed(m, &question(&seen, &image), "UPDATE")?;
    stopped_here(stop)?;
    // For as long as this command lives: a laptop that falls asleep cuts the stick's power.
    h.hold_awake(&mut |l| rep.say(l));
    let m = h.stick_media().ok_or_else(cmd::no_media)?;
    replace(m, &seen, &image, &opener, &to, rep)
}

/// Where the copy is saved, and when; and what stops the work.
struct To<'a> {
    state: &'a Path,
    time: &'a str,
    stop: Option<&'static AtomicBool>,
}

/// Steps 2 to 4 of the module's order, and the proof: the stick S gets the
/// rescue system of IMAGE.
fn replace(
    m: &mut dyn Media,
    seen: &Seen,
    image: &Image,
    opener: &Opener<'_>,
    to: &To<'_>,
    rep: &mut Report,
) -> Result<Exit, Stop> {
    let disk = &seen.disk;
    let another = || {
        let text = format!(
            "{}: another disk, or changed, since the question. {NOTHING}",
            disk.words()
        );
        refused("disk_changed", text)
    };
    same_disk(m, disk, seen.seq.as_ref(), 0).map_err(|_| another())?;
    let in_use = |why: String| {
        let text = format!("{} {}. {NOTHING}", disk.words(), unended(&why));
        refused("in_use", text)
    };
    let mut taken = m.take(disk).map_err(in_use)?;
    // The last look, with the disk open: from here on no other can take its number.
    same_disk(m, disk, seen.seq.as_ref(), 0).map_err(|_| another())?;
    taken
        .by_sectors()
        .map_err(|why| in_use(format!("can't be written: {why}")))?;
    let mut raw = m.writer(&mut taken);
    let now = scan(&Reader(RefCell::new(&mut *raw)), disk)?;
    if now != seen.scan {
        return Err(another());
    }

    let not_saved = |why: String| {
        let text = format!(
            "the stick's settings couldn't be saved and made ready in {}: {}. {NOTHING}",
            to.state.join(pending::PENDING).display(),
            unended(&why)
        );
        failed("save_failed", text)
    };
    let copy = saved(&mut *raw, seen, to, rep).map_err(not_saved)?;
    let settings = prepare(m, image, &copy).inspect_err(|_| {
        let _ = std::fs::remove_file(copy.config());
    });
    let settings = settings.map_err(not_saved)?;
    stopped_here(to.stop)?;
    copy.start().map_err(not_saved)?;

    let mut say = |l: &str| rep.say(l);
    let put = carry_out(
        &mut *raw,
        &seen.plan,
        &image.file,
        &settings,
        PIECE,
        to.stop,
        &mut say,
    );
    let p4 = seen.scan.backups();
    let after = put.is_ok().then(|| {
        let src = Reader(RefCell::new(&mut *raw));
        (gpt::both(&src), ends(&src, &p4))
    });
    drop(raw);
    taken.written();
    let _ = std::fs::remove_file(copy.config());
    if let Err(bad) = put {
        let _ = m.reread(disk, false);
        return Err(torn(&bad, &copy, seen.scan.settings == Settings::Gone));
    }
    // (None: it gives nothing any more, as when it was pulled out. That is no sign of harm.)
    let after = after.and_then(|(tables, now)| Some((tables, now?)));
    // The guard makes this impossible, unless the stick is broken.
    let harmed = after.as_ref().is_some_and(|(tables, now)| {
        tables.table().map(|t| t.part(BACKUPS)) != Some(p4) || *now != seen.scan.ends
    });
    if harmed {
        let why = "the backups' partition isn't as it was before";
        return Err(attention(seen, why, &copy, WRITTEN));
    }
    if let Err(why) = copy.finish(&image.sum) {
        rep.say(&format!(
            "It couldn't be noted that the rescue system is complete: {why}"
        ));
    }
    if after.is_none() {
        return Ok(unopened("the stick can't be read any more", rep));
    }
    rep.say("The rescue system is on the stick, and compared. Its backups are opened once more.");

    let looked = last_look(m, seen, &mut taken, opener, &copy, rep)?;
    if let Some(why) = &seen.changed {
        return Err(attention(seen, why, &copy, WRITTEN));
    }
    if let Some(exit) = looked {
        return Ok(exit);
    }
    let exit = done(seen, image, &copy, rep);
    // Held until here, so that no desktop mounted the stick meanwhile.
    drop(taken);
    Ok(exit)
}

/// The backups of SEEN opened again from the stick, whose rescue system is
/// complete.  An exit: they couldn't be looked at, which was said.
fn last_look(
    m: &mut dyn Media,
    seen: &Seen,
    taken: &mut Taken,
    opener: &Opener<'_>,
    copy: &Pending,
    rep: &mut Report,
) -> Result<Option<Exit>, Stop> {
    let (disk, p4) = (&seen.disk, seen.scan.backups());
    let looked = m.reread(disk, true).and_then(|()| {
        // (The kernel has the new partitions now: their devices are others.)
        let now = disks(m.sys(), None)
            .into_iter()
            .find(|d| d.name == disk.name);
        let now = now.ok_or("it isn't there any more")?;
        taken.unchanged()?;
        with_backups(m, &now, &p4, |_, top| {
            if proof::stick_id(top).as_ref() != Ok(&seen.stick_id) {
                let why = "they name another stick than before";
                return Err(Why::Harmed(why.into()));
            }
            proof::again(opener, top, &seen.computers, &seen.known)
        })
    });
    // (A rustic-bko that was stopped didn't open them either: no sign of damage.)
    if !matches!(looked, Ok(Ok(()))) && stopped(opener.stop).is_err() {
        return Err(failed(
            "interrupted",
            "stopped. The rescue system on the stick is updated and compared. The backups weren't written to, but weren't opened again either. Run the same command again: it then only proves them",
        ));
    }
    match looked {
        Ok(Ok(())) => Ok(None),
        Ok(Err(Why::Harmed(why))) => match taken.read(p4.start(), FIRST) {
            Ok(_) => Err(attention(seen, &why, copy, WRITTEN)),
            // (A stick that was pulled out meanwhile has no files either.)
            Err(why) => Ok(Some(unopened(&why, rep))),
        },
        // DECISION(stick-update-status-5): exit 5 when the rescue system is good but the backups
        // couldn't be mounted or opened again, and nothing says that they are damaged. Alternative:
        // 1. Default, not asked.
        Ok(Err(Why::Unknown(why))) | Err(why) => Ok(Some(unopened(&why, rep))),
    }
}

/// So much of partition 4 is read to see whether the stick still gives it.
const FIRST: usize = 4096;

/// Says that only the proof is missing: WHY.
fn unopened(why: &str, rep: &mut Report) -> Exit {
    rep.say(&format!(
        "The rescue system is updated and compared, but the backups couldn't be opened again yet: {}. Take the stick out, plug it in again, and run the same command: it then only proves the backups.",
        unended(why)
    ));
    Exit::Partial
}

fn stopped_here(stop: Option<&AtomicBool>) -> Result<(), Stop> {
    stopped(stop).map_err(|_| failed("interrupted", format!("stopped. {NOTHING}")))
}

fn confirmed(m: &mut dyn Media, question: &str, word: &str) -> Result<(), Stop> {
    if m.confirm(question, word) {
        Ok(())
    } else {
        let text = format!("{word} wasn't typed. {NOTHING}");
        Err(refused("not_confirmed", text))
    }
}

/// ACT with the backups P4 of D mounted read-only, and where.
///
/// # Errors
///
/// They couldn't be mounted, or unmounted again.
fn with_backups<T>(
    m: &mut dyn Media,
    d: &Disk,
    p4: &Entry,
    act: impl FnOnce(&mut dyn Media, &Path) -> T,
) -> Result<T, String> {
    let top = m.mount_backups(d, p4.start(), p4.end() - p4.start())?;
    let done = act(m, &top);
    m.unmount_backups()?;
    Ok(done)
}

/// What the question is asked about: the backups at TOP belong to the stick
/// SCAN, the IMAGE fits, and the backups open.
#[allow(
    clippy::too_many_arguments,
    clippy::too_many_lines,
    reason = "each is another thing that was found"
)]
fn look(
    m: &mut dyn Media,
    disk: Disk,
    seq: Option<String>,
    scan: Scan,
    image: &Image,
    to: &To<'_>,
    top: &Path,
    opener: &Opener<'_>,
    rep: &mut Report,
) -> Result<Seen, Stop> {
    let stick_id = proof::stick_id(top).map_err(|why| {
        let text = format!(
            "{}: its partition 4 wasn't made by bko-stick-backup: {why}. {NOTHING}",
            disk.words()
        );
        refused("not_our_backups", text)
    })?;
    let which = which(&disk, &stick_id);
    let earlier = pending::load(to.state, &which)?;
    let guids = guids(m, &scan.table, earlier.as_ref())?;
    let mut plan = plan(&disk, &scan, image, &guids)?;
    let whole = earlier.as_ref().is_some_and(|p| p.is_whole(&image.sum))
        && plan.is_open(&scan.tables, &scan.boot);
    let beside = pending::beside(to.state, &which);
    let gone = scan.settings == Settings::Gone;
    let fits = |b: &Beside| {
        let its = b.pending.as_ref();
        gone && its.is_some_and(|p| p.settings && scan.is_of(p))
    };
    let others = others_in_words(&beside, &pending::place(to.state, &which), &fits);
    let mut way = way(&scan, &stick_id, earlier, whole, others.as_deref(), &disk)?;
    // DECISION(stick-update-copied-sticks): a stick with another serial number or size is another
    // stick, though its ID is the same. Each has a saved copy of its own. Alternative: one for each
    // ID. Asked for by the review of this command.
    if !matches!(way, Way::Without(..)) {
        for b in beside.iter().filter(|b| !b.old) {
            rep.say(&format!(
                "This computer also has the saved settings of a stick with the same ID, but with another serial number or size. They are left as they are, in {}.",
                b.dir.display()
            ));
        }
    }
    let bytes: u64 = match &scan.settings {
        Settings::There { files, .. } => files.iter().map(|(_, size)| size).sum(),
        _ => 0,
    };
    let p3 = image.table.part(3);
    if !matches!(way, Way::Prove(_)) {
        room(m, to.state, bytes + p3.end() - p3.start())?;
    }
    let computers = proof::computers(top).map_err(|why| {
        let text = format!(
            "{}: its backups can't be read: {why}. {}. {NOTHING}",
            disk.words(),
            proof::UNKNOWN
        );
        refused("backups_dont_open", text)
    })?;
    let known = proof::ask(m, opener, top, &computers, &mut |l| rep.say(l))?;
    let mut from = None;
    if matches!(way, Way::Without(_, None))
        && let (Some(b), None) = {
            let mut all = beside.iter().filter(|b| fits(b));
            (all.next(), all.next())
        }
        && let Some(p) = &b.pending
        && wanted(m, &disk, b)
    {
        plan = self::plan(&disk, &scan, image, &self::guids(m, &scan.table, Some(p))?)?;
        room(m, to.state, p.bytes() + p3.end() - p3.start())?;
        from = Some(b.dir.clone());
        way = Way::Resume(p.clone());
    }
    let noted = proof::noted(&computers, &known);
    let told_by = told_by(&beside, from.as_deref(), &scan, &noted);
    let (began, changed) = match way.earlier() {
        None => {
            let began = Began {
                time: to.time.into(),
                ends: scan.ends.clone(),
                computers: noted,
            };
            (began, None)
        }
        Some(p) => {
            let mut began = p.began.clone();
            began.computers = proof::with_new(&began.computers, &noted);
            (began, fewer(p, &noted))
        }
    };
    let changed = changed.or_else(|| told_by.first()?.changed.clone());
    let aside = beside.iter().filter(|b| b.old && fits(b));
    let aside = aside.filter(|b| Some(&b.dir) != from.as_ref());
    let aside = aside.map(copy_in_words).collect();
    if changed.is_some() {
        still_there(m, &disk, seq.as_ref(), &scan)?;
    }
    let seen = Seen {
        disk,
        seq,
        scan,
        stick_id,
        way,
        plan,
        computers,
        known,
        began,
        changed,
        told_by,
        aside,
        from,
        state: to.state.into(),
    };
    // The stick has its settings, so nothing forces a write: the backups come first.
    if let (Way::Fresh(p), Some(why)) = (&seen.way, &seen.changed)
        && let Some(p) = p.as_ref().or(seen.told_by.first())
    {
        return Err(attention(&seen, why, p, NOTHING));
    }
    Ok(seen)
}

/// Refuses D when it can't be read any more, before it is noted that its
/// backups changed: a stick that was pulled out meanwhile has no files either.
fn still_there(m: &dyn Media, d: &Disk, seq: Option<&String>, scan: &Scan) -> Result<(), Stop> {
    let at = scan.backups().start();
    if diskseq(m.sys(), d).as_ref() == seq && source(m, d)?.read_exact_at(at, FIRST).is_some() {
        return Ok(());
    }
    let text = format!(
        "{}: it can't be read any more. Take it out, plug it in again, and run the same command. {NOTHING}",
        d.words()
    );
    Err(refused("unreadable", text))
}

/// The copies of ALL for the backups of SCAN that tell why these changed, which
/// are NOW there: that follows a stick to another reader.  Not the copy FROM,
/// which is this stick's now.
fn told_by(all: &[Beside], from: Option<&Path>, scan: &Scan, now: &[Noted]) -> Vec<Pending> {
    all.iter()
        .filter(|b| !b.old && Some(b.dir.as_path()) != from)
        .filter_map(|b| b.pending.clone().filter(|p| scan.is_of(p)))
        .filter_map(|mut p| {
            p.changed = Some(fewer(&p, now)?);
            Some(p)
        })
        .collect()
}

/// Why the backups aren't what they were when P was saved, if that was noted, or
/// NOW shows it.
fn fewer(p: &Pending, now: &[Noted]) -> Option<String> {
    p.changed.clone().or_else(|| {
        let why = proof::missing(&p.began.computers, now, true)?;
        Some(format!(
            "{why}. That is compared with {}, when an update began. It is no damage if you removed them yourself since, or if this stick and the one of then are copies of each other",
            p.began.time
        ))
    })
}

/// Whether the person says that the settings in B are those of the stick D,
/// which has none.
fn wanted(m: &mut dyn Media, d: &Disk, b: &Beside) -> bool {
    let text = format!(
        "{}\nThis stick's settings are missing, as an update of it was stopped. This computer has saved settings that may be its: {}. That stick had the same ID, and its backups are at the same place.\nIf it was this stick, perhaps in another card reader, type {WITH} to put them back. If one of two sticks was copied from the other, they may be the other one's. Anything else leaves them alone, and another question follows: ",
        shown(&d.words()),
        copy_in_words(b)
    );
    m.confirm(&text, WITH)
}

const WRITTEN: &str = "The rescue system on the stick is complete";

/// The backups of S aren't what they were: WHY.  It is noted in COPY, so that
/// each later run tells it too.  DONE: what was written.
fn attention(s: &Seen, why: &str, copy: &Pending, done: &str) -> Stop {
    let noted = match copy.backups_changed(why) {
        Ok(()) => "Until then, this command tells you this each time.".into(),
        Err(e) => format!("This couldn't be noted ({e}), so a later run may not tell it."),
    };
    let mut also = String::new();
    for p in s.told_by.iter().filter(|p| p.dir != copy.dir) {
        let _ = write!(also, " Move this one away too: {}.", p.dir.display());
    }
    for p in &s.told_by {
        let _ = write!(
            also,
            " The folder {} was saved from {}. If that is another stick than this one, keep the folder: it has that stick's settings.",
            p.dir.display(),
            shown(&p.disk)
        );
    }
    failed(
        "backups_changed",
        format!(
            "{}: the backups need your attention: {why}. {done}. This command didn't write to the backups, so the stick may be failing. Copy them to another drive, and check them there. When they are safe, move this folder away: {}. It is what this command saved here before it wrote to the stick.{also} {noted}",
            s.disk.words(),
            copy.dir.display()
        ),
    )
}

/// What was compared for S, whose writes are done, in words.
fn compared(s: &Seen) -> String {
    let system = match s.way {
        Way::Prove(_) => "",
        _ => {
            "every byte of the rescue system and of both partition tables was read back from the stick. "
        }
    };
    let time = &s.began.time;
    let backups = if s.way.earlier().is_none() {
        "The backups' entry in the table, and their first and last MiB, are as before.".into()
    } else if s.began.ends == s.scan.ends {
        format!(
            "The backups' entry in the table, and their first and last MiB, are as they were when this update began, on {time}."
        )
    } else {
        format!(
            "The backups' entry in the table is as it was when this update began, on {time}. Their first or last MiB is another than then. That is normal if the stick was mounted since. This run didn't change them."
        )
    };
    format!("Compared: {system}{backups}")
}

/// Says that S is updated, and what was proven; forgets COPY.
fn done(s: &Seen, image: &Image, copy: &Pending, rep: &mut Report) -> Exit {
    rep.say(&format!("The stick is updated: {}", s.disk.words()));
    rep.say(&format!(
        "Its rescue system is now {}, built {}.",
        image.words,
        shown(day(image.marker.built.as_deref()))
    ));
    rep.say(&compared(s));
    let no_id = matches!(&s.scan.settings, Settings::There { stick_id: None, .. });
    let chosen = format!(
        "Its settings are those that were saved here on {}. Check that they are this stick's.",
        s.way.earlier().map_or("", |p| &p.time)
    );
    rep.say(match (copy.settings, copy.lost) {
        (false, _) => {
            "Its settings were lost, and it has new ones. Put your keys and settings on it again."
        }
        (_, true) => {
            "An earlier run of this update went on without the settings that the stick had first, so those were lost. Those that it had now are on it. Put your keys and settings on it again, if you haven't."
        }
        _ if s.from.is_some() || !s.aside.is_empty() => &chosen,
        _ if no_id => "Its settings are on it, as before. Its ID is the one that its backups name.",
        _ => "Its settings and its ID are on it, as before.",
    });
    // DECISION(stick-update-not-proven): exit 0 when the person skipped the password, as they chose
    // it, and the result says "not proven". Alternative: 5. Default, not asked.
    if s.computers.is_empty() {
        rep.say("Backups: there are none on it yet, so there was nothing to prove.");
    } else {
        rep.say("Backups:");
        for line in proof::proven(&s.computers, &s.known) {
            rep.say(&line);
        }
    }
    // (One left there does no harm: the next run sees that the stick has all of it.)
    if let Err(why) = copy.forget() {
        rep.say(&format!("The saved copy couldn't be removed: {why}"));
    }
    if let Some(from) = &s.from {
        rep.say(&format!(
            "The copy that they came from is still in {}. It has keys. Remove it when no stick needs it.",
            from.display()
        ));
    }
    rep.say("You can take the stick out. Try it once: start a computer from it.");
    Exit::Checked
}

#[cfg(test)]
mod tests {
    use super::super::gpt::sample::part;
    use super::*;

    /// What is told of an update that failed is true of the stick.
    #[test]
    fn what_a_failed_update_leaves() {
        let p = Pending {
            dir: "/x/copy".into(),
            disk: String::new(),
            time: String::new(),
            which: Which {
                stick_id: String::new(),
                serial: String::new(),
                bytes: 0,
            },
            backups: part(4, BACKUPS_NAME, 400, 900),
            fs: String::new(),
            guids: [[0; 16]; 3],
            settings: true,
            lost: false,
            began: Began {
                time: String::new(),
                ends: [String::new(), String::new()],
                computers: Vec::new(),
            },
            changed: None,
        };
        let compare = || Bad::Compare("other bytes".into());
        for (bad, wrote, gone, code, has, hasnt) in [
            (
                Bad::Stopped,
                true,
                false,
                "interrupted",
                "isn't complete",
                NOTHING,
            ),
            (
                Bad::Stopped,
                false,
                false,
                "interrupted",
                NOTHING,
                "complete",
            ),
            (
                Bad::Stopped,
                false,
                true,
                "interrupted",
                "still incomplete",
                "isn't complete",
            ),
            (
                compare(),
                true,
                false,
                "compare_failed",
                "worn out",
                NOTHING,
            ),
            (compare(), false, false, "disk_changed", NOTHING, "worn out"),
            (
                Bad::Write(5, "x".into()),
                true,
                false,
                "write_failed",
                "/x/copy",
                NOTHING,
            ),
        ] {
            let e = torn(&Torn { bad, wrote }, &p, gone);
            assert_eq!((e.exit, e.code), (Exit::Failed, code), "{}", e.text);
            assert!(
                e.text.contains(has) && !e.text.contains(hasnt),
                "{}",
                e.text
            );
        }
    }
}
