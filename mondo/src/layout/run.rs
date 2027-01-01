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
        Action::Check(file) => checked(file, with),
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
    // autoreviewed: original kept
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
        // autorewritten
        let output = |e| Refusal::new("output", e);
        let no_layout = |e| Refusal::new("not_a_layout", e);
        let shown = entry::show(path.as_os_str().as_bytes());
        let spot = Spot::find(path).map_err(output)?;
        if spot.is_link() {
            return Err(output(format!("{shown} is a symbolic link")));
        }
        let bytes = spot.read().map_err(no_layout)?;
        let text =
            std::str::from_utf8(&bytes).map_err(|_| no_layout(format!("{shown} isn't UTF-8")))?;
        let layout =
            json::parse(text).map_err(|e| no_layout(format!("{shown} isn't JSON: {e}")))?;
        Ok(Self {
            spot,
            bytes,
            layout,
        })
    }
}

/// The layout in FILE, held to MEDIA's backup.
fn held(file: &Path, media: &Media, tools: &Tools) -> Result<(Value, Facts, Judged), Stop> {
    let layout = Read::open(file)?.layout;
    let facts = facts(media, tools)?;
    let judged = accept::judge(&layout, &facts)?;
    Ok((layout, facts, judged))
}

/// The file systems of the layout FILE, which is of MEDIA's backup, accepted or not.
///
/// # Errors
///
/// `--check`'s.
pub fn places(file: &Path, media: &Media, tools: &Tools) -> Result<Vec<Place>, Stop> {
    let (layout, facts, _) = held(file, media, tools)?;
    Ok(room::places(&facts, &layout))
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

/// The layout FILE is good for MEDIA and nothing in it waits for a yes: what
/// `unpack --layout` asks before it writes.
///
/// # Errors
///
/// `--check`'s, and `layout_not_accepted`.
pub fn usable(file: &Path, dirs: &[PathBuf], media: &Media, tools: &Tools) -> Result<Usable, Stop> {
    // autorewritten
    let (layout, facts, judged) = held(file, media, tools)?;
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
    let mut look_at = judged.made.arr_at(&["mondo", "open"]).to_vec();
    look_at.retain(|o| matches!(show::level_of(o), Level::Start | Level::Loss));
    look_at.sort_by_key(show::level_of);
    Ok(Usable {
        places: room::places(&facts, &layout),
        layout,
        look_at,
    })
}

const NO_COMMIT: &str = "\nBKO_HOLT_NO_COMMIT is set: nothing was written.\n";

fn anew(answers: &Answers, output: Option<&Path>, with: With<'_>) -> Result<Done, Failed> {
    // autorewritten
    // Before the media are read: nobody should wait for this.
    let free = |path| Spot::find(path).and_then(|spot| spot.free().map(|()| spot));
    let spot = output.map(free).transpose();
    let spot = spot.map_err(|e| refuse("output", e))?;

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

    let (written, end) = match output.zip(spot) {
        None => (false, unwritten_yet(&layout, answers, with.media)),
        Some(_) if with.no_commit => (false, NO_COMMIT.into()),
        Some((path, spot)) => {
            spot.place(&bytes).map_err(unwritten)?;
            (true, next(&layout, path, with.media))
        }
    };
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
        exit,
    };
    Ok(report.done(with.json, &end, true))
}

/// The exit status of the first form, and whether `load` takes what it made.
/// ASKED for a file that isn't WRITTEN, there is nothing to take.
fn outcome(layout: &Value, asked: bool, written: bool) -> (u8, bool) {
    let lacking = asked && !written;
    let ready = layout.get_str("format") == Some(READY);
    (exit(lacking || accept::wanting(layout)), ready && !lacking)
}

/// The exit status of a run that came to its end.  OPEN: the user's yes or the
/// file is wanting, and whoever goes by the status must not go on, even where
/// `load` would take the file.
fn exit(open: bool) -> u8 {
    if open { EXIT_INCOMPLETE } else { EXIT_OK }
}

fn checked(file: &Path, with: With<'_>) -> Result<Done, Failed> {
    // autorewritten
    let read = Read::open(file)?;
    let (media, facts) = backup(with)?;
    let judged = accept::judge(&read.layout, &facts)?;
    let layout = accept::current(&read.layout, &judged);
    let end = if judged.open() {
        let slipped = if judged.slipped() { SLIPPED } else { "" };
        let go_on = go_on(&judged.made, file, with.media);
        format!("\nIt isn't accepted.{slipped}\n{go_on}")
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
        exit: exit(judged.open()),
    };
    Ok(report.done(with.json, &end, true))
}

fn accepted(file: &Path, hash: Option<&str>, with: With<'_>) -> Result<Done, Failed> {
    // autorewritten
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
    let report = Report {
        action: "accept",
        file: Some(file),
        written: false,
        media: &media,
        layout: &accept::current(&read.layout, &judged),
        judged: Some(&judged),
        loads: judged.loads,
        file_sha256: Some(sha256::hex(&read.bytes)),
        exit: exit(judged.open()),
    };
    if !judged.open() {
        let steps = steps(&read.layout, file, with.media, true);
        let end = format!("\n{}  {steps}", settled(&judged));
        return Ok(report.done(with.json, &end, true));
    }

    // What was shown for the question isn't shown again after it.
    let page = hash.is_some();
    if hash.is_none() && !report.ask(at == Some(Asked::Stderr)) {
        let another = another(&judged.made, with.media);
        let end = format!("Not accepted.  Nothing was written.\n{another}");
        return Ok(report.done(with.json, &end, page));
    }
    if with.no_commit {
        return Ok(report.done(with.json, NO_COMMIT, page));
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
    let report = Report {
        written: true,
        layout: &layout,
        judged: Some(&judged),
        loads: true,
        file_sha256: Some(sha256::hex(&bytes)),
        exit: EXIT_OK,
        ..report
    };
    let name = quoted(file);
    let steps = steps(&layout, file, with.media, true);
    let end = format!("\nAccepted, and written to {name}.  {steps}");
    Ok(report.done(with.json, &end, page))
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

/// A layout as its file has it.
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
    exit: u8,
}

impl Report<'_> {
    /// With PAGE the layout as text comes before END.
    fn done(&self, json: bool, end: &str, page: bool) -> Done {
        // autorewritten
        let out = if json {
            self.json().pretty()
        } else if page {
            self.page() + end
        } else {
            end.into()
        };
        Done {
            exit: self.exit,
            out,
        }
    }

    fn page(&self) -> String {
        let mut text = Vec::new();
        // A Vec takes everything.
        let _ = show::text(self.layout, self.judged, &mut text);
        String::from_utf8_lossy(&text).into_owned()
    }

    fn json(&self) -> Value {
        // autorewritten
        let (token, accepted, edits) = match self.judged {
            Some(j) => (j.token.clone(), j.accepted, &j.edits[..]),
            None => (accept::token(self.layout, self.layout, &[]), false, &[][..]),
        };
        let file = self.file.map(|f| f.to_string_lossy().into_owned());
        render::head("bko-mondo-layout", self.exit)
            .set("action", self.action)
            .set("file", file)
            .set("written", self.written)
            .set("media", render::media(self.media))
            .set("layout", self.layout.clone())
            .set("token", token)
            .set("file_sha256", self.file_sha256.clone())
            .set("accepted", accepted)
            .set("loadable", self.loads)
            .set("edits", accept::edits(edits))
            .build()
    }

    /// The layout and the question, on the terminal; whether the answer is
    /// the one word that is a yes.
    fn ask(&self, on_stderr: bool) -> bool {
        // autorewritten
        let mut out: Box<dyn io::Write> = if on_stderr {
            Box::new(io::stderr())
        } else {
            Box::new(io::stdout())
        };
        let mut say = |text: &str| out.write_all(text.as_bytes()).and_then(|()| out.flush());
        let these = match self.judged.map_or(0, points) {
            // Only its format says that it is a draft.
            0 => "this layout as it is".into(),
            1 => "this point as it is".into(),
            n => format!("these {n} points as they are"),
        };

        let shown = say(&self.page());
        // What was typed while the media were read is no answer to this.
        sys::forget_input();
        let asked = shown.and_then(|()| say(&format!("\nType accept to take {these}: ")));
        let mut answer = String::new();
        let read = asked.and_then(|()| io::stdin().lock().take(1024).read_line(&mut answer));
        read.is_ok() && answer.trim() == "accept"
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
    // autoreviewed: original kept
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
    // autorewritten
    let disks = layout.arr_at(&["storage", "disks"]).iter();
    let disks: Vec<(String, String)> = disks
        .map(|d| {
            let name = render::plain(d.get_str("name").unwrap_or("?"));
            (name, show::size(d.get_u64("size_bytes").unwrap_or(0)))
        })
        .collect();
    let mut load = format!("bko-holt load {}", quoted(file));
    for (name, _) in &disks {
        let _ = write!(load, " --map {name}=TARGET");
    }

    let mut out = String::from("Next, as root, one after the other:\n");
    let mut step = |command: &str, does: &str| {
        let _ = write!(out, "  {command}\n      {does}\n");
    };
    if check {
        step(
            &command("--check", file, media),
            "looks at the file and the backup once more; writes nothing",
        );
    }
    let mut open = layout.arr_at(&["mondo", "open"]).iter();
    if open.any(|o| o.get_str("code") == Some(room::CODE)) {
        step(
            &with_media("check --layout", file, media),
            "counts how much room the files need; writes nothing.  It reads the whole\n      \
             backup, about as long as unpack.  Go on only if its last line says that\n      \
             the files fit.  It ends with exit status 7 if they don't, or may not",
        );
    }
    step(&load, "shows what will be done; writes nothing");
    let it = if disks.len() == 1 {
        "TARGET"
    } else {
        "each TARGET"
    };
    step(
        &format!("{load} --through mount --commit"),
        &format!(
            "ERASES {it}, makes the partitions and file systems on it, and mounts\n      \
             them at /mnt/bko-target"
        ),
    );
    step(
        &with_media("unpack --layout", file, media),
        "writes the files of the backup there",
    );
    step(&format!("{load} --only boot --commit"), &boot(layout));
    step(
        &format!("{load} --only close --commit"),
        "unmounts it all: then the machine can be started from it",
    );

    let _ = if let [(_, size)] = &disks[..] {
        writeln!(
            out,
            "TARGET is the disk to erase, at least {size}.\nName it {LINK}"
        )
    } else {
        let sizes: Vec<_> = disks.iter().map(|(n, s)| format!("{n} {s}")).collect();
        let sizes = sizes.join(", ");
        writeln!(
            out,
            "Each TARGET is a disk to erase, of at least the old one's size: {sizes}.\n\
             Name each {LINK}"
        )
    };
    out
}

/// What `load --only boot` does.  Of several disks it names the one that GRUB
/// is written to.
fn boot(layout: &Value) -> String {
    // autorewritten
    if layout.str_at(&["firmware", "mode"]) == Some("uefi") {
        return "makes the initramfs and GRUB's menu there, sees to GRUB on the EFI system\n      \
                partition, and enters the system in this machine's firmware"
            .into();
    }
    let disks = layout.arr_at(&["storage", "disks"]);
    let has_code = |d: &&Value| d.get("boot_code").is_some_and(|b| !b.is_null());
    let name = disks.iter().find(has_code).and_then(|d| d.get_str("name"));
    let on = match name {
        Some(name) if disks.len() > 1 => format!("{}'s TARGET", render::plain(name)),
        _ => "TARGET".into(),
    };
    format!(
        "makes the initramfs and GRUB's menu there, and writes GRUB to the start of\n      {on}"
    )
}

/// `bko-mondo layout` in one of its forms that take FILE.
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
    let odd = |c: char| c.is_control() || entry::unseen(c);
    match path.to_str() {
        Some(text) if !text.contains(odd) => show::word(text),
        _ => entry::show(path.as_os_str().as_bytes()),
    }
}

#[cfg(test)]
mod tests {
    use super::super::testing::*;
    use super::*;
    use std::ffi::OsStr;
    use std::fs;
    use std::os::unix::fs::symlink;

    fn dirs<const N: usize>(all: [&str; N]) -> [PathBuf; N] {
        all.map(Into::into)
    }

    fn list(all: impl IntoIterator<Item = Value>) -> Value {
        Value::Arr(all.into_iter().collect())
    }

    /// V with nothing in it to say yes to.
    fn settled_one(v: &Value) -> Value {
        let mut v = v.clone();
        set(&mut v, "/mondo/open", list([]));
        set(&mut v, "/format", READY);
        v
    }

    /// `rlvm` with a second disk, `vdb`.
    fn two_disks() -> Value {
        let mut f = rlvm();
        data_group(&mut f, "data", &["a"]);
        made(&f, &["vdb.use=yes"])
    }

    #[test]
    fn a_command_can_be_copied() {
        // autorewritten
        for (path, want) in [
            ("/root/a.json", "/root/a.json"),
            ("/mnt/my disc", "'/mnt/my disc'"),
            ("a'b$(x)", "'a'\\''b$(x)'"),
            ("", "''"),
            ("/mnt/\u{e4}", "'/mnt/\u{e4}'"),
            // These have no form to copy, and must not look as if they had.
            ("a\nb c", "a\\012b c"),
            ("a\u{202e}b", "a\\342\\200\\256b"),
        ] {
            assert_eq!(quoted(Path::new(path)), want);
        }
        let odd = OsStr::from_bytes(b"/mnt/\xff");
        assert_eq!(quoted(Path::new(odd)), "/mnt/\\377");
    }

    /// `BKO_HOLT_NO_COMMIT` leaves whoever wanted a file without one.
    #[test]
    fn a_file_that_was_not_written_is_nothing_to_load() {
        // autorewritten
        let draft = made(&deb(), &[]);
        let whole = settled_one(&draft);
        for (layout, asked, written, want) in [
            (&whole, true, false, (EXIT_INCOMPLETE, false)),
            (&whole, true, true, (EXIT_OK, true)),
            (&whole, false, false, (EXIT_OK, true)),
            (&draft, true, false, (EXIT_INCOMPLETE, false)),
            (&draft, true, true, (EXIT_INCOMPLETE, false)),
            (&draft, false, false, (EXIT_INCOMPLETE, false)),
        ] {
            assert_eq!(outcome(layout, asked, written), want);
        }
    }

    #[test]
    fn a_draft_is_to_be_accepted_next() {
        // autorewritten
        let v = made(&ubuefi(), &[]);
        let file = Path::new("/root/ubuefi.json");
        let want = "
Written to /root/ubuefi.json, as a draft:
bko-holt doesn't load it until it is accepted.  Before that it only says
    not a bko-holt dump (format \"bko-mondo-draft\", want \"bko-holt\")

Nothing has been written to a disk.  To go on with these guesses:
    bko-mondo layout --accept /root/ubuefi.json --media /mnt/a --media /mnt/b
";
        assert_eq!(next(&v, file, &dirs(["/mnt/a", "/mnt/b"])), want);
        // It is what holt says.
        let holt = include_str!("../../../holt/src/load/layout.rs");
        assert!(holt.contains(r#""not a bko-holt dump (format {format:?}, want {:?})""#));
        let draft = super::super::assemble::DRAFT;
        assert!(DRAFT.contains(&format!("(format {draft:?}, want {READY:?})")));
        // Several disks change nothing: no word of `load` before the yes.
        assert!(!next(&two_disks(), Path::new("a"), &[]).contains("bko-holt load"));
    }

    #[test]
    fn what_needs_no_yes_goes_on_at_once() {
        // autorewritten
        let v = settled_one(&made(&ubuefi(), &[]));
        let got = next(&v, Path::new("a"), &dirs(["/m"]));
        let start = "
Mondo recorded everything that is needed.  There is nothing to accept.

Written to a.  Next, as root, one after the other:
  bko-mondo layout --check a --media /m
";
        assert!(got.starts_with(start), "{got}");
        let want = "
Mondo recorded everything that is needed.  There is nothing to accept.

No file was written.  For one:
    bko-mondo layout --output FILE --media /m
";
        assert_eq!(unwritten_yet(&v, &answers(&[]), &dirs(["/m"])), want);
    }

    #[test]
    fn the_steps_and_what_each_does() {
        // autorewritten
        let v = made(&ubuefi(), &[]);
        let got = steps(&v, Path::new("/root/ubuefi.json"), &dirs(["/mnt/a"]), true);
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
        // After --check it isn't said again.
        let got = steps(&v, Path::new("a b"), &dirs(["/m"]), false);
        let start = "Next, as root, one after the other:\n  bko-holt load 'a b' --map ";
        assert!(got.starts_with(start), "{got}");
        assert!(got.contains("\n  bko-mondo unpack --layout 'a b' --media /m\n"));
    }

    /// Where the files may not fit, that is found out before a disk is erased.
    #[test]
    fn the_room_is_counted_before_a_disk_is_erased() {
        // autorewritten
        let mut f = ubuefi();
        f.names.sets = [(vec![String::new()], 5000)].into();
        let got = steps(&made(&f, &[]), Path::new("a"), &dirs(["/m"]), true);
        let look = "writes nothing
  bko-mondo check --layout a --media /m
      counts how much room the files need; writes nothing.  It reads the whole
      backup, about as long as unpack.  Go on only if its last line says that
      the files fit.  It ends with exit status 7 if they don't, or may not
  bko-holt load a --map vda=TARGET
      shows";
        assert!(got.contains(look), "{got}");
    }

    /// With a BIOS that is a disk itself, named where there are several.
    #[test]
    fn where_grub_is_written_to() {
        // autorewritten
        let on = |v: &Value| {
            let got = steps(v, Path::new("a"), &[], false);
            assert!(!got.contains("firmware"), "{got}");
            let does = "\n      makes the initramfs and GRUB's menu there, and writes GRUB to the start of\n      ";
            let (_, on) = got.split_once(does).expect(&got);
            on.split_once('\n').unwrap().0.to_string()
        };
        assert_eq!(on(&made(&deb(), &[])), "TARGET");
        let mut v = two_disks();
        assert_eq!(on(&v), "vda's TARGET");
        // It isn't the first disk that counts, but the one with the code.
        let code = at(&v, "/storage/disks/0/boot_code").clone();
        set(&mut v, "/storage/disks/0/boot_code", Value::Null);
        assert_eq!(on(&v), "TARGET");
        if let Some(d) = v.at_mut(&["storage", "disks", "1"]) {
            d.put("boot_code", code);
        }
        assert_eq!(on(&v), "vdb's TARGET");
        set(&mut v, "/storage/disks/1/name", Value::Null);
        assert_eq!(on(&v), "TARGET");
    }

    #[test]
    fn each_disk_is_named_with_its_size() {
        // autorewritten
        let mut v = two_disks();
        let got = steps(&v, Path::new("a"), &[], true);
        for part in [
            " --map vda=TARGET --map vdb=TARGET --through mount --commit\n      ERASES each \
             TARGET, makes",
            "\nEach TARGET is a disk to erase, of at least the old one's size: vda 16 GiB, vdb 10 \
             GiB.\nName each by its link in /dev/disk/by-id (",
        ] {
            assert!(got.contains(part), "{got}");
        }
        // bko-holt takes no serial number there.
        assert!(!got.contains("serial"));
        // A file may say anything of its disks.
        set(&mut v, "/storage/disks/0/name", Value::Null);
        set(&mut v, "/storage/disks/0/size_bytes", Value::Null);
        set(&mut v, "/storage/disks/1/name", "v\nb");
        let got = steps(&v, Path::new("a"), &[], true);
        assert!(got.contains(" --map ?=TARGET --map v?b=TARGET\n"), "{got}");
        assert!(got.contains(" size: ? 0 bytes, v?b 10 GiB.\n"), "{got}");
        set(&mut v, "/storage/disks", list([]));
        let got = steps(&v, Path::new("a"), &[], true);
        assert!(got.contains("\n  bko-holt load a\n"), "{got}");
        assert!(got.contains("ERASES each TARGET, "), "{got}");
        assert!(got.contains(" size: .\nName each by "), "{got}");
    }

    /// `--accept` takes no answers, and no file is written over.
    #[test]
    fn how_to_change_a_guess_is_said_once() {
        // autorewritten
        let given = answers(&["vda.table=dos"]);
        let mut v = make::make(&no_log(deb()), &given).unwrap();
        let want = "\
To change one, make the layout again, in a new file:
    bko-mondo layout --output NEWFILE --media /m --set vda.table=dos --set NAME=VALUE
";
        let got = go_on(&v, Path::new("a"), &dirs(["/m"]));
        assert!(got.ends_with(&format!(" --media /m\n{want}")), "{got}");
        let got = unwritten_yet(&v, &given, &dirs(["/m"]));
        assert!(got.ends_with("\nTo change one, put --set NAME=VALUE behind that.\n"));
        // An answer stays one word, on one line.
        let odd = ["b=it's $(x)", "a=1\n2"].map(Value::from);
        set(
            &mut v,
            "/mondo/answers",
            list(odd.into_iter().chain([Value::Null])),
        );
        let want = " --output NEWFILE --media /m --media '/n o' --set 'b=it'\\''s $(x)' --set \
                    'a=1?2' --set NAME=VALUE\n";
        let got = another(&v, &dirs(["/m", "/n o"]));
        assert!(got.ends_with(want), "{got}");
        // Nothing on the page can be changed.
        assert_eq!(another(&made(&deb(), &[]), &[]), "");
    }

    #[test]
    fn a_layout_in_no_file_has_nothing_to_accept_yet() {
        // autorewritten
        let given = answers(&["vda.use=yes", "boot.entry=ubuntu"]);
        let mut v = make::make(&ubuefi(), &given).unwrap();
        let want = "
Nothing has been written to a disk.  To go on with these guesses, write the
layout to a file first, and then accept that:
    bko-mondo layout --output FILE --media '/mnt/a b' --set boot.entry=ubuntu --set vda.use=yes
";
        assert_eq!(unwritten_yet(&v, &given, &dirs(["/mnt/a b"])), want);
        // The user's own answers are no guesses, but want a yes too.
        set(&mut v, "/mondo/open", list([]));
        let got = unwritten_yet(&v, &given, &[]);
        assert!(
            got.contains("To go on with it as it is, write the\n"),
            "{got}"
        );
        let got = go_on(&v, Path::new("a"), &[]);
        assert!(got.contains("To go on with it as it is:\n"), "{got}");
    }

    #[test]
    fn a_yes_is_to_the_answers_and_the_edits_too() {
        let f = ubuefi();
        let mut file = made(&f, &["vda.use=yes", "boot.entry=ubuntu"]);
        let open = file.arr_at(&["mondo", "open"]).len();
        assert!(open > 0);
        assert_eq!(points(&accept::judge(&file, &f).unwrap()), open + 2);
        set(&mut file, "/host/hostname", "other");
        assert_eq!(points(&accept::judge(&file, &f).unwrap()), open + 3);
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

    struct Tmp(PathBuf);

    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Nobody waits for the media to hear that the file is no good.
    #[test]
    fn a_wrong_file_is_told_before_a_medium_is_opened() {
        // autorewritten
        let dir = format!("bko-mondo-run-{}", std::process::id());
        let tmp = Tmp(std::env::temp_dir().join(dir));
        fs::create_dir(&tmp.0).unwrap();
        let at = |name: &str| tmp.0.join(name);
        fs::write(at("binary"), b"{\"a\": \"\xff\"}").unwrap();
        fs::write(at("text"), "{").unwrap();
        fs::write(at("json"), "{}").unwrap();
        symlink("json", at("link")).unwrap();
        symlink("nothing", at("dangling")).unwrap();
        let tools = Tools::default();
        let with = With {
            media: &[],
            tools: &tools,
            no_commit: false,
            json: false,
        };
        let stop = |action: &Action| {
            let f = run(action, with).unwrap_err();
            assert_eq!(f.exit, EXIT_REFUSED);
            (f.stop.why.code, f.stop.why.text)
        };
        let no_media = render::tests::no_media();
        for (name, code, text) in [
            ("missing", "not_a_layout", "missing: "),
            ("missing/a", "output", "the directory of "),
            ("link", "output", "link is a symbolic link"),
            ("dangling", "output", "dangling is a symbolic link"),
            ("binary", "not_a_layout", "binary isn't UTF-8"),
            ("text", "not_a_layout", "text isn't JSON: "),
        ] {
            let file = at(name);
            let checked = stop(&Action::Check(file.clone()));
            assert_eq!(checked.0, code, "{name}");
            assert!(checked.1.contains(text), "{}", checked.1);
            // `check --layout` and `unpack --layout` say the same.
            let s = places(&file, &no_media, &tools).unwrap_err();
            assert_eq!((s.why.code, s.why.text), checked);
            let s = usable(&file, &[], &no_media, &tools).unwrap_err();
            assert_eq!((s.why.code, s.why.text), checked);
        }
        // Whether it is of this backup only the media can tell.
        let checked = stop(&Action::Check(at("json")));
        assert_eq!(checked.0, "medium_missing");

        let make = |name: &str| Action::Make {
            answers: answers(&[]),
            output: Some(at(name)),
        };
        for name in ["json", "dangling", "missing/a"] {
            assert_eq!(stop(&make(name)).0, "output", "{name}");
        }
        assert_eq!(stop(&make("new")).0, "medium_missing");
        assert!(!at("new").exists());
    }
}
