//! The report as text and as JSON.

use crate::entry::{self, show};
use crate::json::{Obj, Value};
use crate::layout::Stop;
use crate::layout::room::{Fill, WHY};
use crate::layout::show::afterwards;
use crate::media::Media;
use crate::report::{Counts, EXIT_INCOMPLETE, Item, List, Report};
use crate::room::Fits;
use std::fmt::Write as _;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt as _;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// The JSON documents' schema.
pub const SCHEMA: u64 = 1;

/// All the report says is about.
#[derive(Debug)]
pub struct Run<'a> {
    /// `unpack` or `check`.
    pub command: &'static str,
    pub dry_run: bool,
    pub media: &'a Media,
    pub target: Option<&'a Path>,
    pub report: &'a Report,
    pub stopped: Option<&'a str>,
    pub exit: u8,
    /// What of an accepted layout has to be looked at in the restored system:
    /// `None` without a layout, and where nothing was restored.
    pub look_at: Option<&'a [Value]>,
    /// How full the files make a layout's file systems: `None` without one.
    pub room: Option<&'a [Fill]>,
}

/// Every path and its reason, one a line, then the counts, then one line
/// that says how it ended.
///
/// # Errors
///
/// OUT's.
pub fn text(run: &Run<'_>, out: &mut dyn Write) -> io::Result<()> {
    // autorewritten
    let (bad, done) = if run.command == "check" {
        ("Damaged or missing", "Read")
    } else {
        ("Not as in the backup", "Restored")
    };
    backup(out, run.media)?;
    if let Some(target) = run.target {
        writeln!(out, "Target: {}", show(target.as_os_str().as_bytes()))?;
    }
    list(out, bad, run.report.incomplete_list())?;
    list(out, "Notes", run.report.note_list())?;
    if !run.dry_run {
        writeln!(out, "\n{done}: {}", totals(&run.report.counts))?;
    }
    if let Some(fills) = run.room {
        room(out, fills)?;
    }
    if let Some(points) = run.look_at.filter(|p| !p.is_empty()) {
        writeln!(out, "\nCheck these now:")?;
        afterwards(points, out)?;
    }
    writeln!(out, "\n{}", verdict(run))
}

/// The first line: which backup it is.
fn backup(out: &mut dyn Write, m: &Media) -> io::Result<()> {
    // autorewritten
    write!(
        out,
        "Mondo backup: {}, {}, {}",
        count(m.discs.len() as u64, "medium", "media"),
        count(m.sets.len() as u64, "file set", "file sets"),
        count(m.bigs.len() as u64, "big file", "big files"),
    )?;
    if let Some(made) = &m.records.made {
        write!(out, ", made {}", plain(made))?;
    }
    writeln!(out)
}

fn list(out: &mut dyn Write, title: &str, l: &List) -> io::Result<()> {
    // autorewritten
    if l.is_empty() {
        return Ok(());
    }
    let n = (l.items().len() as u64).saturating_add(l.unlisted());
    writeln!(out, "\n{title} ({n}):")?;
    for i in l.items() {
        write!(out, "  ")?;
        if let Some(path) = &i.path {
            write!(out, "/{}: ", show(path))?;
        }
        write!(out, "{}", plain(&i.text))?;
        if let Some(set) = i.set {
            write!(out, " (set {set})")?;
        }
        writeln!(out)?;
    }
    if l.unlisted() > 0 {
        writeln!(out, "  and {} more, too many to list", l.unlisted())?;
    }
    Ok(())
}

fn totals(c: &Counts) -> String {
    // autorewritten
    [
        count(c.sets, "set", "sets"),
        count(c.files, "file", "files"),
        count(c.big_files, "big file", "big files"),
        count(c.dirs, "directory", "directories"),
        count(c.symlinks, "symbolic link", "symbolic links"),
        count(c.hard_links, "hard link", "hard links"),
        count(c.devices, "device", "devices"),
        count(c.specials, "FIFO or socket", "FIFOs and sockets"),
        count(c.xattrs, "extended attribute", "extended attributes"),
        count(c.acls, "ACL", "ACLs"),
        count(c.bytes, "byte", "bytes"),
    ]
    .join(", ")
}

fn count(n: u64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// A line for each file system, then what to do about those that the files may not
/// fit on.
fn room(out: &mut dyn Write, fills: &[Fill]) -> io::Result<()> {
    // autorewritten
    writeln!(out, "\nRoom for the files:")?;
    for f in fills {
        writeln!(out, "  {}", f.text())?;
    }
    // Only where it isn't certain that they fit is there a remedy.
    let remedies: Vec<String> = fills.iter().filter_map(Fill::remedy).collect();
    if !remedies.is_empty() {
        writeln!(
            out,
            "  That can be more than on the old machine, since {WHY}."
        )?;
    }
    for remedy in remedies {
        writeln!(out, "  What to do: {remedy}.")?;
    }
    Ok(())
}

/// How it ended.
fn verdict(run: &Run<'_>) -> String {
    // autorewritten
    if let Some(why) = run.stopped {
        return format!(
            "Stopped: {}.  The rest wasn't tried, and the target can't be used as it is: make \
             its file systems again.",
            plain(why)
        );
    }
    if run.command == "check" {
        return checked(run);
    }
    let whole = run.exit != EXIT_INCOMPLETE;
    match (run.dry_run, whole) {
        (true, true) => "Dry run: nothing was written.  The restore could start.",
        (true, false) => {
            "Dry run: nothing was written.  The restore could start, but the backup isn't whole."
        }
        (false, true) => "Everything in the backup was restored.",
        (false, false) => {
            "Finished, but the restore is incomplete: not everything is as in the backup, see above."
        }
    }
    .into()
}

/// What `check` found.  With a layout a line for each of its two questions: they have
/// nothing to do with each other, and most backups lack something.
fn checked(run: &Run<'_>) -> String {
    // autorewritten
    // Not by `run.exit`: where the files don't fit, it says only that.
    let whole = run.report.exit() != EXIT_INCOMPLETE;
    let Some(fills) = run.room else {
        return if whole {
            "No damage found in the backup."
        } else {
            "Something is damaged or missing in the backup: see above."
        }
        .into();
    };
    let backup = if whole {
        "no damage found"
    } else {
        "something is damaged or missing: see above"
    };
    let worst = fills.iter().map(Fill::fits).max();
    let room = match worst.unwrap_or(Fits::Yes) {
        Fits::Yes => "the files fit on the layout's file systems",
        Fits::Unsure => {
            "it ISN'T CERTAIN that the files fit on the layout's file systems.  What to do is above"
        }
        Fits::No => "the files DON'T FIT on the layout's file systems.  What to do is above",
    };
    format!("Backup: {backup}.\nRoom: {room}.")
}

/// A reason with nothing in it that moves the cursor or starts a line, should
/// it quote something from the backup, and nothing that can't be seen.
pub(crate) fn plain(text: &str) -> String {
    // autorewritten
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_control() {
            out.push('?');
        } else if entry::unseen(c) {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}

/// What every document starts with.
pub(crate) fn head(format: &str, exit: u8) -> Obj {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    Obj::new()
        .set("format", format)
        .set("schema", SCHEMA)
        .set("version", env!("CARGO_PKG_VERSION"))
        .set("generated", rfc3339(now))
        .set("exit", u64::from(exit))
}

/// The media in every report.
pub(crate) fn media(m: &Media) -> Obj {
    let lists = m.big_xattrs.is_some()
        || m.big_acls.is_some()
        || m.sets
            .iter()
            .any(|s| s.xattrs.is_some() || s.acls.is_some());
    Obj::new()
        .set("count", m.discs.len())
        .set("serial", m.serial.clone())
        .set("made", m.records.made.clone())
        .set("sets", m.sets.len())
        .set("big_files", m.bigs.len())
        .set("attribute_lists", lists)
}

pub fn json(run: &Run<'_>) -> Value {
    let c = &run.report.counts;
    let counts = Obj::new()
        .set("sets", c.sets)
        .set("files", c.files)
        .set("big_files", c.big_files)
        .set("dirs", c.dirs)
        .set("symlinks", c.symlinks)
        .set("hard_links", c.hard_links)
        .set("devices", c.devices)
        .set("specials", c.specials)
        .set("xattrs", c.xattrs)
        .set("acls", c.acls)
        .set("bytes", c.bytes)
        .set("no_checksum", c.unsummed)
        .set("no_checksum_bytes", c.unsummed_bytes);
    let room = run
        .room
        .map(|r| r.iter().map(Fill::json).collect::<Vec<_>>());
    let target = run.target.map(|t| t.to_string_lossy().into_owned());
    head(&format!("bko-mondo-{}", run.command), run.exit)
        .set("dry_run", run.dry_run)
        .set("target", target)
        .set("media", media(run.media))
        .set("stopped", run.stopped)
        .set("counts", (!run.dry_run).then_some(counts))
        .set("incomplete", items(run.report.incomplete_list()))
        .set("notes", items(run.report.note_list()))
        .set("check_now", run.look_at.map(<[Value]>::to_vec))
        .set("room", room)
        .build()
}

fn items(l: &List) -> Obj {
    let all: Vec<Obj> = l.items().iter().map(item).collect();
    Obj::new().set("items", all).set("unlisted", l.unlisted())
}

/// `path_hex` is of the same absolute path as `path`.
fn item(i: &Item) -> Obj {
    let path = i.path.as_ref().map(|p| [b"/", p.as_slice()].concat());
    let odd = path.as_ref().filter(|p| std::str::from_utf8(p).is_err());
    let hex = odd.map(|p| {
        p.iter().fold(String::new(), |mut s, b| {
            let _ = write!(s, "{b:02x}");
            s
        })
    });
    let shown = path
        .as_ref()
        .map(|p| String::from_utf8_lossy(p).into_owned());
    Obj::new()
        .set("code", i.code.name())
        .set("path", shown)
        .set("path_hex", hex)
        .set("set", i.set)
        .set("text", i.text.as_str())
}

/// The document for a run that never started.
pub fn error(exit: u8, stop: &Stop) -> Value {
    let needs: Vec<Obj> = stop
        .needs
        .iter()
        .map(|n| {
            Obj::new()
                .set("name", n.name.as_str())
                .set("why", n.why.as_str())
                .set("offer", n.offer.clone())
        })
        .collect();
    let faults: Vec<Obj> = stop
        .faults
        .iter()
        .map(|f| {
            Obj::new()
                .set("path", f.path.as_str())
                .set("text", f.text.as_str())
        })
        .collect();
    head("bko-mondo-error", exit)
        .set("code", stop.why.code)
        .set("text", stop.why.text.as_str())
        .set("needs", (!needs.is_empty()).then_some(needs))
        .set("faults", (!faults.is_empty()).then_some(faults))
        .build()
}

/// Seconds since 1970 as UTC, by Howard Hinnant's `civil_from_days`.  Its years start
/// in March, so that a leap day is the last of its year, and its eras are the 400 years
/// (146097 days) after which the calendar repeats.
pub(crate) fn rfc3339(secs: u64) -> String {
    // autorewritten
    let (days, time) = (secs / 86400, secs % 86400);
    // From 1 March of the year 0.
    let days = days + 719_468;
    let (era, day_of_era) = (days / 146_097, days % 146_097);
    // Without the leap days of the 4, 100 and 400 years before it, each year has 365.
    let leap_days = day_of_era / 1460 - day_of_era / 36524 + day_of_era / 146_096;
    let year_of_era = (day_of_era - leap_days) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    // 0 is March.  The five months from March on have 153 days, and so have those from
    // August on.
    let from_march = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * from_march + 2) / 5 + 1;
    let (month, next_year) = match from_march {
        0..=9 => (from_march + 3, 0),
        _ => (from_march - 9, 1),
    };
    let year = era * 400 + year_of_era + next_year;
    let (hour, minute, second) = (time / 3600, time / 60 % 60, time % 60);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::layout::room::Place;
    use crate::media::Records;
    use crate::report::{Code, EXIT_FAILED, EXIT_NO_ROOM, EXIT_OK, Refusal};
    use crate::room::{Holds, Need, Volume};
    use std::collections::BTreeMap;

    pub(crate) fn no_media() -> Media {
        Media {
            discs: Vec::new(),
            serial: None,
            records: Records::default(),
            sets: Vec::new(),
            bigs: Vec::new(),
            missing_bigs: Vec::new(),
            short_lists: false,
            big_xattrs: None,
            big_acls: None,
            log: None,
            record_files: BTreeMap::new(),
            notes: Vec::new(),
        }
    }

    fn sample<'a>(media: &'a Media, report: &'a Report, exit: u8) -> Run<'a> {
        Run {
            command: "unpack",
            dry_run: false,
            media,
            target: Some(Path::new("/mnt/t")),
            report,
            stopped: None,
            exit,
            look_at: None,
            room: None,
        }
    }

    /// A file system, and files that take so many percent of it.
    pub(crate) fn fill(percent: u64) -> Fill {
        Fill {
            place: Place {
                at: "/".into(),
                also: Vec::new(),
                called: "ext4 on vda1".into(),
                volume: Volume {
                    at: vec![Vec::new()],
                    ..Volume::new("ext4", 1)
                },
                holds: Holds {
                    bytes: 10_000,
                    most: 10_000,
                    files: 100,
                    most_files: 100,
                },
                used: None,
                fit: Some("vda=fill".into()),
            },
            need: Need {
                likely: percent * 100,
                least: percent * 100,
                most: percent * 100,
                files: 100,
                least_files: 100,
            },
        }
    }

    #[test]
    fn the_end_says_whether_the_files_fit() {
        let (media, good) = (no_media(), Report::default());
        let mut bad = Report::default();
        bad.incomplete(Item::general(Code::SetDamaged, "x"));
        let (yes, unsure, no) = (fill(97), fill(98), fill(101));
        let whole = "Backup: no damage found.";
        let broken = "Backup: something is damaged or missing: see above.";
        let fit = "Room: the files fit on the layout's file systems.";
        let perhaps = "Room: it ISN'T CERTAIN that the files fit on the layout's file systems.  \
                       What to do is above.";
        let not = "Room: the files DON'T FIT on the layout's file systems.  What to do is above.";
        for (report, fills, want) in [
            (&good, None, ["", "No damage found in the backup."]),
            (&good, Some(vec![yes.clone()]), [whole, fit]),
            (
                &good,
                Some(vec![yes.clone(), unsure.clone()]),
                [whole, perhaps],
            ),
            (&good, Some(vec![unsure, no.clone()]), [whole, not]),
            (
                &bad,
                None,
                [
                    "",
                    "Something is damaged or missing in the backup: see above.",
                ],
            ),
            (&bad, Some(vec![yes]), [broken, fit]),
            (&bad, Some(vec![no]), [broken, not]),
        ] {
            let fits = fills.iter().flatten().all(|f| f.fits() == Fits::Yes);
            let run = Run {
                command: "check",
                target: None,
                room: fills.as_deref(),
                ..sample(
                    &media,
                    report,
                    if fits { report.exit() } else { EXIT_NO_ROOM },
                )
            };
            let mut out = Vec::new();
            text(&run, &mut out).unwrap();
            let out = String::from_utf8(out).unwrap();
            let all: Vec<&str> = out.lines().collect();
            assert_eq!(all[all.len() - 2..], want);
            assert_eq!(out.contains("What to do: "), !fits, "{out}");
            assert_eq!(out.contains("Room for the files:"), fills.is_some());
            let doc = json(&run);
            let room = doc.get("room").unwrap();
            assert_eq!(room.as_array().map(Vec::len), fills.map(|f| f.len()));
        }
    }

    #[test]
    fn what_to_look_at_comes_last_but_for_the_verdict() {
        let (media, r) = (no_media(), Report::default());
        let mut run = sample(&media, &r, EXIT_OK);
        let shown = |run: &Run<'_>| {
            let mut out = Vec::new();
            text(run, &mut out).unwrap();
            String::from_utf8(out).unwrap()
        };
        assert!(!shown(&run).contains("Check these now:"));
        assert!(json(&run).get("check_now").unwrap().is_null());
        run.look_at = Some(&[]);
        assert!(!shown(&run).contains("Check these now:"));
        let point = Obj::new()
            .set("code", "x")
            .set("what", "the entry\nof ubuntu")
            .set("risk", "it isn't found")
            .build();
        let points = [point];
        run.look_at = Some(&points);
        let want = "\nCheck these now:\n  the entry?of ubuntu\n      if wrong:  it isn't found\n\n\
                    Everything in the backup was restored.\n";
        assert!(shown(&run).ends_with(want), "{}", shown(&run));
        assert_eq!(json(&run).arr_at(&["check_now"]).len(), 1);
    }

    #[test]
    fn no_name_can_forge_a_line_of_the_text() {
        let (media, mut r) = (no_media(), Report::default());
        r.incomplete(Item::about(Code::NotInSet, b"a\nEverything", "b\x1b[2J\nc").in_set(3));
        r.note(Item::general(Code::Records, "odd"));
        let mut out = Vec::new();
        text(&sample(&media, &r, r.exit()), &mut out).unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(
            out.contains("\n  /a\\012Everything: b?[2J?c (set 3)\n"),
            "{out}"
        );
        assert!(out.contains("\nNotes (1):\n  odd\n"), "{out}");
        assert!(out.lines().last().unwrap().contains("incomplete"), "{out}");
    }

    #[test]
    fn the_last_line_says_how_it_ended() {
        let (media, r) = (no_media(), Report::default());
        let last = |run: &Run<'_>| {
            let mut out = Vec::new();
            text(run, &mut out).unwrap();
            String::from_utf8(out)
                .unwrap()
                .lines()
                .last()
                .unwrap()
                .to_string()
        };
        let mut run = sample(&media, &r, EXIT_OK);
        assert_eq!(last(&run), "Everything in the backup was restored.");
        run.stopped = Some("no space");
        run.exit = EXIT_FAILED;
        assert!(last(&run).starts_with("Stopped: no space."));
    }

    #[test]
    fn json_has_every_field_and_the_exact_bytes_of_an_odd_name() {
        let (media, mut r) = (no_media(), Report::default());
        r.incomplete(Item::about(Code::BadName, b"a\xff", "why").in_set(0));
        r.incomplete(Item::general(Code::SetDamaged, "why"));
        let mut run = sample(&media, &r, r.exit());
        let v = json(&run);
        for key in ["generated", "version", "counts", "notes"] {
            assert!(v.get(key).is_some_and(|x| !x.is_null()), "{key}");
        }
        assert_eq!(v.get_str("format"), Some("bko-mondo-unpack"));
        assert_eq!(v.u64_at(&["exit"]), Some(4));
        assert!(v.get("stopped").unwrap().is_null());
        assert!(v.at(&["media", "serial"]).unwrap().is_null());
        let items = v.arr_at(&["incomplete", "items"]);
        assert_eq!(items[0].get_str("path"), Some("/a\u{fffd}"));
        assert_eq!(items[0].get_str("path_hex"), Some("2f61ff"));
        assert_eq!(items[0].get_u64("set"), Some(0));
        assert!(items[1].get("path").unwrap().is_null());
        assert!(items[1].get("set").unwrap().is_null());
        run.dry_run = true;
        assert!(json(&run).get("counts").unwrap().is_null());
        // What is printed is JSON.
        crate::json::parse(&json(&run).pretty()).unwrap();
        let e = error(3, &Refusal::new("target", "x").into());
        assert_eq!(e.get_str("format"), Some("bko-mondo-error"));
        assert!(e.get("generated").is_some());
        assert!(e.get("needs").unwrap().is_null() && e.get("faults").unwrap().is_null());
    }

    #[test]
    fn what_cannot_be_seen_is_shown() {
        assert_eq!(plain("a\nb\x1b"), "a?b?");
        // Right to left, and no width at all.
        assert_eq!(plain("a\u{202e}b\u{200b}"), "a\\u{202e}b\\u{200b}");
        assert_eq!(plain("caf\u{e9} \u{4e2d}"), "caf\u{e9} \u{4e2d}");
    }

    #[test]
    fn the_date_is_right_around_leap_days() {
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(rfc3339(4_107_542_399), "2100-02-28T23:59:59Z");
    }
}
