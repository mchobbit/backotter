//! What Mondo left out of the backup by its path, and what it took of file
//! systems that lie over the restored one.  docs/design/mondo-layout.md, "Paths
//! that Mondo leaves out" and "Mounted snaps".

use super::facts::Facts;
use super::make::{Words, Work};
use super::{Level, OpenKind, Whence, refuse};
use crate::entry::show;
use std::collections::BTreeSet;

/// What Mondo 3.2.2 never saves (`mondo_makefilelist`), each by itself.
const ALWAYS: [&str; 11] = [
    "/var/cache/mondo",
    "/mnt/cdrom",
    "/mnt/floppy",
    MEDIA,
    "/tmp",
    "/selinux",
    "/proc",
    "/sys",
    "/run",
    "/dev/shm",
    "/var/cache/mindi",
];
/// The one of them that people keep files in.
const MEDIA: &str = "/media";
/// And those that the note names after it.
const OTHERS: [&str; 4] = ["/tmp", "/run", "/mnt/cdrom", "/mnt/floppy"];

/// Whether PATH is DIR or below it.
fn in_dir(dir: &str, path: &str) -> bool {
    let rest = path.strip_prefix(dir.trim_end_matches('/'));
    rest.is_some_and(|r| r.is_empty() || r.starts_with('/'))
}

/// The paths of LIST, which Mondo writes with a `|` between two.
fn paths(list: &str) -> impl Iterator<Item = &str> {
    list.split('|').filter(|p| p.starts_with('/'))
}

/// PATH as others are named: `/srv/` is `/srv`.
fn plain(path: &str) -> &str {
    match path.trim_end_matches('/') {
        "" => "/",
        p => p,
    }
}

/// What Mondo did with a directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seen {
    /// It listed what is in it.
    Read,
    /// It passed over it.  The empty directory itself is in the backup.
    Passed,
    /// It never came there.
    Never,
}

/// What the backup was made of, and what Mondo passed over there, both spelled as
/// Mondo had them.
struct Walk<'a> {
    from: Vec<&'a str>,
    not: Vec<&'a str>,
}

impl<'a> Walk<'a> {
    /// Of a backup that isn't known to be made of less than everything.
    fn of(facts: &'a Facts) -> Self {
        let not = paths(own_exclusions(facts).unwrap_or(""));
        Self {
            from: made_of(facts).unwrap_or_else(|| vec!["/"]),
            not: ALWAYS.into_iter().chain(not).collect(),
        }
    }

    /// The names under which `open_and_list_dir` comes from START down to AT, or
    /// `None` if it doesn't.  From `/srv/` it comes to `/srv//films`.
    fn names(start: &str, at: &str) -> Option<Vec<String>> {
        // autoreviewed: original kept
        let below = at.strip_prefix(start.trim_end_matches('/'))?;
        if !(below.is_empty() || below.starts_with('/')) {
            return None;
        }
        let mut all = vec![start.to_string()];
        for next in below.split('/').filter(|n| !n.is_empty()) {
            let up = &all[all.len() - 1];
            let up = if up == "/" { "" } else { up };
            all.push(format!("{up}/{next}"));
        }
        Some(all)
    }

    /// Mondo compares each name with its list as they are spelled, so that `/srv/`
    /// on it leaves out nothing, and `/media/usb` is read although `/media` is on it.
    fn seen(&self, at: &str) -> Seen {
        let mut seen = Seen::Never;
        for names in self.from.iter().filter_map(|f| Self::names(f, at)) {
            if !names.iter().any(|n| self.not.contains(&&n[..])) {
                return Seen::Read;
            }
            seen = Seen::Passed;
        }
        seen
    }

    /// What was saved although it is below one of DIRS, since the backup was made of
    /// it by name.
    fn after_all(&self, dirs: &[&str]) -> Vec<&'a str> {
        let mut all: Vec<&str> = self.from.iter().map(|f| plain(f)).collect();
        all.retain(|f| self.seen(f) == Seen::Read && dirs.iter().any(|d| *d != *f && in_dir(d, f)));
        all.dedup();
        all
    }

    fn everything(&self) -> bool {
        self.from.iter().any(|f| plain(f) == "/")
    }
}

/// The paths that the backup was made of (`-I`), or `None` if nothing says that,
/// or if it was made of a list of files.
fn made_of(facts: &Facts) -> Option<Vec<&str>> {
    let list = facts
        .include
        .as_deref()
        .filter(|_| facts.own_list.is_none())?;
    let all: Vec<&str> = list.split('|').filter(|p| !p.is_empty()).collect();
    // Then Mondo takes `/`.
    Some(if all.is_empty() { vec!["/"] } else { all })
}

/// What Mondo passed over, with its own list or without, or `None` if nothing says
/// that.  With a list of files it passes over nothing.
fn own_exclusions(facts: &Facts) -> Option<&str> {
    if facts.own_list.is_some() {
        return Some("");
    }
    facts.left_out.as_deref().or(facts.exclude.as_deref())
}

/// What whoever made the backup excluded, or `None` if nothing says that.
fn excluded<'a>(facts: &'a Facts, walk: &Walk<'a>) -> Option<Vec<&'a str>> {
    // autoreviewed: original kept
    // Mondo's own work goes in there too, under names of its own.
    let own = |p: &str| {
        let name = p.rsplit('/').next().unwrap_or_default();
        ["mondo.tmp.", "mondo.scratch."]
            .iter()
            .any(|o| name.starts_with(o))
    };
    // It would have passed over these in any case.
    let always = Walk {
        from: walk.from.clone(),
        not: ALWAYS.into(),
    };
    let mut all: Vec<&str> = Vec::new();
    for p in paths(own_exclusions(facts)?) {
        let at = plain(p);
        let other = always.seen(at) == Seen::Read && walk.seen(at) == Seen::Passed;
        if other && !own(p) && !all.contains(&p) {
            all.push(p);
        }
    }
    Some(all)
}

/// Whether whoever made the backup excluded the directory AT.
pub(super) fn is_excluded(facts: &Facts, at: &str) -> bool {
    let walk = Walk::of(facts);
    let all = excluded(facts, &walk).unwrap_or_default();
    walk.seen(at) == Seen::Passed && all.iter().any(|e| in_dir(e, at))
}

/// Whether Mondo passed over the directory AT, for whichever reason.
pub(super) fn not_read(facts: &Facts, at: &str) -> bool {
    Walk::of(facts).seen(at) != Seen::Read
}

/// Whether it is certain that Mondo looked at the directory AT, so that what
/// the backup lacks there wasn't there.
pub(super) fn was_read(facts: &Facts, at: &str) -> bool {
    let known = made_of(facts).is_some() && own_exclusions(facts).is_some();
    known && Walk::of(facts).seen(at) == Seen::Read
}

/// More of them nobody reads.
const PATHS_MAX: usize = 20;

pub(super) fn plan(work: &mut Work<'_>) {
    let text = left_out(work.facts);
    work.marks.note("left_out", text);
    part(work);
    images(work);
}

/// The note `left_out`.
fn left_out(facts: &Facts) -> String {
    // autorewritten
    let gone = "not in the backup, so gone after a restore: ";
    if facts.own_list.is_some() {
        return format!("{gone}whatever wasn't on the list of files that it was made from (`-J`)");
    }
    let walk = Walk::of(facts);
    let excluded = excluded(facts, &walk);
    let own = excluded.as_deref().unwrap_or_default();
    let lacks = |at: &&str| walk.seen(at) != Seen::Read;
    let others: Vec<&str> = OTHERS.into_iter().filter(lacks).collect();

    // Where people keep files comes first.
    let mut first = Vec::new();
    if lacks(&MEDIA) {
        first.push(format!("in {MEDIA}, which Mondo never saves"));
    }
    if !own.is_empty() {
        let own = list(own, PATHS_MAX);
        first.push(format!(
            "in {own}, which was excluded when the backup was made"
        ));
    }
    let first = first.join(", and ");
    let mut sentences = vec![match (&first[..], &others[..]) {
        ("", []) => "Mondo left out nothing that people keep files in".into(),
        ("", _) => format!("{gone}what was in {}", and(&others)),
        (_, []) => format!("{gone}whatever was {first}"),
        _ => format!(
            "{gone}whatever was {first}.  Nor is what was in {}",
            and(&others)
        ),
    }];

    let by_name = walk.after_all(&[&[MEDIA], &others[..], own].concat());
    if !by_name.is_empty() {
        sentences.push(format!(
            "But what was in {} is there: the backup was made of that by name",
            and(&by_name)
        ));
    }
    if !walk.everything() {
        sentences.push(format!(
            "And it was made of {} alone (`-I`), so what was beside that is gone too",
            list(&walk.from, PATHS_MAX)
        ));
    }
    if excluded.is_none() {
        let unknown = if facts.has_log() {
            "Mondo's log doesn't say whether more was excluded when the backup was made"
        } else {
            "Whether more was left out when the backup was made isn't known without Mondo's log"
        };
        sentences.push(unknown.into());
    }
    sentences.join(".  ")
}

/// `/a, /b and /c`.
fn and(all: &[&str]) -> String {
    match all {
        [first @ .., last] if !first.is_empty() => format!("{} and {last}", first.join(", ")),
        _ => all.join(", "),
    }
}

/// `/a, /b and 3 more`, with MOST of them by name.
fn list(all: &[&str], most: usize) -> String {
    let named: Vec<String> = all.iter().take(most).map(|p| show(p.as_bytes())).collect();
    let named = named.join(", ");
    match all.len().saturating_sub(most) {
        0 => named,
        more => format!("{named} and {more} more"),
    }
}

/// `names::TOP`, as paths.
const TOP: [&str; 13] = [
    "/bin", "/dev", "/home", "/lib", "/lib64", "/opt", "/proc", "/root", "/run", "/sbin", "/srv",
    "/sys", "/tmp",
];
/// And the four that hold the system itself.  Without files in each no layout is made
/// (`refuse::whole`), so only the log can tell that some are missing.
const INSIDE: [&str; 4] = ["/boot", "/etc", "/usr", "/var"];
/// What of both the kernel, the initramfs and the first program need.
const TO_START: [&str; 11] = [
    "/bin", "/boot", "/dev", "/etc", "/lib", "/lib64", "/proc", "/run", "/sbin", "/sys", "/usr",
];

const GONE: &str =
    "whatever wasn't saved is gone after a restore: it must come from another backup";
const NO_START: &str = "the restored system may not start before the missing directories are there \
                        again.  And whatever else wasn't saved is gone: it must come from another \
                        backup";

/// A backup of less than the whole system, as far as it is known.  Mondo writes full
/// records into every one.
fn part(work: &mut Work<'_>) {
    // autorewritten
    let facts = work.facts;
    let walk = Walk::of(facts);
    let made = made_of(facts).is_some();
    let beside = beside(facts, &walk, made && !walk.everything());
    // What Mondo left out is on the log's first line, the rest can be cut off.
    let log = made || facts.has_log() || own_exclusions(facts).is_some();
    let (from, told) = if log {
        ((Whence::Log, "Mondo's log"), by_log(facts, &walk, &beside))
    } else {
        ((Whence::Derived, "the file lists"), by_names(&beside))
    };
    let Some((kind, what, why)) = told else {
        return;
    };
    let (risk, level) = if beside.starts() {
        (GONE, None)
    } else {
        (NO_START, Some(Level::Start))
    };
    let words = Words {
        what,
        why,
        risk: risk.into(),
        level,
        ..Words::default()
    };
    work.marks.open("part_saved", kind, Vec::new(), from, words);
}

/// The kind of the open point, what it says, and why.
type Told = (OpenKind, String, String);

fn unsure(why: String) -> Told {
    let what = "it isn't certain that the whole system is in the backup";
    (OpenKind::Possible, what.into(), why)
}

/// What Mondo's log says of it, and what is in the backup or not against that.
fn by_log(facts: &Facts, walk: &Walk<'_>, beside: &Beside<'_>) -> Option<Told> {
    // autorewritten
    let Beside { gone, parts, more } = beside;
    let lacks = match &gone[..] {
        [] => String::new(),
        [one] => format!(".  Not in the backup is {one}"),
        _ => format!(".  Not in the backup are {}", and(gone)),
    };
    if let Some(file) = &facts.own_list {
        let what = format!(
            "the backup was made from a list of files, {} (`-J`), so it may lack some of the \
             system",
            show(file.as_bytes())
        );
        let why = format!("Mondo's log says so, and the list isn't in the backup{lacks}");
        return Some((OpenKind::LeftOut, what, why));
    }
    if made_of(facts).is_none() {
        return Some(unsure(format!(
            "Mondo's log doesn't say which directories it was made of, or from which list of \
             files{lacks}"
        )));
    }
    if walk.everything() {
        // A system can do without /srv.
        if gone.is_empty() || (beside.starts() && !looks_damaged(walk)) {
            return None;
        }
        let none = gone.join(", no ");
        return Some(unsure(format!(
            "Mondo's log says that everything was saved, and yet there is no {none}"
        )));
    }
    let of = list(&walk.from, PATHS_MAX);
    if !more.is_empty() {
        return Some(unsure(format!(
            "Mondo's log says that it was made of {of} alone, and yet it has {} too{lacks}",
            and(more)
        )));
    }
    if gone.is_empty() && parts.is_empty() {
        // `left_out` says enough.
        return None;
    }
    let what = format!("not the whole system is in the backup: it was made of {of} alone (`-I`)");
    let mut why = vec![String::from("Mondo's log has these paths")];
    if !gone.is_empty() {
        why.push(format!("not {}", and(gone)));
    }
    if !parts.is_empty() {
        why.push(format!("only a part of {}", and(parts)));
    }
    Some((OpenKind::LeftOut, what, why.join(", and ")))
}

/// What the names in the backup say, where there is no log.
fn by_names(beside: &Beside<'_>) -> Option<Told> {
    // autorewritten
    if beside.gone.is_empty() {
        return None;
    }
    let none = format!("it has no {}", beside.gone.join(", no "));
    if beside.starts() {
        return Some(unsure(format!(
            "{none}, and nearly every system has that.  What it was made of only Mondo's log \
             would say"
        )));
    }
    let what = format!("not the whole system is in the backup: {none}");
    let why = "every system has that, and an ordinary backup too.  What this one was made of only \
               Mondo's log would say";
    Some((OpenKind::LeftOut, what, why.into()))
}

/// Whether a list that has `/` has more that nobody names beside it: what Mondo comes to
/// from there, or what is no path.  It can be one of some directories, damaged.
fn looks_damaged(walk: &Walk<'_>) -> bool {
    let root = Walk {
        from: vec!["/"],
        not: walk.not.clone(),
    };
    let needless = |f: &str| !f.starts_with('/') || root.seen(f) == Seen::Read;
    walk.from.iter().any(|f| plain(f) != "/" && needless(f))
}

/// What a backup of less than everything lacks, of what every system has and of what was
/// mounted.
#[derive(Default)]
struct Beside<'a> {
    gone: Vec<&'a str>,
    /// Of these it was made of something below them alone.
    parts: Vec<&'a str>,
    /// These are there, although the log's list doesn't have them.
    more: Vec<&'a str>,
}

impl Beside<'_> {
    /// Whether the restored system has what it needs to start.
    fn starts(&self) -> bool {
        let mut lacking = self.gone.iter().chain(&self.parts);
        !lacking.any(|at| TO_START.contains(at))
    }
}

/// LISTED: the log has a list of what the backup was made of, and not everything.
fn beside<'a>(facts: &'a Facts, walk: &Walk<'_>, listed: bool) -> Beside<'a> {
    // autorewritten
    // A backup with nothing in one of `INSIDE` was refused before (`partial_backup`).
    let there = |at: &str| {
        let kept = facts.names.kept.contains_key(refuse::slashless(at));
        kept || INSIDE.contains(&at) || refuse::files_at(facts, at) > 0
    };
    let mut top = [&TOP[..], &INSIDE[..]].concat();
    top.sort_unstable();
    // Where nothing says what the backup was made of `mount_empty` will do.
    let known = listed || facts.own_list.is_some();
    let rows = facts.mountlist.here().filter(|_| known);
    let mounts = rows.into_iter().flatten().map(|r| r.mount.as_str());

    let mut all = Beside::default();
    for at in top.into_iter().chain(mounts) {
        let is_dir = at.starts_with('/') && at != "/";
        // What is below a missing directory is missing with it.
        let told = all.gone.iter().any(|g| in_dir(g, at))
            || all.parts.contains(&at)
            || all.more.contains(&at);
        let reached = listed && walk.seen(at) != Seen::Never;
        if !is_dir || told || reached {
            continue;
        }
        if listed && walk.from.iter().any(|f| in_dir(at, f)) {
            all.parts.push(at);
        } else if !there(at) {
            all.gone.push(at);
        } else if listed {
            all.more.push(at);
        }
    }
    all
}

/// Snaps in one note: there can be dozens.
const IMAGES_MAX: usize = 5;

/// How an image is mounted that a snap comes in.
pub(super) const IMAGE: &str = "squashfs";

/// Where an image was mounted, a snap's as a rule, of which the backup has files,
/// and how many each has.
pub(super) fn images_with_files(facts: &Facts) -> Vec<(&str, u64)> {
    // autorewritten
    let mounts = facts.mounts.here().into_iter().flatten();
    let mounts = mounts.map(|m| (m.fstype.as_str(), m.target.as_str()));
    let df = facts.df.here().into_iter().flatten();
    let df = df.map(|d| (d.kind.as_str(), d.target.as_str()));
    let images = mounts.chain(df).filter(|(kind, _)| *kind == IMAGE);
    // Most are in both.
    let places: BTreeSet<&str> = images.map(|(_, at)| at).collect();
    let count = |at| (at, refuse::files_at(facts, at));
    let all = places.into_iter().map(count);
    all.filter(|(_, files)| *files > 0).collect()
}

/// Mondo goes by the path alone, not by what is mounted there: so it takes the
/// files of every snap, and they are restored below the directory on which
/// snapd mounts the snap again.
fn images(work: &mut Work<'_>) {
    // autorewritten
    let all = images_with_files(work.facts);
    if all.is_empty() {
        return;
    }
    let (places, files): (Vec<&str>, Vec<u64>) = all.into_iter().unzip();
    let text = format!(
        "images such as snaps were mounted on {}, and Mondo saves what is in them like any other \
         files: {} files and directories.  They are restored too and take room, but as soon as \
         the images are mounted again, nobody sees them",
        list(&places, IMAGES_MAX),
        files.iter().sum::<u64>()
    );
    work.marks.note("snaps", text);
}

#[cfg(test)]
mod tests {
    use super::super::Found;
    use super::super::fdisk::TableKind;
    use super::super::testing::*;
    use super::*;
    use crate::json::Value;

    fn note(v: &Value, code: &str) -> Option<String> {
        let mut all = v.arr_at(&["mondo", "notes"]).iter();
        let n = all.find(|n| n.get_str("code") == Some(code));
        n.map(|n| n.get_str("text").unwrap().to_string())
    }

    fn text(f: &Facts) -> String {
        note(&made(f, &[]), "left_out").unwrap()
    }

    /// The line of debian13-old's log.
    const LINE: &str = "/var/cache/mondo||/mnt/work/tmp/mondo.tmp.mfWdfE|/mnt/work/scratch/\
                        mondo.scratch.YMF6B7|.|..|/mnt/cdrom|/mnt/floppy|/media|/tmp|/selinux|\
                        /proc|/sys|/run|/dev/shm|/var/cache/mindi||/mnt/work|";

    #[test]
    fn what_was_excluded_is_told() {
        // autoreviewed: original kept
        let mut f = deb();
        f.left_out = Some(LINE.into());
        let want = "not in the backup, so gone after a restore: whatever was in /media, which \
                    Mondo never saves, and in /mnt/work, which was excluded when the backup was \
                    made.  Nor is what was in /tmp, /run, /mnt/cdrom and /mnt/floppy";
        assert_eq!(text(&f), want);
        // By the user's list alone, as in a log that is cut.
        (f.left_out, f.exclude) = (None, Some("|/mnt/work".into()));
        assert_eq!(text(&f), want);
        // Nothing of the user's, and no word of it.
        f.exclude = Some("|/tmp/x|/media".into());
        assert!(!text(&f).contains("excluded"), "{}", text(&f));
        f.exclude = None;
        let end = "Mondo's log doesn't say whether more was excluded when the backup was made";
        assert!(text(&f).ends_with(end), "{}", text(&f));
        let end =
            "Whether more was left out when the backup was made isn't known without Mondo's log";
        let without = text(&no_log(f.clone()));
        assert!(without.ends_with(end), "{without}");
        let many: Vec<String> = (0..30).map(|i| format!("/srv/{i}")).collect();
        f.exclude = Some(many.join("|"));
        let text = text(&f);
        assert!(text.contains("/srv/19 and 10 more, which was"), "{text}");
        assert!(!text.contains("/srv/20"), "{text}");
    }

    #[test]
    fn what_mondo_looked_at() {
        // autoreviewed: original kept
        let mut f = deb();
        f.left_out = Some(LINE.into());
        for (at, read, out) in [
            ("/home", true, false),
            ("/", true, false),
            ("/mnt/work", false, true),
            ("/mnt/work/a", false, true),
            ("/mnt/workshop", true, false),
            ("/media/usb", false, false),
        ] {
            assert_eq!(was_read(&f, at), read, "{at}");
            assert_eq!(is_excluded(&f, at), out, "{at}");
        }
        f.include = Some("|/etc|/srv".into());
        assert!(!was_read(&f, "/home") && was_read(&f, "/srv/a"));
        for (include, read) in [
            (Some("/"), true),
            (Some("|/"), true),
            (Some(""), true),
            (None, false),
        ] {
            f.include = include.map(Into::into);
            assert_eq!(was_read(&f, "/home"), read, "{include:?}");
        }
        f.include = Some("/".into());
        let mut by_list = f.clone();
        by_list.own_list = Some("/root/files".into());
        assert!(!was_read(&by_list, "/home") && !is_excluded(&by_list, "/mnt/work"));
        (f.left_out, f.exclude) = (None, None);
        assert!(!was_read(&f, "/home"));
    }

    /// Mondo compares the paths as they are spelled.
    #[test]
    fn a_path_counts_as_it_is_spelled() {
        // autoreviewed: original kept
        let mut f = deb();
        f.exclude = Some("|/srv/|/opt".into());
        assert!(was_read(&f, "/srv") && !is_excluded(&f, "/srv"));
        let want = ", and in /opt, which was excluded when the backup was made.  Nor is";
        assert!(text(&f).contains(want), "{}", text(&f));
        // By name it is read, although what is above it isn't.
        f.include = Some("|/|/media/data|/opt/a".into());
        assert!(was_read(&f, "/media/data/x") && !was_read(&f, "/media/usb"));
        assert!(was_read(&f, "/opt/a") && !is_excluded(&f, "/opt/a"));
        assert!(!was_read(&f, "/opt/b") && is_excluded(&f, "/opt/b"));
        let want = "whatever was in /media, which Mondo never saves, and in /opt, which was \
                    excluded when the backup was made.  Nor is what was in /tmp, /run, /mnt/cdrom \
                    and /mnt/floppy.  But what was in /media/data and /opt/a is there: the backup \
                    was made of that by name";
        assert!(text(&f).ends_with(want), "{}", text(&f));
        f.exclude = Some("|/media/data".into());
        assert!(!was_read(&f, "/media/data"), "{}", text(&f));
        // `/media/` isn't the `/media` of Mondo's list, and below it a name has two slashes.
        f.include = Some("|/|/media/".into());
        assert!(was_read(&f, "/media") && was_read(&f, "/media/data"));
        let want = "not in the backup, so gone after a restore: what was in /tmp, /run, \
                    /mnt/cdrom and /mnt/floppy";
        assert_eq!(text(&f), want);
        // Nothing of the user's list was on the way.
        f.include = Some("|/etc|/usr".into());
        f.exclude = Some("|/srv/films|/usr/src".into());
        assert!(!text(&f).contains("/srv/films"), "{}", text(&f));
        assert!(
            text(&f).contains(", and in /usr/src, which was excluded"),
            "{}",
            text(&f)
        );
        // With `/media` by name Mondo goes by its own list all the same.
        f.include = Some("|/|/media".into());
        assert!(!was_read(&f, "/media"));
    }

    /// What of F is told as `part_saved`: level, what and why.
    fn less(f: &Facts) -> Option<[String; 3]> {
        let v = made(f, &[]);
        let mut all = v.arr_at(&["mondo", "open"]).iter();
        let o = all.find(|o| o.get_str("code") == Some("part_saved"))?;
        Some(["level", "what", "why"].map(|k| o.get_str(k).unwrap().to_string()))
    }

    /// F as a backup of the directories in LIST alone, `/bin|/etc`.
    fn only(f: &mut Facts, list: &str) {
        f.include = Some(format!("|{list}"));
        f.names
            .kept
            .retain(|n, _| n.contains('/') || list.split('|').any(|l| l[1..] == *n));
    }

    const REVIEWED: &str = "/bin|/boot|/etc|/lib|/lib64|/sbin|/usr|/var";

    #[test]
    fn a_backup_of_some_directories_is_told_of() {
        // autoreviewed: original kept
        assert_eq!(less(&deb()), None);
        let mut f = deb();
        only(&mut f, REVIEWED);
        let [level, what, why] = less(&f).unwrap();
        assert_eq!(level, "start");
        let list = REVIEWED.replace('|', ", ");
        let want =
            format!("not the whole system is in the backup: it was made of {list} alone (`-I`)");
        assert_eq!(what, want);
        let want = "Mondo's log has these paths, and not /dev, /home, /opt, /proc, /root, /run, \
                    /srv, /sys and /tmp";
        assert_eq!(why, want);
        let text = text(&f);
        let want =
            format!("And it was made of {list} alone (`-I`), so what was beside that is gone too");
        assert!(text.ends_with(&want), "{text}");
        // It would start.
        let to_start = format!("{REVIEWED}|/dev|/proc|/run|/sys|/tmp");
        only(&mut f, &to_start);
        keep(&mut f, "dev proc run sys tmp");
        let [level, _, why] = less(&f).unwrap();
        assert_eq!(
            (&level[..], why.contains("not /home, /opt, /root and /srv")),
            ("loss", true)
        );
    }

    #[test]
    fn a_list_of_everything_is_no_alarm() {
        // autoreviewed: original kept
        let mut f = deb();
        let all = format!("{REVIEWED}|/dev|/home|/opt|/proc|/root/|/run|/srv|/sys|/tmp");
        f.include = Some(format!("|{all}"));
        assert_eq!(less(&f), None);
        assert!(text(&f).contains("so what was beside that is gone too"));
        // But for a disk that was mounted beside them.
        f = data(f, 0);
        let [level, _, why] = less(&f).unwrap();
        assert_eq!(
            (&level[..], &why[..]),
            ("loss", "Mondo's log has these paths, and not /data")
        );
        assert_eq!(less(&data(deb(), 0)), None);
        // It is in the backup all the same, so what the log says isn't all.
        let [level, what, why] = less(&data(f.clone(), 7)).unwrap();
        assert_eq!((&level[..], &what[..]), ("loss", UNSURE));
        assert!(why.ends_with(" alone, and yet it has /data too"), "{why}");
        f.include = Some(format!("|{all}|/data"));
        assert_eq!(less(&data(f.clone(), 7)), None);
        assert_eq!(less(&data(f, 0)), None);
    }

    const UNSURE: &str = "it isn't certain that the whole system is in the backup";

    /// Of a directory, or of a disk, that was saved only in part the backup has files, so
    /// only the log can tell.
    #[test]
    fn a_part_of_a_directory_is_told_of() {
        // autoreviewed: original kept
        let top = "/bin|/dev|/home|/lib|/lib64|/opt|/proc|/root|/run|/sbin|/srv|/sys|/tmp";
        let of = |more: &str| {
            let mut f = data(deb(), 7);
            f.include = Some(format!("|{top}|{more}"));
            let told = less(&f);
            told.map(|[level, what, why]| {
                let want = format!("|{top}|{more}")[1..].replace('|', ", ");
                let want = format!(
                    "not the whole system is in the backup: it was made of {want} alone (`-I`)"
                );
                assert_eq!(what, want);
                let start = "Mondo's log has these paths, ";
                (level, why.strip_prefix(start).unwrap().to_string())
            })
        };
        let is = |level: &str, why: &str| Some((level.to_string(), why.to_string()));
        assert_eq!(of("/boot|/etc|/usr|/var|/data"), None);
        for (more, level, why) in [
            (
                "/boot|/etc|/usr/lib|/var|/data",
                "start",
                "and only a part of /usr",
            ),
            (
                "/boot/grub|/etc|/usr|/var/lib|/data",
                "start",
                "and only a part of /boot and /var",
            ),
            (
                "/boot|/etc|/usr|/var/lib|/var/log|/data",
                "loss",
                "and only a part of /var",
            ),
            (
                "/boot|/etc|/usr|/var|/data/a",
                "loss",
                "and only a part of /data",
            ),
            (
                "/boot|/etc/default|/usr/|/var|/data/a|/data/b",
                "start",
                "and only a part of /etc and /data",
            ),
        ] {
            assert_eq!(of(more), is(level, why), "{more}");
        }
        let mut f = deb();
        let list = format!("{top}|/boot|/etc|/usr/bin|/var");
        only(&mut f, &list.replace("|/home|", "|").replace("|/srv|", "|"));
        let want = "Mondo's log has these paths, and not /home and /srv, and only a part of /usr";
        assert_eq!(less(&f).unwrap()[2], want);
        // With /srv its disks are gone too, and are told of with it.
        row(
            &mut f,
            "/dev/vdb2 /srv/ftp ext4 1048576 11111111-2222-3333-4444-555555555556",
        );
        assert_eq!(beside(&f, &Walk::of(&f), true).gone, ["/home", "/srv"]);
        // That /boot is there shows without a count of its files, where it's no disk.
        let mut f = ubuefi();
        assert_eq!(refuse::files_at(&f, "/boot"), 0);
        f.include = Some(format!("|{top}|/etc|/usr|/var"));
        let all = beside(&f, &Walk::of(&f), true);
        assert_eq!(
            (all.gone, all.parts, all.more),
            (vec![], vec![], vec!["/boot", "/boot/efi"])
        );
    }

    /// F with a disk at /data, of which the backup has FILES.
    fn data(mut f: Facts, files: u64) -> Facts {
        // autoreviewed: original kept
        let id = "11111111-2222-3333-4444-555555555555";
        if !here(&mut f.mountlist).iter().any(|r| r.mount == "/data") {
            row(&mut f, &format!("/dev/vdb1 /data ext4 1048576 {id}"));
            line(&mut f, &format!("UUID={id} /data ext4 defaults 2"));
            here(&mut f.fdisk)[1] = disk(
                "/dev/vdb",
                12_884_901_888,
                TableKind::Dos,
                "11223344",
                &["1 2048 2097152 83"],
            );
        }
        below(&mut f, "data", files);
        f
    }

    #[test]
    fn a_backup_from_a_list_of_files_is_told_of() {
        // autoreviewed: original kept
        let mut f = deb();
        (f.include, f.own_list) = (Some("/root/files".into()), Some("/root/files".into()));
        let [level, what, why] = less(&f).unwrap();
        assert_eq!(level, "loss");
        let want = "the backup was made from a list of files, /root/files (`-J`), so it may lack \
                    some of the system";
        assert_eq!(what, want);
        assert_eq!(why, "Mondo's log says so, and the list isn't in the backup");
        let want = "not in the backup, so gone after a restore: whatever wasn't on the list of \
                    files that it was made from (`-J`)";
        assert_eq!(text(&f), want);
        f.names.kept.retain(|n, _| n != "home" && n != "root");
        let [_, _, why] = less(&f).unwrap();
        assert!(
            why.ends_with(".  Not in the backup are /home and /root"),
            "{why}"
        );
    }

    /// As after damage in the log.
    #[test]
    fn a_list_that_the_backup_contradicts_is_told_of() {
        // autoreviewed: original kept
        let mut f = deb();
        f.include = Some("/root/files".into());
        let [level, what, why] = less(&f).unwrap();
        assert_eq!(level, "loss");
        assert_eq!(
            what,
            "it isn't certain that the whole system is in the backup"
        );
        let want = "Mondo's log says that it was made of /root/files alone, and yet it has /bin, \
                    /boot, /dev, /etc, /home, ";
        assert!(
            why.starts_with(want) && why.ends_with(" /tmp, /usr and /var too"),
            "{why}"
        );
        f.names.kept.remove("srv");
        let [_, _, why] = less(&f).unwrap();
        assert!(why.ends_with(" too.  Not in the backup is /srv"), "{why}");
    }

    #[test]
    fn a_backup_of_everything_that_lacks_what_every_system_has_is_told_of() {
        // autoreviewed: original kept
        let mut f = deb();
        f.names.kept.remove("srv");
        assert_eq!(less(&f), None);
        for (include, gone) in [("/", "proc"), ("|/|ib|/usr", "tmp")] {
            let mut f = f.clone();
            f.include = Some(include.into());
            f.names.kept.remove(gone);
            let [_, what, why] = less(&f).unwrap();
            assert_eq!(
                what,
                "it isn't certain that the whole system is in the backup"
            );
            let mut none = ["srv", gone];
            none.sort_unstable();
            let want = format!(
                "Mondo's log says that everything was saved, and yet there is no /{}",
                none.join(", no /")
            );
            assert_eq!(why, want);
        }
    }

    /// Mondo takes the disk below `/media` only by name.
    #[test]
    fn a_disk_beside_everything_is_no_alarm() {
        // autoreviewed: original kept
        let mut f = deb();
        f.include = Some("|/|/media/data".into());
        assert_eq!(less(&f), None);
        f.names.kept.remove("srv");
        assert_eq!(less(&f), None);
        // But no one names what `/` has already, or a word that isn't a path: such a list
        // was one of some directories, and is damaged.
        for damaged in ["|/|ib", "|/|/usr", "|/media/data|/|/home/"] {
            f.include = Some(damaged.into());
            assert_eq!(less(&f).unwrap()[1], UNSURE, "{damaged}");
        }
        f.include = Some("|//|/".into());
        assert_eq!(less(&f), None);
    }

    /// Where the log is missing too, the backup of a system without /srv is one of all.
    #[test]
    fn what_is_missing_without_a_log_is_certain_only_if_no_system_lacks_it() {
        // autoreviewed: original kept
        let mut f = no_log(deb());
        f.names.kept.remove("srv");
        let [level, what, why] = less(&f).unwrap();
        assert_eq!((&level[..], &what[..]), ("loss", UNSURE));
        let want = "it has no /srv, and nearly every system has that.  What it was made of only \
                    Mondo's log would say";
        assert_eq!(why, want);
        f.names.kept.remove("home");
        let [_, _, why] = less(&f).unwrap();
        assert!(why.starts_with("it has no /home, no /srv, and "), "{why}");
        f.names.kept.remove("dev");
        let [level, what, _] = less(&f).unwrap();
        let want = "not the whole system is in the backup: it has no /dev, no /home, no /srv";
        assert_eq!((&level[..], &what[..]), ("start", want));
    }

    #[test]
    fn the_two_lists_of_the_top_are_one() {
        assert_eq!(TOP.map(refuse::slashless), super::super::names::TOP);
        let all = [&TOP[..], &INSIDE[..]].concat();
        assert!(TO_START.iter().all(|t| all.contains(t)));
    }

    #[test]
    fn a_log_that_does_not_say_what_was_saved_is_told_of() {
        // autoreviewed: original kept
        let mut f = deb();
        f.include = None;
        let [level, what, why] = less(&f).unwrap();
        assert_eq!(level, "loss");
        assert_eq!(
            what,
            "it isn't certain that the whole system is in the backup"
        );
        assert!(why.ends_with("or from which list of files"), "{why}");
        f.names.kept.remove("proc");
        assert_eq!(less(&f).unwrap()[0], "start");
        // Without a log the names must do.
        assert_eq!(less(&no_log(deb())), None);
        // One that ends after its first line is one, and its note tells of no more.
        let mut cut = no_log(deb());
        cut.exclude = Some("|/mnt/work".into());
        assert!(!text(&cut).contains("isn't known without"));
        assert_eq!(less(&cut).unwrap()[2], why);
        let [level, what, _] = less(&no_log(f)).unwrap();
        assert_eq!(level, "start");
        assert_eq!(
            what,
            "not the whole system is in the backup: it has no /proc"
        );
    }

    #[test]
    fn files_of_mounted_snaps_are_told_of() {
        // autoreviewed: original kept
        let mut f = ubuefi();
        assert_eq!(note(&made(&f, &[]), "snaps"), None);
        let snap = "/var/lib/snapd/snaps/core24_1643.snap /snap/core24/1643 squashfs ro,nodev";
        mount(&mut f, snap);
        // Nothing of it is in the backup.
        assert_eq!(note(&made(&f, &[]), "snaps"), None);
        below(&mut f, "snap/core24/1643", 9000);
        let want = "images such as snaps were mounted on /snap/core24/1643, and Mondo saves what \
                    is in them like any other files: 9000 files and directories.  They are \
                    restored too and take room, but as soon as the images are mounted again, \
                    nobody sees them";
        assert_eq!(note(&made(&f, &[]), "snaps").as_deref(), Some(want));
        // `df` has them too, by the loop device.
        f.mounts = Found::Absent;
        free(&mut f, "/dev/loop0", "/snap/core24/1643", 9, 9, 0);
        here(&mut f.df).last_mut().unwrap().kind = IMAGE.into();
        assert_eq!(note(&made(&f, &[]), "snaps").as_deref(), Some(want));
    }
}
