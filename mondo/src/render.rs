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
    // autoreviewed: original kept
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
    // autoreviewed: original kept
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
    // autoreviewed: original kept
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
    // autoreviewed: original kept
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
    // autoreviewed: original kept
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
    use crate::json::parse;
    use crate::layout::room::{Place, WHY};
    use crate::layout::{Fault, Need as Question};
    use crate::media::{Format, Medium, Place as At, Records, SetFile};
    use crate::report::{Code, Counts, EXIT_FAILED, EXIT_NO_ROOM, EXIT_OK, LIST_MAX, Refusal};
    use crate::room::{Fits, Holds, Need, Volume};
    use std::collections::BTreeMap;

    pub(crate) fn no_media() -> Media {
        // autorewritten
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

    /// One medium with two sets, and all that can be known of it.
    fn some_media() -> Media {
        // autorewritten
        let set = |number| SetFile {
            number,
            format: Format::Afio,
            codec: None,
            place: a_place(),
            size: 1,
            filelist: None,
            xattrs: None,
            acls: None,
        };
        Media {
            discs: vec![Medium {
                number: 1,
                dir: "/media/1".into(),
            }],
            serial: Some("a serial".into()),
            records: Records {
                made: Some("on\nMonday".into()),
                ..Records::default()
            },
            sets: vec![set(0), set(1)],
            ..no_media()
        }
    }

    fn a_place() -> At {
        At {
            medium: 0,
            rel: "archives/0".into(),
        }
    }

    /// A file system, and files that take so many percent of it.
    pub(crate) fn fill(percent: u64) -> Fill {
        // autorewritten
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

    /// An `unpack` that got to its end.
    fn sample<'a>(media: &'a Media, report: &'a Report) -> Run<'a> {
        // autorewritten
        Run {
            command: "unpack",
            dry_run: false,
            media,
            target: Some(Path::new("/mnt/t")),
            report,
            stopped: None,
            exit: report.exit(),
            look_at: None,
            room: None,
        }
    }

    /// One item of each form, and one too many.
    fn losses() -> Report {
        let mut r = Report::default();
        r.incomplete(Item::about(Code::NotInSet, b"a\nEverything", "b\x1b[2J\nc").in_set(3));
        r.incomplete(Item::about(Code::BadName, b"a\xff", "why").in_set(0));
        r.incomplete(Item::about(Code::Owner, b"", "of the root"));
        r.incomplete(Item::general(Code::SetDamaged, "a set"));
        r.incomplete(Item::general(Code::SetDamaged, "x".repeat(LIST_MAX)));
        r.note(Item::general(Code::Records, "odd"));
        r
    }

    /// No two the same, and none that is one.
    fn many() -> Counts {
        // autorewritten
        Counts {
            sets: 2,
            files: 3,
            big_files: 4,
            dirs: 5,
            symlinks: 6,
            hard_links: 7,
            devices: 8,
            specials: 9,
            xattrs: 10,
            acls: 11,
            bytes: 12,
            unsummed: 13,
            unsummed_bytes: 14,
        }
    }

    /// Something to look at in the restored system.
    fn point() -> Value {
        Obj::new()
            .set("code", "x")
            .set("what", "the entry\nof ubuntu")
            .set("risk", "it isn't found")
            .build()
    }

    fn shown(run: &Run<'_>) -> String {
        let mut out = Vec::new();
        text(run, &mut out).unwrap();
        String::from_utf8(out).unwrap()
    }

    /// DOC without what differs from run to run and from version to version.
    fn lasting(mut doc: Value) -> Value {
        assert_eq!(doc.get_str("version"), Some(env!("CARGO_PKG_VERSION")));
        doc.put("version", "ours");
        doc.put("generated", "then");
        doc
    }

    #[test]
    fn the_text_has_all_parts_in_order_and_no_name_can_forge_a_line() {
        // autorewritten
        let (media, mut report) = (some_media(), losses());
        report.counts = many();
        let (points, fills) = ([point()], [fill(97)]);
        let run = Run {
            target: Some(Path::new("/mnt/a\nb")),
            look_at: Some(&points),
            room: Some(&fills),
            ..sample(&media, &report)
        };
        let want = "\
Mondo backup: 1 medium, 2 file sets, 0 big files, made on?Monday
Target: /mnt/a\\012b

Not as in the backup (5):
  /a\\012Everything: b?[2J?c (set 3)
  /a\\377: why (set 0)
  /: of the root
  a set
  and 1 more, too many to list

Notes (1):
  odd

Restored: 2 sets, 3 files, 4 big files, 5 directories, 6 symbolic links, 7 hard links, 8 devices, \
9 FIFOs and sockets, 10 extended attributes, 11 ACLs, 12 bytes

Room for the files:
  / (ext4 on vda1): the files take about 9.5 KiB, and it holds 9.8 KiB: they fit

Check these now:
  the entry?of ubuntu
      if wrong:  it isn't found

Finished, but the restore is incomplete: not everything is as in the backup, see above.
";
        assert_eq!(shown(&run), want);

        // A full disk is noticed wherever it comes, and all before it is written.
        for room in 0..want.len() {
            let mut out = vec![0; room];
            assert!(text(&run, &mut out.as_mut_slice()).is_err(), "{room}");
            assert_eq!(out, want.as_bytes()[..room]);
        }
    }

    #[test]
    fn the_text_of_a_check_that_found_nothing_is_short() {
        // autorewritten
        let mut media = some_media();
        media.sets.pop();
        media.records.made = None;
        let mut report = Report::default();
        report.counts = Counts {
            sets: 1,
            files: 1,
            big_files: 1,
            dirs: 1,
            symlinks: 1,
            hard_links: 1,
            devices: 1,
            specials: 1,
            xattrs: 1,
            acls: 1,
            bytes: 1,
            ..Counts::default()
        };
        let run = Run {
            command: "check",
            target: None,
            look_at: Some(&[]),
            ..sample(&media, &report)
        };
        let want = "\
Mondo backup: 1 medium, 1 file set, 0 big files

Read: 1 set, 1 file, 1 big file, 1 directory, 1 symbolic link, 1 hard link, 1 device, \
1 FIFO or socket, 1 extended attribute, 1 ACL, 1 byte

No damage found in the backup.
";
        assert_eq!(shown(&run), want);
    }

    #[test]
    fn a_list_with_nothing_but_what_is_too_much_is_there() {
        // autorewritten
        let (media, mut report) = (no_media(), Report::default());
        report.incomplete(Item::general(Code::SetDamaged, "x".repeat(LIST_MAX)));
        let run = Run {
            command: "check",
            ..sample(&media, &report)
        };
        let want = "\
Mondo backup: 0 media, 0 file sets, 0 big files
Target: /mnt/t

Damaged or missing (1):
  and 1 more, too many to list

Read: 0 sets, ";
        assert!(shown(&run).starts_with(want), "{}", shown(&run));
    }

    #[test]
    fn what_to_do_about_the_room_comes_after_all_file_systems() {
        // autorewritten
        let (media, report) = (no_media(), Report::default());
        let fills = [fill(98), fill(97), fill(101)];
        let run = Run {
            command: "check",
            room: Some(&fills),
            ..sample(&media, &report)
        };
        let [unsure, yes, no] = &fills;
        let want = format!(
            "\n\nRoom for the files:\n  {}\n  {}\n  {}\n  \
             That can be more than on the old machine, since {WHY}.\n  \
             What to do: {}.\n  What to do: {}.\n\nBackup: ",
            unsure.text(),
            yes.text(),
            no.text(),
            unsure.remedy().unwrap(),
            no.remedy().unwrap(),
        );
        assert!(shown(&run).contains(&want), "{}", shown(&run));
        let room = Value::from(fills.iter().map(Fill::json).collect::<Vec<_>>());
        assert_eq!(json(&run).get("room"), Some(&room));
    }

    #[test]
    fn the_end_of_a_check_says_whether_the_files_fit() {
        // autorewritten
        let (media, good) = (no_media(), Report::default());
        let mut bad = Report::default();
        bad.incomplete(Item::general(Code::SetDamaged, "x"));
        let (yes, unsure, no) = (fill(97), fill(98), fill(101));
        let whole = "\nBackup: no damage found.\n";
        let broken = "\nBackup: something is damaged or missing: see above.\n";
        let fit = "Room: the files fit on the layout's file systems.\n";
        let perhaps = "Room: it ISN'T CERTAIN that the files fit on the layout's file systems.  \
                       What to do is above.\n";
        let not = "Room: the files DON'T FIT on the layout's file systems.  What to do is above.\n";
        for (report, fills, want) in [
            (&good, vec![], [whole, fit]),
            (&good, vec![yes.clone()], [whole, fit]),
            (&good, vec![yes.clone(), unsure.clone()], [whole, perhaps]),
            (&good, vec![unsure.clone(), yes.clone()], [whole, perhaps]),
            (&good, vec![unsure.clone(), no.clone()], [whole, not]),
            (&good, vec![no.clone(), unsure], [whole, not]),
            (&bad, vec![yes], [broken, fit]),
            (&bad, vec![no], [broken, not]),
        ] {
            let all_fit = fills.iter().all(|f| f.fits() == Fits::Yes);
            let run = Run {
                command: "check",
                exit: if all_fit { report.exit() } else { EXIT_NO_ROOM },
                room: Some(&fills),
                ..sample(&media, report)
            };
            let out = shown(&run);
            assert!(out.ends_with(&want.concat()), "{out}");
            assert_eq!(out.contains("What to do: "), !all_fit, "{out}");
            assert!(out.contains("\nRoom for the files:\n"), "{out}");
            assert_eq!(json(&run).arr_at(&["room"]).len(), fills.len());
        }
    }

    #[test]
    fn the_last_line_says_how_it_ended() {
        // autorewritten
        let (media, good) = (no_media(), Report::default());
        let mut bad = Report::default();
        bad.incomplete(Item::general(Code::SetDamaged, "x"));
        for (command, dry_run, report, want) in [
            ("check", false, &good, "No damage found in the backup."),
            (
                "check",
                false,
                &bad,
                "Something is damaged or missing in the backup: see above.",
            ),
            (
                "unpack",
                false,
                &good,
                "Everything in the backup was restored.",
            ),
            (
                "unpack",
                false,
                &bad,
                "Finished, but the restore is incomplete: not everything is as in the backup, see \
                 above.",
            ),
            (
                "unpack",
                true,
                &good,
                "Dry run: nothing was written.  The restore could start.",
            ),
            (
                "unpack",
                true,
                &bad,
                "Dry run: nothing was written.  The restore could start, but the backup isn't \
                 whole.",
            ),
        ] {
            let mut run = Run {
                command,
                dry_run,
                ..sample(&media, report)
            };
            let out = shown(&run);
            assert!(out.ends_with(&format!("\n\n{want}\n")), "{out}");
            // Nothing was restored that could be counted.
            assert_eq!(out.contains(" 0 files, "), !dry_run, "{out}");

            run.stopped = Some("no\nspace");
            run.exit = EXIT_FAILED;
            let want = "\n\nStopped: no?space.  The rest wasn't tried, and the target can't be \
                        used as it is: make its file systems again.\n";
            assert!(shown(&run).ends_with(want), "{}", shown(&run));
        }
    }

    #[test]
    fn json_has_every_field_and_the_exact_bytes_of_an_odd_name() {
        // autorewritten
        let (media, mut report) = (some_media(), losses());
        report.counts = many();
        let points = [point()];
        let run = Run {
            stopped: Some("no\nspace"),
            look_at: Some(&points),
            ..sample(&media, &report)
        };
        let doc = json(&run);
        // What is printed is JSON.
        assert_eq!(parse(&doc.pretty()).as_ref(), Ok(&doc));
        let want = r#"{
            "format": "bko-mondo-unpack", "schema": 1, "version": "ours", "generated": "then",
            "exit": 4, "dry_run": false, "target": "/mnt/t",
            "media": {
                "count": 1, "serial": "a serial", "made": "on\nMonday", "sets": 2,
                "big_files": 0, "attribute_lists": false
            },
            "stopped": "no\nspace",
            "counts": {
                "sets": 2, "files": 3, "big_files": 4, "dirs": 5, "symlinks": 6,
                "hard_links": 7, "devices": 8, "specials": 9, "xattrs": 10, "acls": 11,
                "bytes": 12, "no_checksum": 13, "no_checksum_bytes": 14
            },
            "incomplete": {
                "items": [
                    {
                        "code": "not_in_set", "path": "/a\nEverything", "path_hex": null,
                        "set": 3, "text": "b\u001b[2J\nc"
                    },
                    {
                        "code": "bad_name", "path": "/a\ufffd", "path_hex": "2f61ff",
                        "set": 0, "text": "why"
                    },
                    {
                        "code": "owner", "path": "/", "path_hex": null,
                        "set": null, "text": "of the root"
                    },
                    {
                        "code": "set_damaged", "path": null, "path_hex": null,
                        "set": null, "text": "a set"
                    }
                ],
                "unlisted": 1
            },
            "notes": {
                "items": [
                    {
                        "code": "records", "path": null, "path_hex": null,
                        "set": null, "text": "odd"
                    }
                ],
                "unlisted": 0
            },
            "check_now": [
                {"code": "x", "what": "the entry\nof ubuntu", "risk": "it isn't found"}
            ],
            "room": null
        }"#;
        assert_eq!(lasting(doc), parse(want).unwrap());
    }

    #[test]
    fn what_is_not_there_is_null_in_the_json() {
        // autorewritten
        let (media, report) = (no_media(), Report::default());
        let mut run = Run {
            command: "check",
            dry_run: true,
            target: None,
            ..sample(&media, &report)
        };
        let want = r#"{
            "format": "bko-mondo-check", "schema": 1, "version": "ours", "generated": "then",
            "exit": 0, "dry_run": true, "target": null,
            "media": {
                "count": 0, "serial": null, "made": null, "sets": 0, "big_files": 0,
                "attribute_lists": false
            },
            "stopped": null, "counts": null,
            "incomplete": {"items": [], "unlisted": 0},
            "notes": {"items": [], "unlisted": 0},
            "check_now": null, "room": null
        }"#;
        assert_eq!(lasting(json(&run)), parse(want).unwrap());

        // Looked for, and nothing found.
        run.look_at = Some(&[]);
        run.room = Some(&[]);
        let doc = json(&run);
        for key in ["check_now", "room"] {
            assert_eq!(doc.get(key), Some(&Value::Arr(Vec::new())), "{key}");
        }
    }

    #[test]
    fn one_attribute_list_is_enough() {
        // autorewritten
        let has_lists = |change: fn(&mut Media)| {
            let mut m = some_media();
            change(&mut m);
            media(&m).build().get_bool("attribute_lists")
        };
        assert_eq!(has_lists(|_| ()), Some(false));
        assert_eq!(has_lists(|m| m.big_xattrs = Some(a_place())), Some(true));
        assert_eq!(has_lists(|m| m.big_acls = Some(a_place())), Some(true));
        assert_eq!(
            has_lists(|m| m.sets[1].xattrs = Some(a_place())),
            Some(true)
        );
        assert_eq!(has_lists(|m| m.sets[1].acls = Some(a_place())), Some(true));
    }

    #[test]
    fn a_run_that_never_started_has_a_document_too() {
        // autorewritten
        let mut stop = Stop::from(Refusal::new("target", "x\ny"));
        let want = r#"{
            "format": "bko-mondo-error", "schema": 1, "version": "ours", "generated": "then",
            "exit": 3, "code": "target", "text": "x\ny", "needs": null, "faults": null
        }"#;
        assert_eq!(lasting(error(3, &stop)), parse(want).unwrap());

        let question = |name: &str, offer: Option<&str>| Question {
            name: name.into(),
            why: "it isn't recorded".into(),
            offer: offer.map(Into::into),
        };
        stop.needs = vec![question("a", Some("1")), question("b", None)];
        stop.faults = vec![Fault {
            path: "storage.disks".into(),
            text: "empty".into(),
        }];
        let want = r#"{
            "format": "bko-mondo-error", "schema": 1, "version": "ours", "generated": "then",
            "exit": 3, "code": "target", "text": "x\ny",
            "needs": [
                {"name": "a", "why": "it isn't recorded", "offer": "1"},
                {"name": "b", "why": "it isn't recorded", "offer": null}
            ],
            "faults": [{"path": "storage.disks", "text": "empty"}]
        }"#;
        assert_eq!(lasting(error(3, &stop)), parse(want).unwrap());
    }

    #[test]
    fn a_document_says_when_it_was_made() {
        let now = || {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
            rfc3339(now.as_secs())
        };
        let before = now();
        let doc = head("x", EXIT_OK).build();
        let made = doc.get_str("generated").unwrap();
        assert!(*before <= *made && *made <= *now(), "{made}");
    }

    #[test]
    fn what_cannot_be_seen_is_shown() {
        // Of the control characters one each of C0 and C1, and DEL.
        assert_eq!(plain("a\nb\x1bc\u{85}d\x7f"), "a?b?c?d?");
        // Right to left, and no width at all.
        assert_eq!(
            plain("a\u{202e}b\u{200b}\u{ad}"),
            "a\\u{202e}b\\u{200b}\\u{ad}"
        );
        assert_eq!(plain("caf\u{e9} \\ \u{4e2d}"), "caf\u{e9} \\ \u{4e2d}");
    }

    #[test]
    fn the_date_is_right_on_the_first_and_last_day_of_each_month() {
        // autorewritten
        assert_eq!(rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(rfc3339(23 * 3600), "1970-01-01T23:00:00Z");
        assert_eq!(rfc3339(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(rfc3339(4_107_542_399), "2100-02-28T23:59:59Z");
        assert_eq!(rfc3339(1_234_567_890), "2009-02-13T23:31:30Z");
        assert_eq!(rfc3339(u64::MAX), "584554051223-11-09T07:00:15Z");

        // After 400 years the calendar repeats itself.
        let mut secs = 0;
        for year in 1970..2371 {
            let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
            let february = if leap { 29 } else { 28 };
            let lengths = [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
            for (month, days) in (1..).zip(lengths) {
                let first = format!("{year}-{month:02}-01T00:00:00Z");
                assert_eq!(rfc3339(secs), first);
                secs += days * 86_400;
                let last = format!("{year}-{month:02}-{days}T23:59:59Z");
                assert_eq!(rfc3339(secs - 1), last);
            }
        }
    }
}
