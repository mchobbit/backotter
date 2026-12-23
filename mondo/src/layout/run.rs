//! `bko-mondo layout`: its three forms, from the media to the file.

use super::accept::{self, Judged};
use super::assemble::READY;
use super::file::{self, Spot};
use super::{Answers, Facts, Level, Stop, facts, gather, make, show};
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
                // `--check` is the last step before this one.
                let load = load(&layout, file);
                format!("\n{}  Next:\n{load}", settled(&judged))
            };
            let report = Report {
                action: "check",
                file: Some(file),
                written: false,
                media: &media,
                layout: &layout,
                judged: Some(&judged),
                file_sha256: Some(sha256::hex(&read.bytes)),
                exit,
            };
            report.done(with.json, &end, true)
        }
        Action::Accept { file, hash } => accepted(file, hash.as_deref(), with),
    }
}

/// Neither `load` nor who looks at the file's format can see it.
const SLIPPED: &str = "  But bko-holt would load it: the file was changed after it was
accepted, or its format was changed by hand.  Don't load it as it is.";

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
        "\nNothing has been written to a disk.  To go on with {}:\n    {}\n",
        these(made),
        command("--accept", file, media)
    )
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
    Ok(facts::read(&gather::backup(media, tools)?))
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
}

/// The layout FILE is good for MEDIA and nothing in it waits for a yes: what
/// `unpack --layout` asks before it writes.
///
/// # Errors
///
/// `--check`'s, and `layout_not_accepted`.
pub fn usable(file: &Path, dirs: &[PathBuf], media: &Media, tools: &Tools) -> Result<Usable, Stop> {
    let read = Read::open(file)?;
    let judged = accept::judge(&read.layout, &facts(media, tools)?)?;
    if judged.open() {
        let what = if judged.slipped() {
            "the layout was changed after it was accepted, or never was, though bko-holt loads it"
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
        return Err(refuse("not_understood", text));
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
    let report = Report {
        action: "make",
        file: output,
        written,
        media: &media,
        layout: &layout,
        judged: None,
        file_sha256: written.then(|| sha256::hex(&bytes)),
        exit: if accept::wanting(&layout) {
            EXIT_INCOMPLETE
        } else {
            EXIT_OK
        },
    };
    report.done(with.json, &end, true)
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
        file_sha256: Some(sha256::hex(&read.bytes)),
        exit: EXIT_OK,
    };
    if !judged.open() {
        let next = after(&read.layout, file, with.media);
        let end = format!("\n{}  Next:\n{next}", settled(&judged));
        return report.done(with.json, &end, true);
    }
    // What was shown for the question isn't shown again after it.
    let shown = hash.is_none();
    if shown && !report.ask(at == Some(Asked::Stderr)) {
        report.exit = EXIT_INCOMPLETE;
        return report.done(with.json, "Not accepted.  Nothing was written.\n", false);
    }
    if with.no_commit {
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
    report.file_sha256 = Some(sha256::hex(&bytes));
    let name = quoted(file);
    let end = format!(
        "\nAccepted, and written to {name}.  Next:\n{}",
        after(&layout, file, with.media)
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
    file_sha256: Option<String>,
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
        render::head("bko-mondo-layout", self.exit)
            .set("action", self.action)
            .set("file", file)
            .set("written", self.written)
            .set("media", render::media(self.media))
            .set("layout", self.layout.clone())
            .set("token", token)
            .set("file_sha256", self.file_sha256.clone())
            .set("accepted", self.judged.is_some_and(|j| j.accepted))
            // As the file is, not as it should be.
            .set(
                "loadable",
                self.judged
                    .map_or_else(|| self.layout.get_str("format") == Some(READY), |j| j.loads),
            )
            .set(
                "edits",
                accept::edits(self.judged.map_or(&[], |j| &j.edits)),
            )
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

/// What to do with the file that was just written.
fn next(layout: &Value, file: &Path, media: &[PathBuf]) -> String {
    let name = quoted(file);
    if accept::wanting(layout) {
        let end = go_on(layout, file, media);
        return format!(
            "\nWritten to {name}, as a draft: bko-holt doesn't load it until it is accepted.\n{end}"
        );
    }
    let next = after(layout, file, media);
    format!("\n{NOTHING_OPEN}\n\nWritten to {name}.  Next:\n{next}")
}

/// The end of the page of a layout that is in no file.
fn unwritten_yet(layout: &Value, answers: &Answers, media: &[PathBuf]) -> String {
    let mut command = String::from("bko-mondo layout --output FILE");
    for a in answers.list() {
        let _ = write!(command, " --set {}", show::word(&render::plain(&a)));
    }
    for m in media {
        let _ = write!(command, " --media {}", quoted(m));
    }
    if accept::wanting(layout) {
        format!(
            "\nNothing has been written to a disk.  To go on with {}, write the\n\
             layout to a file first, and then accept that:\n    {command}\n",
            these(layout)
        )
    } else {
        format!("\n{NOTHING_OPEN}\n\nNo file was written.  For one:\n    {command}\n")
    }
}

/// The commands for a layout that is accepted, or needs no yes: a look at it,
/// since `load` sees no change made after this, and then `load`.
fn after(layout: &Value, file: &Path, media: &[PathBuf]) -> String {
    let check = command("--check", file, media);
    format!("  {check}\n{}", load(layout, file))
}

/// How to name a disk to bko-holt's `--map`, which takes no serial number.
/// The links have the serial number in them; `sdb` can be another disk after the
/// next start.
const LINK: &str = "by its link in /dev/disk/by-id (\"ls -l /dev/disk/by-id\" shows which
disk each one is), or like /dev/sdb if it has no link there.";

/// The command that plans the restore; it writes only with `--commit`.
fn load(layout: &Value, file: &Path) -> String {
    let disks = layout.arr_at(&["storage", "disks"]);
    let disks: Vec<(String, String)> = disks
        .iter()
        .map(|d| {
            let name = render::plain(d.get_str("name").unwrap_or("?"));
            (name, show::size(d.get_u64("size_bytes").unwrap_or(0)))
        })
        .collect();
    let mut out = format!("  bko-holt load {}", quoted(file));
    for (name, _) in &disks {
        let _ = write!(out, " --map {name}=TARGET");
    }
    if let [(_, size)] = &disks[..] {
        let _ = write!(
            out,
            "\nTARGET is the disk to erase, at least {size}.\nName it {LINK}\n"
        );
    } else {
        let sizes: Vec<_> = disks.iter().map(|(n, s)| format!("{n} {s}")).collect();
        let _ = write!(
            out,
            "\nEach TARGET is a disk to erase, of at least the old one's size: {}.\nName each {LINK}\n",
            sizes.join(", ")
        );
    }
    out
}

fn command(form: &str, file: &Path, media: &[PathBuf]) -> String {
    let mut out = format!("bko-mondo layout {form} {}", quoted(file));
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

    #[test]
    fn what_comes_next() {
        let v = made(&ubuefi(), &[]);
        let got = next(
            &v,
            Path::new("/root/ubuefi.json"),
            &["/mnt/a".into(), "/mnt/b".into()],
        );
        let want = "
Written to /root/ubuefi.json, as a draft: bko-holt doesn't load it until it is accepted.

Nothing has been written to a disk.  To go on with these guesses:
    bko-mondo layout --accept /root/ubuefi.json --media /mnt/a --media /mnt/b
";
        assert_eq!(got, want);
        let got = after(&v, Path::new("/root/ubuefi.json"), &["/mnt/a".into()]);
        let want = "  bko-mondo layout --check /root/ubuefi.json --media /mnt/a
  bko-holt load /root/ubuefi.json --map vda=TARGET
TARGET is the disk to erase, at least 16 GiB.
Name it by its link in /dev/disk/by-id (\"ls -l /dev/disk/by-id\" shows which
disk each one is), or like /dev/sdb if it has no link there.
";
        assert_eq!(got, want);
        // Nothing to accept: at once.
        let mut whole = v.clone();
        set(&mut whole, "/mondo/open", Value::Arr(Vec::new()));
        let got = next(&whole, Path::new("a"), &["/m".into()]);
        let start = "
Mondo recorded everything that is needed.  There is nothing to accept.

Written to a.  Next:
  bko-mondo layout --check a --media /m
  bko-holt load a --map vda=TARGET
";
        assert!(got.starts_with(start), "{got}");
        // bko-holt takes no serial number there.
        let mut two = rlvm();
        data_group(&mut two, "data", &["a"]);
        let v = made(&two, &["vdb.use=yes"]);
        assert!(!next(&v, Path::new("a"), &[]).contains("bko-holt load"));
        let got = after(&v, Path::new("a"), &[]);
        assert!(got.contains(" --map vda=TARGET --map vdb=TARGET\nEach TARGET"));
        assert!(got.contains("\nName each by its link in /dev/disk/by-id ("));
        assert!(!got.contains("serial"));
    }

    #[test]
    fn a_layout_in_no_file_has_nothing_to_accept_yet() {
        let set = answers(&["vda.use=yes", "boot.entry=ubuntu"]);
        let v = make::make(&ubuefi(), &set).unwrap();
        let got = unwritten_yet(&v, &set, &["/mnt/a b".into()]);
        let want = "
Nothing has been written to a disk.  To go on with these guesses, write the
layout to a file first, and then accept that:
    bko-mondo layout --output FILE --set boot.entry=ubuntu --set vda.use=yes --media '/mnt/a b'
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
