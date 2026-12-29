//! `bko-mondo layout`: its three forms, from the media to the file.

use super::accept::{self, Judged};
use super::assemble::READY;
use super::file::{self, Spot};
use super::room::{self, Place};
use super::{Answers, Facts, Level, Stop, facts, gather, make, refuse, show};
use crate::codec::Tools;
use crate::entry;
use crate::json::{self, Value};
use crate::media::Media;
use crate::render;
use crate::report::{EXIT_BAD_ARGS, EXIT_FAILED, EXIT_INCOMPLETE, EXIT_OK, EXIT_REFUSED, Refusal};
use crate::sha256;
use crate::sys;
use std::fmt::Write as _;
use std::io::{self, BufRead as _, IsTerminal as _, Read as _, Write as _};
use std::os::unix::ffi::OsStrExt as _;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Make {
        answers: Answers,
        output: Option<PathBuf>,
    },
    Check(PathBuf),
    Accept {
        file: PathBuf,
        /// The token of what the user was shown elsewhere.
        hash: Option<String>,
    },
}

/// What of the command line all three forms have.
#[derive(Debug, Clone, Copy)]
pub struct With<'a> {
    pub media: &'a [PathBuf],
    pub tools: &'a Tools,
    /// `BKO_HOLT_NO_COMMIT`.
    pub no_commit: bool,
    pub json: bool,
}

/// It ended without a report.
#[derive(Debug)]
pub struct Failed {
    pub exit: u8,
    pub stop: Stop,
}

impl From<Stop> for Failed {
    fn from(stop: Stop) -> Self {
        let exit = if stop.why.code == make::USAGE {
            EXIT_BAD_ARGS
        } else {
            EXIT_REFUSED
        };
        Self { exit, stop }
    }
}

impl From<Refusal> for Failed {
    fn from(why: Refusal) -> Self {
        Stop::from(why).into()
    }
}

fn refuse(code: &'static str, text: impl Into<String>) -> Failed {
    Refusal::new(code, text).into()
}

/// It can't be put in place: the only failure after the refusals.
fn unwritten(text: String) -> Failed {
    Failed {
        exit: EXIT_FAILED,
        stop: Refusal::new("output", text).into(),
    }
}

/// What a run has to say.
#[derive(Debug)]
pub struct Done {
    pub exit: u8,
    /// For stdout: the text or the document.
    pub out: String,
}

/// # Errors
///
/// docs/design/mondo-layout.md, "Refusals".
pub fn run(action: &Action, with: With<'_>) -> Result<Done, Failed> {
    match action {
        Action::Make { answers, output } => anew(answers, output.as_deref(), with),
        Action::Check(file) => {
            let read = Read::open(file)?;
            let (media, facts) = backup(with)?;
            let judged = accept::judge(&read.layout, &facts)?;
            let exit = if judged.open() {
                EXIT_INCOMPLETE
            } else {
                EXIT_OK
            };
            let layout = accept::current(&read.layout, &judged);
            let end = if judged.open() {
                let mut end = String::from("\nIt isn't accepted.");
                if judged.slipped() {
                    end.push_str(SLIPPED);
                }
                format!("{end}\n{}", go_on(&judged.made, file, with.media))
            } else {
                let steps = steps(&layout, file, with.media, false);
                format!("\n{}  {steps}", settled(&judged))
            };
            let report = Report {
                action: "check",
                file: Some(file),
                written: false,
                media: &media,
                layout: &layout,
                judged: Some(&judged),
                loads: judged.loads,
                file_sha256: Some(sha256::hex(&read.bytes)),
                room: Some(room::places(&facts, &read.layout)),
                exit,
            };
            report.done(with.json, &end, true)
        }
        Action::Accept { file, hash } => accepted(file, hash.as_deref(), with),
    }
}

/// Neither `load` nor who looks at the file's format can see it.
const SLIPPED: &str = "  But bko-holt would load it, since its format says it is:
the file was changed by hand, or accepted with another version of bko-mondo.
Don't load it as it is.";

fn settled(judged: &Judged) -> &'static str {
    if judged.accepted {
        "It is accepted as it is."
    } else {
        NOTHING_OPEN
    }
}

const NOTHING_OPEN: &str = "Mondo recorded everything that is needed.  There is nothing to accept.";

/// The end of the page of a layout that isn't accepted.
fn go_on(made: &Value, file: &Path, media: &[PathBuf]) -> String {
    format!(
        "\nNothing has been written to a disk.  To go on with {}:\n    {}\n{}",
        these(made),
        command("--accept", file, media),
        another(made, media)
    )
}

/// How to take one of the answers that the page offers: `--accept` takes none,
/// and a layout is never written over a file.
fn another(made: &Value, media: &[PathBuf]) -> String {
    let mut open = made.arr_at(&["mondo", "open"]).iter();
    if open.all(|o| o.arr_at(&["change"]).is_empty()) {
        return String::new();
    }
    let given = made.arr_at(&["mondo", "answers"]).iter();
    let given = given.filter_map(Value::as_str).map(Into::into).collect();
    format!(
        "To change one, make the layout again, in a new file:\n    {} --set NAME=VALUE\n",
        anew_as("NEWFILE", given, media)
    )
}

/// The command that makes a layout in FILE with the answers GIVEN.
fn anew_as(file: &str, given: Vec<String>, media: &[PathBuf]) -> String {
    let mut out = format!("bko-mondo layout --output {file}");
    for m in media {
        let _ = write!(out, " --media {}", quoted(m));
    }
    for a in given {
        let _ = write!(out, " --set {}", show::word(&render::plain(&a)));
    }
    out
}

fn these(made: &Value) -> &'static str {
    if made.arr_at(&["mondo", "open"]).is_empty() {
        "it as it is"
    } else {
        "these guesses"
    }
}

/// Every medium, and what the backup says.
///
/// # Errors
///
/// `Media::open`'s and `gather::backup`'s.
fn backup(with: With<'_>) -> Result<(Media, Facts), Refusal> {
    let media = Media::open(with.media, with.tools)?;
    let facts = facts(&media, with.tools)?;
    Ok((media, facts))
}

fn facts(media: &Media, tools: &Tools) -> Result<Facts, Refusal> {
    let backup = gather::backup(media, tools).map_err(refuse::with_way_on)?;
    Ok(facts::read(&backup))
}

/// A layout's file as it was read.
struct Read {
    spot: Spot,
    bytes: Vec<u8>,
    layout: Value,
}

impl Read {
    fn open(path: &Path) -> Result<Self, Refusal> {
        let output = |e| Refusal::new("output", e);
        let spot = Spot::find(path).map_err(output)?;
        let shown = entry::show(path.as_os_str().as_bytes());
        if spot.is_link() {
            return Err(output(format!("{shown} is a symbolic link")));
        }
        let no = |e: String| Refusal::new("not_a_layout", e);
        let bytes = spot.read().map_err(no)?;
        let text = std::str::from_utf8(&bytes).map_err(|_| no(format!("{shown} isn't UTF-8")))?;
        let layout = json::parse(text).map_err(|e| no(format!("{shown} isn't JSON: {e}")))?;
        Ok(Self {
            spot,
            bytes,
            layout,
        })
    }
}

/// A layout that `unpack` may go by.
#[derive(Debug)]
pub struct Usable {
    pub layout: Value,
    /// The open points, accepted, whose outcome only the restored system
    /// shows: those of the levels `start` and `loss`.
    pub look_at: Vec<Value>,
    /// The file systems it has.
    pub places: Vec<Place>,
}

/// The file systems of the layout FILE, which is of MEDIA's backup, accepted or not.
///
/// # Errors
///
/// `--check`'s.
pub fn places(file: &Path, media: &Media, tools: &Tools) -> Result<Vec<Place>, Stop> {
    let read = Read::open(file)?;
    let facts = facts(media, tools)?;
    accept::judge(&read.layout, &facts)?;
    Ok(room::places(&facts, &read.layout))
}

/// The layout FILE is good for MEDIA and nothing in it waits for a yes: what
/// `unpack --layout` asks before it writes.
///
/// # Errors
///
/// `--check`'s, and `layout_not_accepted`.
pub fn usable(file: &Path, dirs: &[PathBuf], media: &Media, tools: &Tools) -> Result<Usable, Stop> {
    let read = Read::open(file)?;
    let facts = facts(media, tools)?;
    let judged = accept::judge(&read.layout, &facts)?;
    if judged.open() {
        let what = if judged.slipped() {
            "the layout isn't accepted, though its format says it is (it was changed by hand, or \
             accepted with another version of bko-mondo)"
        } else {
            "the layout has open points nobody accepted"
        };
        let text = format!("{what}: {}", command("--accept", file, dirs));
        return Err(Refusal::new("layout_not_accepted", text).into());
    }
    let open = judged.made.arr_at(&["mondo", "open"]);
    let mut look_at: Vec<Value> = open
        .iter()
        .filter(|o| matches!(show::level_of(o), Level::Start | Level::Loss))
        .cloned()
        .collect();
    look_at.sort_by_key(show::level_of);
    Ok(Usable {
        places: room::places(&facts, &read.layout),
        layout: read.layout,
        look_at,
    })
}

fn anew(answers: &Answers, output: Option<&Path>, with: With<'_>) -> Result<Done, Failed> {
    // Before the media are read: nobody should wait for this.
    let free = |p| -> Result<Spot, String> {
        let spot = Spot::find(p)?;
        spot.free()?;
        Ok(spot)
    };
    let spot = output
        .map(free)
        .transpose()
        .map_err(|e| refuse("output", e))?;
    let (media, facts) = backup(with)?;
    let layout = make::make(&facts, answers)?;
    let bytes = text_of(&layout);
    // `--check` and `--accept` would refuse to read it.
    if bytes.len() as u64 > file::MAX {
        let text = format!(
            "the records make a layout of {}, and none may be longer than {}",
            show::size(bytes.len() as u64),
            show::size(file::MAX)
        );
        return Err(refuse::with_way_on(Refusal::new("not_understood", text)).into());
    }
    let mut end = String::new();
    let mut written = false;
    match (&spot, output) {
        (Some(spot), Some(path)) if !with.no_commit => {
            spot.place(&bytes).map_err(unwritten)?;
            written = true;
            end = next(&layout, path, with.media);
        }
        (Some(_), _) => end.push_str("\nBKO_HOLT_NO_COMMIT is set: nothing was written.\n"),
        (None, _) => end = unwritten_yet(&layout, answers, with.media),
    }
    let (exit, loads) = outcome(&layout, output.is_some(), written);
    let report = Report {
        action: "make",
        file: output,
        written,
        media: &media,
        layout: &layout,
        judged: None,
        loads,
        file_sha256: written.then(|| sha256::hex(&bytes)),
        room: None,
        exit,
    };
    report.done(with.json, &end, true)
}

/// The exit status of the first form, and whether `load` takes what it made.
/// ASKED for a file that isn't WRITTEN, there is nothing to take, and whoever
/// goes by the status must not go on.
fn outcome(layout: &Value, asked: bool, written: bool) -> (u8, bool) {
    let lacking = asked && !written;
    let exit = if lacking || accept::wanting(layout) {
        EXIT_INCOMPLETE
    } else {
        EXIT_OK
    };
    let ready = layout.get_str("format") == Some(READY);
    (exit, ready && !lacking)
}

/// Where the user can read what is asked: a yes to what nobody saw is none.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asked {
    Stdout,
    Stderr,
}

fn terminal(json: bool) -> Option<Asked> {
    if !io::stdin().is_terminal() {
        None
    } else if !json && io::stdout().is_terminal() {
        Some(Asked::Stdout)
    } else {
        io::stderr().is_terminal().then_some(Asked::Stderr)
    }
}

fn accepted(file: &Path, hash: Option<&str>, with: With<'_>) -> Result<Done, Failed> {
    let at = terminal(with.json);
    if hash.is_none() && at.is_none() {
        let text = "there is no terminal to ask on: --accept then needs --hash, the token of \
                    what the user was shown";
        return Err(refuse(make::USAGE, text));
    }
    // It asks nothing, so whoever is there would accept what they never saw.
    if hash.is_some() && io::stdin().is_terminal() {
        let text = "--hash is for a program that has shown the points itself.  Leave it out: \
                    --accept shows them here, and asks";
        return Err(refuse(make::USAGE, text));
    }
    let read = Read::open(file)?;
    let (media, facts) = backup(with)?;
    let judged = accept::judge(&read.layout, &facts)?;
    if hash.is_some_and(|h| h != judged.token) {
        let text = "the layout isn't the one that was shown: look at it again with --check";
        return Err(refuse("hash", text));
    }
    let mut report = Report {
        action: "accept",
        file: Some(file),
        written: false,
        media: &media,
        layout: &accept::current(&read.layout, &judged),
        judged: Some(&judged),
        loads: judged.loads,
        file_sha256: Some(sha256::hex(&read.bytes)),
        room: None,
        exit: EXIT_OK,
    };
    if !judged.open() {
        let steps = steps(&read.layout, file, with.media, true);
        let end = format!("\n{}  {steps}", settled(&judged));
        return report.done(with.json, &end, true);
    }
    // What was shown for the question isn't shown again after it.
    let shown = hash.is_none();
    if shown && !report.ask(at == Some(Asked::Stderr)) {
        report.exit = EXIT_INCOMPLETE;
        let end = format!(
            "Not accepted.  Nothing was written.\n{}",
            another(&judged.made, with.media)
        );
        return report.done(with.json, &end, false);
    }
    if with.no_commit {
        // Whoever goes by the exit has no accepted file.
        report.exit = EXIT_INCOMPLETE;
        let end = "\nBKO_HOLT_NO_COMMIT is set: nothing was written.\n";
        return report.done(with.json, end, !shown);
    }
    let layout = accept::accept(&read.layout, &judged, &now());
    let bytes = text_of(&layout);
    // An editor may have been at it while the user was thinking.
    if read.spot.read().ok().as_ref() != Some(&read.bytes) {
        let text = "the file has changed since it was read: look at it again with --check";
        return Err(refuse("hash", text));
    }
    read.spot.replace(&bytes).map_err(unwritten)?;
    let judged = Judged {
        accepted: true,
        loads: true,
        ..judged.clone()
    };
    report.written = true;
    report.layout = &layout;
    report.judged = Some(&judged);
    report.loads = true;
    report.file_sha256 = Some(sha256::hex(&bytes));
    let name = quoted(file);
    let end = format!(
        "\nAccepted, and written to {name}.  {}",
        steps(&layout, file, with.media, true)
    );
    report.done(with.json, &end, !shown)
}

fn text_of(layout: &Value) -> Vec<u8> {
    format!("{}\n", layout.pretty().trim_end()).into_bytes()
}

fn now() -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    render::rfc3339(now.map_or(0, |d| d.as_secs()))
}

struct Report<'a> {
    action: &'static str,
    file: Option<&'a Path>,
    written: bool,
    media: &'a Media,
    layout: &'a Value,
    /// None for a layout just made.
    judged: Option<&'a Judged>,
    /// `load` takes the file as it is, not as it should be.
    loads: bool,
    file_sha256: Option<String>,
    /// The file systems of the layout: only `--check` tells.
    room: Option<Vec<Place>>,
    exit: u8,
}

impl Report<'_> {
    /// With PAGE the layout as text comes before END.
    // Every way out of a run is a `Result`.
    #[allow(clippy::unnecessary_wraps)]
    fn done(&self, json: bool, end: &str, page: bool) -> Result<Done, Failed> {
        let out = if json {
            self.json().pretty()
        } else if page {
            format!("{}{end}", self.page())
        } else {
            end.into()
        };
        Ok(Done {
            exit: self.exit,
            out,
        })
    }

    fn page(&self) -> String {
        let mut text = Vec::new();
        // A Vec takes everything.
        let _ = show::text(self.layout, self.judged, &mut text);
        String::from_utf8_lossy(&text).into_owned()
    }

    fn json(&self) -> Value {
        let token = self.judged.map_or_else(
            || accept::token(self.layout, self.layout, &[]),
            |j| j.token.clone(),
        );
        let file = self.file.map(|f| f.to_string_lossy().into_owned());
        let room = self.room.as_ref();
        let room = room.map(|all| all.iter().map(Place::json).collect::<Vec<_>>());
        render::head("bko-mondo-layout", self.exit)
            .set("action", self.action)
            .set("file", file)
            .set("written", self.written)
            .set("media", render::media(self.media))
            .set("layout", self.layout.clone())
            .set("token", token)
            .set("file_sha256", self.file_sha256.clone())
            .set("accepted", self.judged.is_some_and(|j| j.accepted))
            .set("loadable", self.loads)
            .set(
                "edits",
                accept::edits(self.judged.map_or(&[], |j| &j.edits)),
            )
            .set("room", room)
            .build()
    }

    /// The layout and the question, on the terminal; whether the answer is
    /// the one word that is a yes.
    fn ask(&self, on_stderr: bool) -> bool {
        let points = self.judged.map_or(0, points);
        let these = match points {
            // Only its format says that it is a draft.
            0 => "this layout as it is".into(),
            1 => "this point as it is".into(),
            n => format!("these {n} points as they are"),
        };
        let say = |text: String| {
            if on_stderr {
                io::stderr().write_all(text.as_bytes())
            } else {
                let mut out = io::stdout().lock();
                out.write_all(text.as_bytes()).and_then(|()| out.flush())
            }
        };
        let shown = say(self.page());
        // What was typed while the media were read is no answer to this.
        sys::forget_input();
        let said = shown.and_then(|()| say(format!("\nType accept to take {these}: ")));
        let mut answer = String::new();
        said.is_ok()
            && io::stdin()
                .lock()
                .take(1024)
                .read_line(&mut answer)
                .is_ok_and(|_| answer.trim() == "accept")
    }
}

/// All that is listed for the user to say yes to.
fn points(judged: &Judged) -> usize {
    let count = |key| judged.made.arr_at(&["mondo", key]).len();
    count("open") + count("answers") + judged.edits.len()
}

/// `load` doesn't know of drafts, and what it says of one doesn't say what is
/// to be done.
const DRAFT: &str = "bko-holt doesn't load it until it is accepted.  Before that it only says
    not a bko-holt dump (format \"bko-mondo-draft\", want \"bko-holt\")";

/// What to do with the file that was just written.
fn next(layout: &Value, file: &Path, media: &[PathBuf]) -> String {
    let name = quoted(file);
    if accept::wanting(layout) {
        let end = go_on(layout, file, media);
        return format!("\nWritten to {name}, as a draft:\n{DRAFT}\n{end}");
    }
    let steps = steps(layout, file, media, true);
    format!("\n{NOTHING_OPEN}\n\nWritten to {name}.  {steps}")
}

/// The end of the page of a layout that is in no file.
fn unwritten_yet(layout: &Value, answers: &Answers, media: &[PathBuf]) -> String {
    let command = anew_as("FILE", answers.list(), media);
    if accept::wanting(layout) {
        let change = if another(layout, media).is_empty() {
            ""
        } else {
            "To change one, put --set NAME=VALUE behind that.\n"
        };
        format!(
            "\nNothing has been written to a disk.  To go on with {}, write the\n\
             layout to a file first, and then accept that:\n    {command}\n{change}",
            these(layout)
        )
    } else {
        format!("\n{NOTHING_OPEN}\n\nNo file was written.  For one:\n    {command}\n")
    }
}

/// How to name a disk to bko-holt's `--map`, which takes no serial number.
/// The links have the serial number in them; `sdb` can be another disk after the
/// next start.
const LINK: &str = "by its link in /dev/disk/by-id (\"ls -l /dev/disk/by-id\" shows which
disk each one is), or like /dev/sdb if it has no link there.  If a disk isn't
blank, bko-holt says so and wants --erase with its name too.";

/// All that is left to do once a layout is accepted, or needs no yes, in its
/// order, and what each step does to the disk.  With CHECK the first is a look
/// at the file: `load` sees no change made after this.
fn steps(layout: &Value, file: &Path, media: &[PathBuf], check: bool) -> String {
    let disks = layout.arr_at(&["storage", "disks"]);
    let disks: Vec<(String, String)> = disks
        .iter()
        .map(|d| {
            let name = render::plain(d.get_str("name").unwrap_or("?"));
            (name, show::size(d.get_u64("size_bytes").unwrap_or(0)))
        })
        .collect();
    let mut load = format!("bko-holt load {}", quoted(file));
    for (name, _) in &disks {
        let _ = write!(load, " --map {name}=TARGET");
    }
    let mut unpack = format!("bko-mondo unpack --layout {}", quoted(file));
    for m in media {
        let _ = write!(unpack, " --media {}", quoted(m));
    }
    let one = disks.len() == 1;
    let it = if one { "TARGET" } else { "each TARGET" };
    let boot = if layout.str_at(&["firmware", "mode"]) == Some("uefi") {
        "makes the initramfs and GRUB's menu there, sees to GRUB on the EFI system\n      \
         partition, and enters the system in this machine's firmware"
            .to_string()
    } else {
        let mut all = layout.arr_at(&["storage", "disks"]).iter();
        let first = all.find(|d| d.get("boot_code").is_some_and(|b| !b.is_null()));
        let first = first.and_then(|d| d.get_str("name")).filter(|_| !one);
        let on = first.map_or_else(
            || "TARGET".into(),
            |n| format!("{}'s TARGET", render::plain(n)),
        );
        format!(
            "makes the initramfs and GRUB's menu there, and writes GRUB to the start of\n      {on}"
        )
    };
    let mut all = Vec::new();
    if check {
        let look = "looks at the file and the backup once more; writes nothing";
        all.push((command("--check", file, media), look.to_string()));
    }
    let mut open = layout.arr_at(&["mondo", "open"]).iter();
    if open.any(|o| o.get_str("code") == Some(room::CODE)) {
        let count = with_media("check --layout", file, media);
        let does = "counts how much room the files need; writes nothing.  It reads the whole\n      \
                    backup, about as long as unpack.  Go on only if its last line says that\n      \
                    the files fit.  It ends with exit status 7 if they don't, or may not";
        all.push((count, does.into()));
    }
    all.extend([
        (
            load.clone(),
            "shows what will be done; writes nothing".into(),
        ),
        (
            format!("{load} --through mount --commit"),
            format!(
                "ERASES {it}, makes the partitions and file systems on it, and mounts\n      \
                 them at /mnt/bko-target"
            ),
        ),
        (unpack, "writes the files of the backup there".into()),
        (format!("{load} --only boot --commit"), boot),
        (
            format!("{load} --only close --commit"),
            "unmounts it all: then the machine can be started from it".into(),
        ),
    ]);
    let mut out = String::from("Next, as root, one after the other:\n");
    for (command, does) in all {
        let _ = write!(out, "  {command}\n      {does}\n");
    }
    if let [(_, size)] = &disks[..] {
        let _ = write!(
            out,
            "TARGET is the disk to erase, at least {size}.\nName it {LINK}\n"
        );
    } else {
        let sizes: Vec<_> = disks.iter().map(|(n, s)| format!("{n} {s}")).collect();
        let _ = write!(
            out,
            "Each TARGET is a disk to erase, of at least the old one's size: {}.\nName each {LINK}\n",
            sizes.join(", ")
        );
    }
    out
}

fn command(form: &str, file: &Path, media: &[PathBuf]) -> String {
    with_media(&format!("layout {form}"), file, media)
}

fn with_media(command: &str, file: &Path, media: &[PathBuf]) -> String {
    let mut out = format!("bko-mondo {command} {}", quoted(file));
    for m in media {
        let _ = write!(out, " --media {}", quoted(m));
    }
    out
}

/// PATH as a shell takes it.  One that has no text form is only shown.
fn quoted(path: &Path) -> String {
    let bytes = path.as_os_str().as_bytes();
    let Some(text) = path
        .to_str()
        .filter(|t| !t.chars().any(|c| c.is_control() || entry::unseen(c)))
    else {
        return entry::show(bytes);
    };
    show::word(text)
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;

    #[test]
    fn a_command_can_be_copied() {
        for (path, want) in [
            ("/root/a.json", "/root/a.json"),
            ("/mnt/my disc", "'/mnt/my disc'"),
            ("a'b$(x)", "'a'\\''b$(x)'"),
        ] {
            assert_eq!(quoted(Path::new(path)), want);
        }
        assert!(!quoted(Path::new("a\nb")).contains('\n'));
    }

    /// `BKO_HOLT_NO_COMMIT` leaves whoever wanted a file without one.
    #[test]
    fn a_file_that_was_not_written_is_nothing_to_load() {
        let draft = made(&deb(), &[]);
        let mut whole = draft.clone();
        set(&mut whole, "/mondo/open", Value::Arr(Vec::new()));
        set(&mut whole, "/format", READY);
        for (layout, asked, written, want) in [
            (&whole, true, false, (EXIT_INCOMPLETE, false)),
            (&whole, true, true, (EXIT_OK, true)),
            (&whole, false, false, (EXIT_OK, true)),
            (&draft, true, false, (EXIT_INCOMPLETE, false)),
            (&draft, true, true, (EXIT_INCOMPLETE, false)),
        ] {
            assert_eq!(outcome(layout, asked, written), want);
        }
    }

    #[test]
    fn what_comes_next() {
        let v = made(&ubuefi(), &[]);
        let got = next(
            &v,
            Path::new("/root/ubuefi.json"),
            &["/mnt/a".into(), "/mnt/b".into()],
        );
        let want = "
Written to /root/ubuefi.json, as a draft:
bko-holt doesn't load it until it is accepted.  Before that it only says
    not a bko-holt dump (format \"bko-mondo-draft\", want \"bko-holt\")

Nothing has been written to a disk.  To go on with these guesses:
    bko-mondo layout --accept /root/ubuefi.json --media /mnt/a --media /mnt/b
";
        assert_eq!(got, want);
        // It is what holt says.
        let holt = include_str!("../../../holt/src/load/layout.rs");
        assert!(holt.contains(r#""not a bko-holt dump (format {format:?}, want {:?})""#));
        assert!(DRAFT.contains(&format!(
            "(format {:?}, want {READY:?})",
            super::super::assemble::DRAFT
        )));
        let got = steps(&v, Path::new("/root/ubuefi.json"), &["/mnt/a".into()], true);
        let want = "\
Next, as root, one after the other:
  bko-mondo layout --check /root/ubuefi.json --media /mnt/a
      looks at the file and the backup once more; writes nothing
  bko-holt load /root/ubuefi.json --map vda=TARGET
      shows what will be done; writes nothing
  bko-holt load /root/ubuefi.json --map vda=TARGET --through mount --commit
      ERASES TARGET, makes the partitions and file systems on it, and mounts
      them at /mnt/bko-target
  bko-mondo unpack --layout /root/ubuefi.json --media /mnt/a
      writes the files of the backup there
  bko-holt load /root/ubuefi.json --map vda=TARGET --only boot --commit
      makes the initramfs and GRUB's menu there, sees to GRUB on the EFI system
      partition, and enters the system in this machine's firmware
  bko-holt load /root/ubuefi.json --map vda=TARGET --only close --commit
      unmounts it all: then the machine can be started from it
TARGET is the disk to erase, at least 16 GiB.
Name it by its link in /dev/disk/by-id (\"ls -l /dev/disk/by-id\" shows which
disk each one is), or like /dev/sdb if it has no link there.  If a disk isn't
blank, bko-holt says so and wants --erase with its name too.
";
        assert_eq!(got, want);
        // Where the files may not fit, that is found out before a disk is erased.
        let mut f = ubuefi();
        f.names.sets = [(vec![String::new()], 5000)].into();
        let got = steps(&made(&f, &[]), Path::new("a"), &["/m".into()], true);
        let look = "
  bko-mondo check --layout a --media /m
      counts how much room the files need; writes nothing.  It reads the whole
      backup, about as long as unpack.  Go on only if its last line says that
      the files fit.  It ends with exit status 7 if they don't, or may not
  bko-holt load a --map vda=TARGET
      shows";
        assert!(got.contains(look), "{got}");
        // After --check it isn't said again.
        let got = steps(&v, Path::new("a"), &["/m".into()], false);
        assert!(got.starts_with("Next, as root, one after the other:\n  bko-holt load a "));
        // With a BIOS it is the disk itself.
        let got = steps(&made(&deb(), &[]), Path::new("a"), &["/m".into()], false);
        let does = "\n      makes the initramfs and GRUB's menu there, and writes GRUB to the start of\n      TARGET\n";
        assert!(got.contains(does) && !got.contains("firmware"), "{got}");
        // Nothing to accept: at once.
        let mut whole = v.clone();
        set(&mut whole, "/mondo/open", Value::Arr(Vec::new()));
        let got = next(&whole, Path::new("a"), &["/m".into()]);
        let start = "
Mondo recorded everything that is needed.  There is nothing to accept.

Written to a.  Next, as root, one after the other:
  bko-mondo layout --check a --media /m
";
        assert!(got.starts_with(start), "{got}");
        // bko-holt takes no serial number there.
        let mut two = rlvm();
        data_group(&mut two, "data", &["a"]);
        let v = made(&two, &["vdb.use=yes"]);
        assert!(!next(&v, Path::new("a"), &[]).contains("bko-holt load"));
        let got = steps(&v, Path::new("a"), &[], true);
        let erase = " --map vda=TARGET --map vdb=TARGET --through mount --commit\n      ERASES each \
                     TARGET, makes";
        assert!(got.contains(erase), "{got}");
        assert!(
            got.contains(" to the start of\n      vda's TARGET\n"),
            "{got}"
        );
        assert!(got.contains("\nEach TARGET is a disk to erase"));
        assert!(got.contains("\nName each by its link in /dev/disk/by-id ("));
        assert!(!got.contains("serial"));
    }

    /// `--accept` takes no answers, and no file is written over.
    #[test]
    fn how_to_change_a_guess_is_said_once() {
        let set = answers(&["vda.table=dos"]);
        let v = make::make(&no_log(deb()), &set).unwrap();
        let want = "\
To change one, make the layout again, in a new file:
    bko-mondo layout --output NEWFILE --media /m --set vda.table=dos --set NAME=VALUE
";
        let got = go_on(&v, Path::new("a"), &["/m".into()]);
        assert!(got.ends_with(&format!(" --media /m\n{want}")), "{got}");
        let got = unwritten_yet(&v, &set, &["/m".into()]);
        assert!(got.ends_with("\nTo change one, put --set NAME=VALUE behind that.\n"));
        // Nothing on the page can be changed.
        assert_eq!(another(&made(&deb(), &[]), &[]), "");
    }

    #[test]
    fn a_layout_in_no_file_has_nothing_to_accept_yet() {
        let set = answers(&["vda.use=yes", "boot.entry=ubuntu"]);
        let v = make::make(&ubuefi(), &set).unwrap();
        let got = unwritten_yet(&v, &set, &["/mnt/a b".into()]);
        let want = "
Nothing has been written to a disk.  To go on with these guesses, write the
layout to a file first, and then accept that:
    bko-mondo layout --output FILE --media '/mnt/a b' --set boot.entry=ubuntu --set vda.use=yes
";
        assert_eq!(got, want);
    }

    #[test]
    fn a_wrong_answer_is_a_wrong_argument() {
        let f: Failed = stopped(&deb(), &["vda.table=gpt"]).into();
        assert_eq!((f.exit, f.stop.why.code), (EXIT_BAD_ARGS, "usage"));
        let mut lost = deb();
        lost.mountlist = super::super::Found::Absent;
        let f: Failed = stopped(&lost, &[]).into();
        assert_eq!(f.exit, EXIT_REFUSED);
    }
}
