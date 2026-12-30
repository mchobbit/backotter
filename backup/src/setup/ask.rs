//! Who answers setup's questions: the person at the terminal (`Terminal`),
//! or an answers file (`FromFile`, `setup --answers FILE`).  The sequence
//! (setup/mod.rs) asks through `Ask` and checks every answer itself, so
//! both are held to the same rules.

use super::answers::{Answers, TargetAnswer};
use super::disks::{Choice, Disk, Role, names_disk, names_fs};
use super::offers::{KeyboardOffer, keyboard_shown};
use crate::config::{Hook, Keyboard, exclude_ok};
use crate::exit::{Exit, Stop};
use crate::hook::db::Kind;
use crate::hook::{DUMP_DIR, Offer};
use crate::tree::Item;
use bko_holt::recovery::{self, Words};
use std::error::Error;
use std::fmt::Write as _;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

/// A password, wiped when dropped; never shown by Debug.
pub struct Pw(String);

impl Pw {
    /// # Errors
    ///
    /// It is empty or holds a line break (rustic-bko reads the password
    /// file's first line) or a NUL.
    pub fn new(s: String) -> Result<Self, String> {
        // autorewritten
        // A Pw before it is judged: a refused one is wiped too.
        let pw = Pw(s);
        if pw.0.is_empty() {
            return Err("an empty password".into());
        }
        if pw.0.contains(['\n', '\r', '\0']) {
            return Err("a password with a line break in it".into());
        }
        Ok(pw)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Drop for Pw {
    fn drop(&mut self) {
        recovery::zeroize_string(&mut self.0);
    }
}

impl std::fmt::Debug for Pw {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Pw(not shown)")
    }
}

/// One file system offered as the target: how it is shown, its UUID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetOffer {
    pub shown: String,
    pub uuid: String,
}

/// Setup's questions, by its steps (docs/design/bko-backup.md).
pub trait Ask {
    /// Whether a person answers (a wrong answer is asked again; from a
    /// file it stops setup).
    fn interactive(&self) -> bool;
    /// Shows LINE to the person (nothing from a file: the report says it).
    fn show(&mut self, line: &str);
    /// The bundle's folder, when the answers name one.
    fn bundle(&mut self) -> Option<PathBuf>;
    /// Step 3: whether D, an internal disk the system doesn't need, is
    /// recorded or its file systems left out.  EARLIER: config.json leaves
    /// them out.
    ///
    /// # Errors
    ///
    /// No answer for it.
    fn disk(&mut self, d: &Disk, earlier: bool) -> Result<Choice, Stop>;
    /// Step 3: whether ITEM, on a recorded disk and in no backup, is left
    /// out.  EARLIER: config.json leaves it out.
    ///
    /// # Errors
    ///
    /// No answer.
    fn leave_out(&mut self, item: &Item, earlier: bool) -> Result<bool, Stop>;
    /// Step 3, after every `disk` and `leave_out`: whether each answer
    /// named something setup listed, and no more than one disk.
    ///
    /// # Errors
    ///
    /// One named nothing setup listed, or two disks.
    fn disks_done(&mut self, disks: &[Disk]) -> Result<(), Stop>;
    /// Step 4: where the backups go.  SUGGEST: a REST path to suggest
    /// (`/<install-id>`).
    ///
    /// # Errors
    ///
    /// No answer.
    fn target(&mut self, offers: &[TargetOffer], suggest: &str) -> Result<TargetAnswer, Stop>;
    /// Step 4, a REST server's login: the password of the user whom SHOWN,
    /// the URL without the password, names.
    ///
    /// # Errors
    ///
    /// No answer.
    fn login_password(&mut self, shown: &str) -> Result<Pw, Stop>;
    /// Step 5, only when `interactive`: the server at SHOWN has no
    /// repository there or refused the login, which rustic-bko can't tell
    /// apart.  True: the login's password is typed again; false: a new
    /// repository is made there.
    ///
    /// # Errors
    ///
    /// No answer.
    fn login_again(&mut self, shown: &str) -> Result<bool, Stop> {
        let _ = shown;
        Ok(false)
    }
    /// Step 5, a new repository: the password, typed twice.
    ///
    /// # Errors
    ///
    /// No answer, or none that is a password.
    fn new_password(&mut self) -> Result<Pw, Stop>;
    /// Step 5, an existing repository: the password, typed once; ATTEMPT
    /// counts from 0 (a password it didn't take asks again).
    ///
    /// # Errors
    ///
    /// No answer, or no more tries.
    fn password(&mut self, attempt: u32) -> Result<Pw, Stop>;
    /// Step 5: whether the existing repository SHOWN, with no backup yet,
    /// is this machine's own.
    ///
    /// # Errors
    ///
    /// No answer.
    fn adopt_empty(&mut self, shown: &str) -> Result<bool, Stop>;
    /// Step 6: the keyboard the password was typed on.
    ///
    /// # Errors
    ///
    /// No answer.
    fn keyboard(&mut self, offers: &[KeyboardOffer]) -> Result<Keyboard, Stop>;
    /// Step 7: the password hint (None: no hint).
    ///
    /// # Errors
    ///
    /// No answer.
    fn hint(&mut self) -> Result<Option<String>, Stop>;
    /// Step 8: whether to make a recovery key.  `HAS_ONE`: setup's earlier
    /// one is on this repository already (its words still open it).
    ///
    /// # Errors
    ///
    /// No answer.
    fn recovery(&mut self, has_one: bool) -> Result<bool, Stop>;
    /// Where `words` writes the words, when they go to a file (an answers
    /// file's `recovery_words_file`), for setup to check before it is
    /// written.
    fn words_file(&self) -> Option<PathBuf> {
        None
    }
    /// The words written by `words` open nothing after all (setup stopped
    /// before the key was added): the file setup made is zeroed and
    /// removed.
    fn words_unused(&mut self) {}
    /// A yes-or-no question whose answer from a file is no (the answers
    /// say yes by a key of their own, checked by the caller).
    ///
    /// # Errors
    ///
    /// No answer.
    fn confirm(&mut self, question: &str) -> Result<bool, Stop>;
    /// Step 8: the words shown once, and two of them typed back.
    ///
    /// # Errors
    ///
    /// They weren't typed back, or couldn't be kept.
    fn words(&mut self, w: &Words) -> Result<(), Stop>;
    /// Step 9: the folders left out, of config.json's earlier ones (KEPT)
    /// and any given now.
    ///
    /// # Errors
    ///
    /// No answer.
    fn excludes(&mut self, kept: &[String]) -> Result<Vec<String>, Stop>;
    /// Step 10: the hooks, from config.json's earlier ones (KEPT) and
    /// setup's examples (OFFERS) for the databases it found running; none
    /// is added that the person (or the answers file) didn't ask for.
    ///
    /// # Errors
    ///
    /// No answer.
    fn hooks(&mut self, kept: &[Hook], offers: &[Offer]) -> Result<Vec<Hook>, Stop>;
    /// Step 11: whether to make a first run now.
    ///
    /// # Errors
    ///
    /// No answer.
    fn first_run(&mut self) -> Result<bool, Stop>;
}

fn bad_answers(text: impl Into<String>) -> Stop {
    Stop::new(Exit::Usage, "bad_answers", text)
}

/// The answers file's answers.
pub struct FromFile {
    pub a: Answers,
    /// Which entries of `a.record` and `a.leave_out` named something asked
    /// about: `disks_done` refuses the others.
    used_record: Vec<bool>,
    used_leave: Vec<bool>,
    /// The words file `words` made.
    written: Option<PathBuf>,
}

impl FromFile {
    pub fn new(a: Answers) -> Self {
        FromFile {
            used_record: vec![false; a.record.len()],
            used_leave: vec![false; a.leave_out.len()],
            written: None,
            a,
        }
    }

    fn repository_password(&self) -> Result<Pw, Stop> {
        first_line("password_file", &self.a.password_file)
    }
}

/// The password on the first line of the file P the answers' KEY names.
fn first_line(key: &str, p: &Path) -> Result<Pw, Stop> {
    password_in(p).map_err(|e| bad_answers(format!("{key} {}: {e}", p.display())))
}

/// The password on P's first line.  Only root or the caller may own P, and
/// only its owner read it.
fn password_in(p: &Path) -> Result<Pw, Box<dyn Error>> {
    // autorewritten
    // Checked open: the file read is the one checked.
    let f = File::open(p)?;
    let m = f.metadata()?;
    let me = bko_holt::sys::euid();
    if m.uid() != 0 && m.uid() != me {
        return Err(format!("it is owned by uid {}, neither root nor {me}", m.uid()).into());
    }
    if m.mode() & 0o077 != 0 {
        return Err(format!(
            "it has mode {:o}: it holds a password, so only its owner may read it (chmod 600)",
            m.mode() & 0o7777
        )
        .into());
    }
    let mut text = String::new();
    let read = f.take(4096).read_to_string(&mut text);
    // What was read is wiped, and in a Pw, before READ's error is told.
    let first = text.lines().next().unwrap_or("").to_string();
    recovery::zeroize_string(&mut text);
    let pw = Pw::new(first);
    read?;
    Ok(pw?)
}

impl Ask for FromFile {
    fn interactive(&self) -> bool {
        false
    }

    fn show(&mut self, _line: &str) {}

    fn bundle(&mut self) -> Option<PathBuf> {
        self.a.bundle.clone()
    }

    /// The answers' own, never config.json's (nor in `leave_out`).
    fn disk(&mut self, d: &Disk, _earlier: bool) -> Result<Choice, Stop> {
        // autorewritten
        if let Some(i) = self.a.record.iter().position(|e| names_disk(e, d)) {
            self.used_record[i] = true;
            return Ok(Choice::Record);
        }
        let mut entries = Vec::new();
        let mut missing = Vec::new();
        for f in &d.fss {
            match self.a.leave_out.iter().position(|e| names_fs(e, f)) {
                Some(i) => entries.push(i),
                None => missing.push(f.what.as_str()),
            }
        }
        if d.fss.is_empty() || !missing.is_empty() {
            return Err(bad_answers(format!(
                "the answers neither record {} (disks.record: its serial or name) nor leave out {} (disks.leave_out: a mount point, UUID or ZFS pool)",
                d.shown,
                missing.join(", ")
            )));
        }
        for i in entries {
            self.used_leave[i] = true;
        }
        Ok(Choice::LeaveOut)
    }

    fn leave_out(&mut self, item: &Item, _earlier: bool) -> Result<bool, Stop> {
        // autorewritten
        let mut named = false;
        // Every entry that names it is used, not only the first.
        for (e, used) in self.a.leave_out.iter().zip(&mut self.used_leave) {
            if item.named(e) {
                *used = true;
                named = true;
            }
        }
        Ok(named)
    }

    fn disks_done(&mut self, disks: &[Disk]) -> Result<(), Stop> {
        // autorewritten
        let needed = |d: &Disk| matches!(d.role, Role::Needed(_));
        for (e, used) in self.a.record.iter().zip(&self.used_record) {
            let named: Vec<&Disk> = disks.iter().filter(|d| names_disk(e, d)).collect();
            if named.len() > 1 {
                let shown: Vec<&str> = named.iter().map(|d| d.shown.as_str()).collect();
                return Err(bad_answers(format!(
                    "disks.record {e:?} names {}: give the kernel name of the one meant",
                    shown.join(" and ")
                )));
            }
            // A needed disk is recorded without being asked about: naming
            // it is no mistake.
            if !used && !named.iter().any(|d| needed(d)) {
                return Err(bad_answers(format!(
                    "disks.record {e:?} names no internal disk setup lists"
                )));
            }
        }
        let mut leave_out = self.a.leave_out.iter().zip(&self.used_leave);
        let Some((e, _)) = leave_out.find(|(_, used)| !**used) else {
            return Ok(());
        };
        let needed_disk = disks
            .iter()
            .find(|d| needed(d) && d.fss.iter().any(|f| names_fs(e, f)));
        Err(bad_answers(match needed_disk {
            Some(d) => format!(
                "disks.leave_out {e:?} is on {}, which the system needs: it can't be left out",
                d.shown
            ),
            None => format!(
                "disks.leave_out {e:?} names no file system of an internal disk setup lists, and nothing on a recorded disk that no backup has"
            ),
        }))
    }

    fn target(&mut self, _offers: &[TargetOffer], _suggest: &str) -> Result<TargetAnswer, Stop> {
        Ok(self.a.target.clone())
    }

    fn login_password(&mut self, _shown: &str) -> Result<Pw, Stop> {
        match &self.a.target {
            TargetAnswer::Rest {
                login_password_file: Some(p),
                ..
            } => first_line("target.login_password_file", p),
            _ => Err(bad_answers("no target.login_password_file")),
        }
    }

    fn new_password(&mut self) -> Result<Pw, Stop> {
        self.repository_password()
    }

    fn password(&mut self, attempt: u32) -> Result<Pw, Stop> {
        // autorewritten
        // The file would only say the same again.
        if attempt > 0 {
            return Err(Stop::new(
                Exit::Failed,
                "wrong_password",
                format!(
                    "the repository doesn't take the password in {}",
                    self.a.password_file.display()
                ),
            ));
        }
        self.repository_password()
    }

    fn adopt_empty(&mut self, _shown: &str) -> Result<bool, Stop> {
        Ok(self.a.adopt_empty)
    }

    fn keyboard(&mut self, _offers: &[KeyboardOffer]) -> Result<Keyboard, Stop> {
        Ok(self.a.keyboard.clone())
    }

    fn hint(&mut self) -> Result<Option<String>, Stop> {
        Ok(self.a.password_hint.clone())
    }

    fn recovery(&mut self, _has_one: bool) -> Result<bool, Stop> {
        // autorewritten
        // The words' file must be new, in a folder that is there: said
        // before any repository is made.
        if let Some(p) = self.words_file() {
            if p.symlink_metadata().is_ok() {
                return Err(bad_answers(format!(
                    "recovery_words_file {} is there already: name a new file",
                    p.display()
                )));
            }
            let dir = p.parent().unwrap_or(Path::new("/"));
            if !dir.is_dir() {
                return Err(bad_answers(format!(
                    "recovery_words_file {}: its folder {} isn't there",
                    p.display(),
                    dir.display()
                )));
            }
        }
        Ok(self.a.recovery_key)
    }

    fn words_file(&self) -> Option<PathBuf> {
        self.a
            .recovery_words_file
            .clone()
            .filter(|_| self.a.recovery_key)
    }

    fn words_unused(&mut self) {
        if let Some(p) = self.written.take()
            && let Ok(m) = p.symlink_metadata()
        {
            if m.is_file() {
                crate::run::zero_file(&p, m.len());
            }
            let _ = std::fs::remove_file(&p);
        }
    }

    fn confirm(&mut self, _question: &str) -> Result<bool, Stop> {
        Ok(false)
    }

    fn words(&mut self, w: &Words) -> Result<(), Stop> {
        // autorewritten
        let Some(p) = &self.a.recovery_words_file else {
            return Err(bad_answers("recovery_key without recovery_words_file"));
        };
        // The words, as a person would have written them down.
        let mut line = w.words().join(" ");
        line.push('\n');
        let kept = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(p)
            .and_then(|mut f| {
                f.write_all(line.as_bytes())?;
                f.sync_all()
            });
        recovery::zeroize_string(&mut line);
        if let Err(e) = kept {
            // One not written in full is no use; one that was there
            // already isn't setup's to remove.
            if e.kind() != ErrorKind::AlreadyExists {
                let _ = std::fs::remove_file(p);
            }
            return Err(Stop::new(
                Exit::Failed,
                "recovery_words",
                format!(
                    "recovery_words_file {} (a new file): {e}; no recovery key was added",
                    p.display()
                ),
            ));
        }
        self.written = Some(p.clone());
        Ok(())
    }

    /// The answers' own list (no key: none), never config.json's.
    fn excludes(&mut self, _kept: &[String]) -> Result<Vec<String>, Stop> {
        Ok(self.a.excludes.clone())
    }

    /// The answers' `hooks` when they have the key (an empty list: none),
    /// else config.json's earlier ones; never an example.
    fn hooks(&mut self, kept: &[Hook], _offers: &[Offer]) -> Result<Vec<Hook>, Stop> {
        Ok(self.a.hooks.as_deref().unwrap_or(kept).to_vec())
    }

    fn first_run(&mut self) -> Result<bool, Stop> {
        Ok(self.a.first_run)
    }
}

/// The words as setup shows them: numbered, three to a row.
pub fn words_rows(w: &Words) -> String {
    // autorewritten
    // Room for all of it: a word has at most 8 letters, so a place takes 16
    // bytes, and the trimming always leaves room for the line break.  A
    // string that grew would leave copies of the words behind.
    let mut rows = String::with_capacity(16 * recovery::COUNT);
    for (n, word) in (1..).zip(w.words()) {
        let _ = write!(rows, "{n:>4}. {word:<10}");
        if n % 3 == 0 {
            rows.truncate(rows.trim_end().len());
            rows.push('\n');
        }
    }
    rows
}

/// Whether TYPED is word WANT as typed back: any case, in full or its
/// first four letters or more (recovery.rs's rule).
pub fn typed_word_ok(typed: &str, want: &str) -> bool {
    let t = typed.trim().to_lowercase();
    !t.is_empty() && (t == want || (t.len() >= 4 && want.starts_with(&t)))
}

/// Two different places among the 12 words, from SEED.
pub fn two_places(seed: [u8; 2]) -> [usize; 2] {
    let a = usize::from(seed[0]) % recovery::COUNT;
    // One of the 11 others: from A on, each is one place further.
    let b = usize::from(seed[1]) % (recovery::COUNT - 1);
    [a, if b < a { b } else { b + 1 }]
}

/// `de`, `de(nodeadkeys)` or `de nodeadkeys` as XKB names.
pub fn parse_xkb(a: &str) -> Option<Keyboard> {
    // autorewritten
    let (layout, variant) = match a.split_once('(') {
        Some((layout, rest)) => (layout, rest.strip_suffix(')')?),
        None => a.split_once(' ').unwrap_or((a, "")),
    };
    let (layout, variant) = (layout.trim(), variant.trim());
    let name_ok = |s: &str| {
        s.len() <= 32
            && s.bytes()
                .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
    };
    (!layout.is_empty() && name_ok(layout) && name_ok(variant)).then(|| Keyboard::Xkb {
        layout: layout.to_string(),
        variant: variant.to_string(),
    })
}

fn no_answer() -> Stop {
    Stop::new(
        Exit::Failed,
        "no_answer",
        "setup stopped: the terminal gave no answer",
    )
}

/// The person at the terminal: `/dev/tty`, read and written.
pub struct Terminal {
    out: File,
    input: BufReader<File>,
}

impl Terminal {
    /// Clears the screen, scroll-back included.
    const CLEAR: &str = "\x1b[H\x1b[2J\x1b[3J";

    /// The controlling terminal.
    ///
    /// # Errors
    ///
    /// Exit 2: there is none (`--answers FILE` then).
    pub fn open() -> Result<Self, Stop> {
        // autorewritten
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/tty")
            .map_err(|e| {
                Stop::new(
                    Exit::Usage,
                    "no_terminal",
                    format!("setup needs a terminal (/dev/tty: {e}), or --answers FILE"),
                )
            })?;
        let out = f.try_clone().map_err(|_| no_answer())?;
        Ok(Terminal {
            out,
            input: BufReader::new(f),
        })
    }

    /// Writes S now.  A terminal that is gone is noticed by the next read.
    fn put(&mut self, s: &str) {
        let _ = self.out.write_all(s.as_bytes());
    }

    /// The next line typed, without its line break.
    fn typed(&mut self) -> Result<String, Stop> {
        // autorewritten
        let mut l = String::new();
        let read = {
            let _at = tty::Prompt::start();
            self.input.read_line(&mut l)
        };
        if matches!(read, Ok(0) | Err(_)) {
            // It may hold the start of a password.
            recovery::zeroize_string(&mut l);
            return Err(no_answer());
        }
        // Cut in place, not copied.
        l.truncate(l.trim_end_matches(['\n', '\r']).len());
        Ok(l)
    }

    fn line(&mut self, prompt: &str) -> Result<String, Stop> {
        self.put(prompt);
        self.typed()
    }

    /// Asks PROMPT until TAKE takes the answer (trimmed), saying AGAIN
    /// after each one it doesn't.
    fn answer<T>(
        &mut self,
        prompt: &str,
        again: &str,
        take: impl Fn(&str) -> Option<T>,
    ) -> Result<T, Stop> {
        // autorewritten
        loop {
            if let Some(t) = take(self.line(prompt)?.trim()) {
                return Ok(t);
            }
            self.show(again);
        }
    }

    fn yes(&mut self, question: &str, default: bool) -> Result<bool, Stop> {
        // autorewritten
        let keys = if default { "Y/n" } else { "y/N" };
        let prompt = format!("{question} [{keys}] ");
        self.answer(&prompt, "Say y or n.", |a| {
            let a = a.to_lowercase();
            match a.as_str() {
                "" => Some(default),
                "y" | "yes" => Some(true),
                "n" | "no" => Some(false),
                _ => None,
            }
        })
    }

    /// A password typed without echo, asked for again while what is typed
    /// can't be one (Enter alone): only the end of the input ends setup.
    fn secret(&mut self, prompt: &str) -> Result<Pw, Stop> {
        // autorewritten
        loop {
            self.put(prompt);
            let typed = {
                let _quiet = tty::Echo::off(&self.out);
                self.typed()
            };
            // The Enter typed wasn't echoed either.
            self.put("\n");
            match Pw::new(typed?) {
                Ok(pw) => return Ok(pw),
                Err(e) => self.show(&e),
            }
        }
    }

    /// Whether two of the words of W, at random places, are typed back.
    fn typed_back(&mut self, w: &Words) -> Result<bool, Stop> {
        // autorewritten
        let mut seed = [0u8; 2];
        let _ = File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut seed));
        let mut ok = true;
        // Both are asked for, whatever the first was.
        for p in two_places(seed) {
            // In a Pw, to be wiped.
            let t = Pw(self.line(&format!("Word {}: ", p + 1))?);
            ok &= typed_word_ok(t.as_str(), w.words()[p]);
        }
        Ok(ok)
    }
}

/// The one of OFFERS shown as number N, counted from 1.
fn numbered<T>(offers: &[T], n: usize) -> Option<&T> {
    offers.get(n.checked_sub(1)?)
}

impl Ask for Terminal {
    fn interactive(&self) -> bool {
        true
    }

    fn show(&mut self, line: &str) {
        self.put(&format!("{line}\n"));
    }

    fn bundle(&mut self) -> Option<PathBuf> {
        None
    }

    fn disk(&mut self, d: &Disk, earlier: bool) -> Result<Choice, Stop> {
        // autorewritten
        self.show(&format!(
            "\nDisk {}, an internal disk the system doesn't need:",
            d.shown
        ));
        for f in &d.fss {
            self.show(&format!("  {} ({} {})", f.what, f.fstype, f.source));
        }
        let leave = if earlier {
            "still leave its file systems out of the backup (l, or Enter)"
        } else {
            "leave its file systems out of the backup (l)"
        };
        self.answer(
            &format!("Record this disk (r), or {leave}? "),
            "Say r or l.",
            |a| match a {
                "r" | "R" => Some(Choice::Record),
                "l" | "L" => Some(Choice::LeaveOut),
                "" if earlier => Some(Choice::LeaveOut),
                _ => None,
            },
        )
    }

    fn leave_out(&mut self, item: &Item, earlier: bool) -> Result<bool, Stop> {
        self.show(&format!("\n{}.", item.why));
        let question = if earlier {
            "Still leave it out? (No stops setup.)"
        } else {
            "Leave it out all the same? (No stops setup.)"
        };
        self.yes(question, earlier)
    }

    /// Only what was listed could be answered.
    fn disks_done(&mut self, _disks: &[Disk]) -> Result<(), Stop> {
        Ok(())
    }

    fn target(&mut self, offers: &[TargetOffer], suggest: &str) -> Result<TargetAnswer, Stop> {
        // autorewritten
        self.show("\nWhere do the backups go?");
        for (n, o) in (1..).zip(offers) {
            self.show(&format!("  {n}. {}", o.shown));
        }
        self.show(&format!(
            "  or a rest-server URL, rest:http[s]://[USER@]HOST[:PORT]/PATH (PATH this machine's own; {suggest} suggested; USER when the server wants a login, whose password is asked for next)"
        ));
        let local = |uuid: &str| TargetAnswer::Local {
            uuid: uuid.to_string(),
            holds_data_ok: false,
        };
        let target = self.answer(
            "A number, a file system UUID, or a URL: ",
            "That isn't one of them.",
            |a| match a.parse() {
                Ok(n) => numbered(offers, n).map(|o| local(&o.uuid)),
                Err(_) if a.starts_with("rest:") => Some(TargetAnswer::Rest {
                    url: a.to_string(),
                    login_password_file: None,
                }),
                Err(_) => (!a.is_empty()).then(|| local(a)),
            },
        )?;
        if let TargetAnswer::Rest { url, .. } = &target
            && crate::state::has_login(url)
            && url.split_once("://").is_some_and(|(_, r)| r.contains(':'))
        {
            // It may hold the login's password, echoed as it was typed: off
            // the screen (the line above, and the prompt's).
            self.put("\x1b[1A\x1b[2K\r");
        }
        Ok(target)
    }

    fn login_password(&mut self, shown: &str) -> Result<Pw, Stop> {
        self.show(&format!(
            "\nThe server's login, for {shown} (not the repository's password, which is asked for later):"
        ));
        self.secret("The login's password: ")
    }

    fn login_again(&mut self, shown: &str) -> Result<bool, Stop> {
        // autorewritten
        self.show(&format!(
            "\nThe server has no repository at {shown}, or it refused the login (it says no more than that)."
        ));
        self.answer(
            "Type the login's password again (p), or make a new repository there (n)? ",
            "Say p or n.",
            |a| match a {
                "p" | "P" => Some(true),
                "n" | "N" => Some(false),
                _ => None,
            },
        )
    }

    fn new_password(&mut self) -> Result<Pw, Stop> {
        // autorewritten
        self.show("\nThe repository's password: a restore asks for it, so keep it safe.");
        loop {
            let pw = self.secret("Password: ")?;
            let again = self.secret("The same again: ")?;
            if pw.as_str() == again.as_str() {
                return Ok(pw);
            }
            self.show("They differ; again.");
        }
    }

    fn password(&mut self, attempt: u32) -> Result<Pw, Stop> {
        // autorewritten
        match attempt {
            0 => self.show("\nThe repository is there: its password, to open it."),
            1 | 2 => self.show("The repository doesn't take that password."),
            _ => {
                return Err(Stop::new(
                    Exit::Failed,
                    "wrong_password",
                    "the repository took none of the passwords typed",
                ));
            }
        }
        self.secret("Password: ")
    }

    fn adopt_empty(&mut self, shown: &str) -> Result<bool, Stop> {
        self.yes(
            &format!("The repository at {shown} has no backup yet. Is it this machine's own?"),
            false,
        )
    }

    fn keyboard(&mut self, offers: &[KeyboardOffer]) -> Result<Keyboard, Stop> {
        // autorewritten
        self.show("\nThe keyboard you typed the password on (a restore offers it first):");
        for (n, o) in (1..).zip(offers) {
            self.show(&format!(
                "  {n}. {} ({})",
                keyboard_shown(&o.keyboard),
                o.from
            ));
        }
        self.show("  s. over SSH (from another computer's keyboard)");
        self.answer(
            "A number, s, or an XKB layout (de, or de(nodeadkeys)): ",
            "That isn't one of them, nor an XKB layout.",
            |a| match a.parse() {
                Ok(n) => numbered(offers, n).map(|o| o.keyboard.clone()),
                Err(_) if a == "s" || a == "S" => Some(Keyboard::Ssh),
                Err(_) => parse_xkb(a),
            },
        )
    }

    fn hint(&mut self) -> Result<Option<String>, Stop> {
        self.show(&format!("\n{}", super::HINT_WARNING));
        let a = self.line("Password hint (Enter for none): ")?;
        let hint = a.trim();
        Ok((!hint.is_empty()).then(|| hint.to_string()))
    }

    fn recovery(&mut self, has_one: bool) -> Result<bool, Stop> {
        self.show("\nA recovery key: 12 words that open the repository without the password.");
        if has_one {
            self.show("This repository has one from setup's earlier run: its words still open it. A new one is added beside it (setup can't take the earlier one away).");
            self.yes("Make another?", false)
        } else {
            self.yes("Make one?", true)
        }
    }

    fn confirm(&mut self, question: &str) -> Result<bool, Stop> {
        self.yes(question, false)
    }

    fn words(&mut self, w: &Words) -> Result<(), Stop> {
        // autorewritten
        // As a Pw, wiped whichever way this ends.
        let rows = Pw(words_rows(w));
        for round in 0..3 {
            if round > 0 {
                self.show("That isn't what was shown; they are shown again.");
            }
            self.show("\nWrite these 12 words down, in order, and keep them as safe as the password.\nThey are shown once and stored nowhere:\n");
            self.put(rows.as_str());
            self.line("\nPress Enter once they are written down.")?;
            self.put(Self::CLEAR);
            let ok = self.typed_back(w);
            // The words typed back were echoed: off the screen too, before
            // an error ends this.
            self.put(Self::CLEAR);
            if ok? {
                return Ok(());
            }
        }
        Err(Stop::new(
            Exit::Failed,
            "recovery_words",
            "the recovery words weren't typed back: no recovery key was added; run setup again",
        ))
    }

    fn excludes(&mut self, kept: &[String]) -> Result<Vec<String>, Stop> {
        // autorewritten
        self.show("\nFolders whose contents to leave out (the folder itself is kept; a restore brings it back empty).");
        let mut out = Vec::new();
        for k in kept {
            // One an earlier setup took that no backup can leave out.
            if let Err(e) = exclude_ok(k) {
                self.show(&e);
            } else if self.yes(&format!("Still leave out {k}?"), true)? {
                out.push(k.clone());
            }
        }
        loop {
            let a = self.line("A folder (Enter when done): ")?;
            let a = a.trim();
            if a.is_empty() {
                return Ok(out);
            }
            match exclude_ok(a) {
                Err(e) => self.show(&e),
                Ok(()) if out.iter().any(|x| x == a) => self.show("Already given."),
                Ok(()) => out.push(a.to_string()),
            }
        }
    }

    fn hooks(&mut self, kept: &[Hook], offers: &[Offer]) -> Result<Vec<Hook>, Stop> {
        // autorewritten
        let mut out = Vec::new();
        for k in kept {
            self.show(&format!(
                "\nconfig.json has the hook {}:\n{}",
                k.name,
                k.to_json().pretty()
            ));
            if self.yes("Keep it?", true)? {
                out.push(k.clone());
            }
        }
        for Offer { db, hook } in offers {
            let restore = match db.kind {
                Kind::PostgreSql => "psql -f",
                _ => "mysql <",
            };
            self.show(&format!(
                "\n{} ({}) is running, its data in {}: read while it writes, a restore may not start it cleanly. This hook dumps every database into {DUMP_DIR} before each backup (the dump is backed up; restore it with {restore}):\n{}",
                db.unit,
                db.kind.as_str(),
                db.path,
                hook.to_json().pretty()
            ));
            if self.yes("Add this hook?", false)? {
                out.push(hook.clone());
            }
        }
        Ok(out)
    }

    fn first_run(&mut self) -> Result<bool, Stop> {
        self.yes("\nRun the first backup now?", true)
    }
}

/// Whether a person is at one of setup's prompts now, for the signal
/// handler (async-signal-safe: atomics and `tcsetattr` only).  When one
/// is, the terminal's echo is put back if a password prompt had it off,
/// and true is returned: the handler then ends setup as the signal's
/// default would (nothing is written while a prompt waits; the work
/// folder is the namespace's own tmpfs, gone with it).
pub fn interrupted_at_prompt() -> bool {
    tty::interrupted()
}

/// Held while a person waits at a prompt outside setup (`stick repair`'s
/// YES), so that Ctrl-C ends the program there as at setup's prompts
/// (`interrupted_at_prompt`).  Nothing may be written while it is held.
pub struct AtPrompt(#[allow(dead_code, reason = "held for its Drop")] tty::Prompt);

/// A prompt waits, until the guard is dropped.
pub fn at_prompt() -> AtPrompt {
    AtPrompt(tty::Prompt::start())
}

/// Whether a prompt waits, and echo off on the terminal while a password is
/// typed: what the signal handler must know and put back.
mod tty {
    pub(super) use echo::Echo;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// A prompt waits for the person.
    static AT_PROMPT: AtomicBool = AtomicBool::new(false);

    /// While held, a prompt waits.
    pub(super) struct Prompt;

    impl Prompt {
        pub(super) fn start() -> Prompt {
            AT_PROMPT.store(true, Ordering::SeqCst);
            Prompt
        }
    }

    impl Drop for Prompt {
        fn drop(&mut self) {
            AT_PROMPT.store(false, Ordering::SeqCst);
        }
    }

    /// `interrupted_at_prompt`, in the signal handler.
    pub(super) fn interrupted() -> bool {
        let at_prompt = AT_PROMPT.load(Ordering::SeqCst);
        if at_prompt {
            echo::put_back();
        }
        at_prompt
    }

    /// Echo by Linux's termios.
    #[cfg(target_os = "linux")]
    mod echo {
        use std::cell::UnsafeCell;
        use std::fs::File;
        use std::os::fd::AsRawFd;
        use std::os::raw::c_int;
        use std::sync::atomic::{AtomicI32, Ordering};

        #[repr(C)]
        #[derive(Clone, Copy)]
        struct Termios {
            c_iflag: u32,
            c_oflag: u32,
            c_cflag: u32,
            c_lflag: u32,
            c_line: u8,
            c_cc: [u8; 32],
            c_ispeed: u32,
            c_ospeed: u32,
            /// Room to spare, should the C struct be longer.
            spare: [u8; 64],
        }

        const ZERO: Termios = Termios {
            c_iflag: 0,
            c_oflag: 0,
            c_cflag: 0,
            c_lflag: 0,
            c_line: 0,
            c_cc: [0; 32],
            c_ispeed: 0,
            c_ospeed: 0,
            spare: [0; 64],
        };
        const ECHO: u32 = 0o10;
        const TCSANOW: c_int = 0;

        // SAFETY: glibc's and musl's prototypes; Termios is laid out as
        // their struct termios (x86_64 and aarch64 alike), with spare
        // bytes after it.
        unsafe extern "C" {
            fn tcgetattr(fd: c_int, t: *mut Termios) -> c_int;
            fn tcsetattr(fd: c_int, when: c_int, t: *const Termios) -> c_int;
        }

        /// The terminal whose echo is off (-1: none), for the signal
        /// handler; its settings from before are in SAVED.
        static ECHO_FD: AtomicI32 = AtomicI32::new(-1);

        /// The settings of the terminal in `ECHO_FD`, from before echo
        /// went off.
        struct Saved(UnsafeCell<Termios>);

        // SAFETY: written only while ECHO_FD is -1 (no reader), read only
        // while it isn't.
        unsafe impl Sync for Saved {}

        static SAVED: Saved = Saved(UnsafeCell::new(ZERO));

        /// Puts echo back if an `Echo` holds it off (async-signal-safe).
        pub(super) fn put_back() {
            // autorewritten
            let fd = ECHO_FD.load(Ordering::SeqCst);
            if fd >= 0 {
                // SAFETY: SAVED holds the settings tcgetattr gave for FD,
                // written before FD was stored (and not again while it
                // is); tcsetattr is async-signal-safe.
                unsafe {
                    tcsetattr(fd, TCSANOW, SAVED.0.get());
                }
            }
        }

        /// While held, the terminal doesn't echo: it and its settings from
        /// before, put back when dropped.  None: it isn't a terminal.
        pub(crate) struct Echo(Option<(c_int, Termios)>);

        impl Echo {
            pub(crate) fn off(f: &File) -> Echo {
                // autorewritten
                let fd = f.as_raw_fd();
                let mut before = ZERO;
                // SAFETY: BEFORE is a valid, writable termios (with spare
                // room).
                if unsafe { tcgetattr(fd, &raw mut before) } != 0 {
                    return Echo(None);
                }
                // SAFETY: ECHO_FD is -1 (no Echo is held: setup is one
                // thread, one prompt at a time), so the handler doesn't
                // read SAVED while it is written.
                unsafe {
                    *SAVED.0.get() = before;
                }
                // Before echo goes off: a signal in between puts back what
                // is still set.
                ECHO_FD.store(fd, Ordering::SeqCst);
                let quiet = Termios {
                    c_lflag: before.c_lflag & !ECHO,
                    ..before
                };
                // SAFETY: QUIET is the terminal's own settings, echo off.
                unsafe {
                    tcsetattr(fd, TCSANOW, &raw const quiet);
                }
                Echo(Some((fd, before)))
            }
        }

        impl Drop for Echo {
            fn drop(&mut self) {
                if let Some((fd, before)) = &self.0 {
                    ECHO_FD.store(-1, Ordering::SeqCst);
                    // SAFETY: BEFORE is the settings tcgetattr gave for FD.
                    unsafe {
                        tcsetattr(*fd, TCSANOW, before);
                    }
                }
            }
        }
    }

    /// Echo stays on: bko-backup runs on Linux, and is only built elsewhere.
    #[cfg(not(target_os = "linux"))]
    mod echo {
        pub(crate) struct Echo;

        impl Echo {
            pub(crate) fn off(_f: &std::fs::File) -> Echo {
                Echo
            }
        }

        pub(super) fn put_back() {}
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn passwords() {
        assert!(Pw::new(String::new()).is_err());
        assert!(Pw::new("a\nb".into()).is_err());
        let p = Pw::new("correct horse".into()).unwrap();
        assert_eq!(format!("{p:?}"), "Pw(not shown)");
        assert_eq!(p.as_str(), "correct horse");
    }

    #[test]
    fn words_shown_and_typed() {
        let w = recovery::from_entropy(&[7u8; 16]);
        let rows = words_rows(&w);
        assert_eq!(rows.lines().count(), 4);
        assert!(rows.starts_with("   1. "), "{rows}");
        assert!(rows.contains("  12. "), "{rows}");
        let first = w.words()[0];
        assert!(typed_word_ok(first, first));
        assert!(typed_word_ok(&first.to_uppercase(), first));
        assert!(typed_word_ok(&format!(" {} ", &first[..4]), first) || first.len() < 4);
        assert!(!typed_word_ok("", first));
        assert!(!typed_word_ok("zzzz", first));
        for a in 0..=255u8 {
            let [x, y] = two_places([a, a.wrapping_mul(7)]);
            assert!(x < 12 && y < 12 && x != y);
        }
    }

    /// A prompt that waits is marked for the whole program: the tests that
    /// have one run one at a time.
    static PROMPTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// What ASK gives with TYPED typed at the terminal, and what it shows.
    pub(crate) fn at_terminal<T>(typed: &str, ask: impl FnOnce(&mut Terminal) -> T) -> (T, String) {
        let _one = PROMPTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let d = bko_holt::testutil::TempDir::new("bkob-terminal");
        let (keys, screen) = (d.path().join("keys"), d.path().join("screen"));
        std::fs::write(&keys, typed).unwrap();
        let mut t = Terminal {
            out: std::fs::File::create(&screen).unwrap(),
            input: std::io::BufReader::new(std::fs::File::open(&keys).unwrap()),
        };
        let r = ask(&mut t);
        (r, std::fs::read_to_string(&screen).unwrap())
    }

    #[test]
    fn enter_alone_asks_for_a_password_again() {
        type Asked = fn(&mut Terminal) -> Result<Pw, Stop>;
        let new: Asked = Terminal::new_password;
        let there: Asked = |t| t.password(0);
        let login: Asked = |t| t.login_password("rest:http://m@nas/m");
        for (what, asked, typed, again) in [
            ("new", new, "\nblue horse\n\n\nblue horse\n", 3),
            ("there", there, "\n\nblue horse\n", 2),
            ("login", login, "\nblue horse\n", 1),
        ] {
            let (r, shown) = at_terminal(typed, asked);
            assert_eq!(r.unwrap().as_str(), "blue horse", "{what}");
            let n = shown.matches("an empty password\n").count();
            assert_eq!(n, again, "{what}: {shown}");
            // The end of the input still ends setup.
            for typed in ["", "\n"] {
                let (r, _) = at_terminal(typed, asked);
                assert_eq!(r.unwrap_err().code, "no_answer", "{what}");
            }
        }
        let (r, _) = at_terminal("blue horse\n\n", new);
        assert_eq!(r.unwrap_err().code, "no_answer");
    }

    #[test]
    fn excludes_typed() {
        let (r, shown) = at_terminal(
            "/srv/Smith, John\n/srv/x\u{1b}[D\n/srv/x/\n/srv/ok\n/srv/ok\n\n",
            |t| t.excludes(&[]),
        );
        assert_eq!(r.unwrap(), ["/srv/ok"]);
        for why in [
            "\"/srv/Smith, John\" has a comma in it",
            "a control character in \"/srv/x\\u{1b}[D\"",
            "\"/srv/x/\" isn't an absolute folder in plain form",
            "Already given.",
        ] {
            assert_eq!(shown.matches(why).count(), 1, "{why}: {shown}");
        }
    }

    #[test]
    fn earlier_excludes_offered_again() {
        let kept = ["/srv/a", "/srv/b", "/srv/Smith, John"].map(String::from);
        // Enter alone keeps each, but one no backup can leave out.
        let (r, shown) = at_terminal("\n\n\n", |t| t.excludes(&kept));
        assert_eq!(r.unwrap(), ["/srv/a", "/srv/b"], "{shown}");
        for line in [
            "Still leave out /srv/a? [Y/n]",
            "Still leave out /srv/b? [Y/n]",
            "\"/srv/Smith, John\" has a comma in it",
        ] {
            assert!(shown.contains(line), "{line}: {shown}");
        }
        // One dropped, another given.
        let (r, _) = at_terminal("n\n\n/srv/b\n/srv/c\n\n", |t| t.excludes(&kept));
        assert_eq!(r.unwrap(), ["/srv/b", "/srv/c"]);
        // An answers file states its own list.
        let mut f = file_answers(r#", "excludes": ["/srv/c"]"#);
        assert_eq!(f.excludes(&kept).unwrap(), ["/srv/c"]);
        assert!(file_answers("").excludes(&kept).unwrap().is_empty());
    }

    /// What config.json leaves out is offered again, as its excludes are:
    /// Enter alone keeps it; it never does for what is new.
    #[test]
    fn earlier_left_out_offered_again() {
        let item = Item {
            id: crate::config::LeftOutId::Uuid("u-1".into()),
            path: None,
            why: "vda4 isn't in the backup".into(),
        };
        let (r, shown) = at_terminal("\n", |t| t.leave_out(&item, true));
        assert!(r.unwrap());
        assert_eq!(
            shown,
            "\nvda4 isn't in the backup.\nStill leave it out? (No stops setup.) [Y/n] "
        );
        let (r, shown) = at_terminal("\n", |t| t.leave_out(&item, false));
        assert!(!r.unwrap());
        assert!(
            shown.ends_with("\nLeave it out all the same? (No stops setup.) [y/N] "),
            "{shown}"
        );
        let facts = super::super::disks::tests::facts();
        let d = &super::super::disks::survey(&facts, &[], None)[1];
        let (r, shown) = at_terminal("\n", |t| t.disk(d, true));
        assert_eq!(r.unwrap(), Choice::LeaveOut);
        assert!(
            shown.ends_with("or still leave its file systems out of the backup (l, or Enter)? "),
            "{shown}"
        );
        let (r, _) = at_terminal("r\n", |t| t.disk(d, true));
        assert_eq!(r.unwrap(), Choice::Record);
        let (r, shown) = at_terminal("\nl\n", |t| t.disk(d, false));
        assert_eq!(r.unwrap(), Choice::LeaveOut);
        assert_eq!(shown.matches("Say r or l.").count(), 1, "{shown}");
    }

    #[test]
    fn prompts_marked() {
        let _one = PROMPTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Only while a prompt waits does a signal end setup at once.
        assert!(!interrupted_at_prompt());
        {
            let _at = tty::Prompt::start();
            assert!(interrupted_at_prompt());
        }
        assert!(!interrupted_at_prompt());
    }

    #[test]
    fn xkb_typed() {
        let k = |l: &str, v: &str| Keyboard::Xkb {
            layout: l.into(),
            variant: v.into(),
        };
        assert_eq!(parse_xkb("de"), Some(k("de", "")));
        assert_eq!(parse_xkb("de(nodeadkeys)"), Some(k("de", "nodeadkeys")));
        assert_eq!(parse_xkb("de nodeadkeys"), Some(k("de", "nodeadkeys")));
        assert_eq!(parse_xkb("De"), None);
        assert_eq!(parse_xkb("de(x"), None);
        assert_eq!(parse_xkb(""), None);
    }

    fn file_answers(extra: &str) -> FromFile {
        let a = Answers::parse(&format!(
            r#"{{"format": "bko-backup-answers", "schema": 1, "keyboard": "ssh", "recovery_key": false,
                "target": {{"kind": "local", "uuid": "u-sdc1"}}, "password_file": "/nonexistent/pw"{extra}}}"#
        ))
        .unwrap();
        FromFile::new(a)
    }

    #[test]
    fn disks_from_a_file() {
        let facts = super::super::disks::tests::facts();
        let needed = vec![("vda".to_string(), "/".to_string())];
        let disks = super::super::disks::survey(&facts, &needed, Some("u-sdc1"));
        let ask_disks = |f: &mut FromFile| -> Result<Vec<Choice>, Stop> {
            let mut out = Vec::new();
            for d in disks.iter().filter(|d| d.role == Role::Ask) {
                out.push(f.disk(d, false)?);
            }
            f.disks_done(&disks)?;
            Ok(out)
        };
        let mut f = file_answers(r#", "disks": {"record": ["SB", "vde"], "leave_out": ["tank"]}"#);
        assert_eq!(
            ask_disks(&mut f).unwrap(),
            [Choice::Record, Choice::LeaveOut, Choice::Record]
        );
        let mut f = file_answers(
            r#", "disks": {"record": ["vde"], "leave_out": ["/srv", "u-vdb2", "tank"]}"#,
        );
        assert_eq!(
            ask_disks(&mut f).unwrap(),
            [Choice::LeaveOut, Choice::LeaveOut, Choice::Record]
        );
        // /data not named: neither recorded nor left out.
        let mut f =
            file_answers(r#", "disks": {"record": ["vde"], "leave_out": ["/srv", "tank"]}"#);
        let e = ask_disks(&mut f).unwrap_err();
        assert!(e.text.contains("fstab's /data"), "{e:?}");
        // An entry that names nothing, and one on a needed disk.
        let mut f = file_answers(
            r#", "disks": {"record": ["SB", "vde", "nvme9n1"], "leave_out": ["tank"]}"#,
        );
        assert!(
            ask_disks(&mut f)
                .unwrap_err()
                .text
                .contains("names no internal disk")
        );
        let mut f = file_answers(
            r#", "disks": {"record": ["SB", "vde", "SA"], "leave_out": ["tank", "/boot/efi"]}"#,
        );
        let e = ask_disks(&mut f).unwrap_err();
        assert!(e.text.contains("which the system needs"), "{e:?}");
        // The password file missing: bad answers, named.
        let e = f.new_password().unwrap_err();
        assert_eq!(e.exit, Exit::Usage);
        assert!(e.text.contains("/nonexistent/pw"));
    }

    /// QA 22: `leave_out` names what is on a recorded disk and in no
    /// backup too, and still nothing else.
    #[test]
    fn leave_out_from_a_file() {
        use crate::config::LeftOutId;
        let facts = super::super::disks::tests::facts();
        let needed = vec![("vda".to_string(), "/".to_string())];
        let disks = super::super::disks::survey(&facts, &needed, Some("u-sdc1"));
        let item = |id| Item {
            id,
            path: None,
            why: "vda4 isn't in the backup".into(),
        };
        let mut f = file_answers(
            r#", "disks": {"record": ["SB", "vdd", "vde"], "leave_out": ["01d8", "BC01-04", "tank/old", "nosuch"]}"#,
        );
        for id in [
            LeftOutId::Uuid("01D8".into()),
            LeftOutId::Partuuid("bc01-04".into()),
            LeftOutId::Dataset("tank/old".into()),
        ] {
            assert!(f.leave_out(&item(id.clone()), false).unwrap(), "{id:?}");
        }
        for id in [
            LeftOutId::Uuid("01D9".into()),
            LeftOutId::Dataset("Tank/old".into()),
        ] {
            assert!(!f.leave_out(&item(id.clone()), true).unwrap(), "{id:?}");
        }
        for d in disks.iter().filter(|d| d.role == Role::Ask) {
            f.disk(d, false).unwrap();
        }
        let e = f.disks_done(&disks).unwrap_err();
        assert_eq!(e.exit, Exit::Usage);
        assert!(
            e.text
                .starts_with("disks.leave_out \"nosuch\" names no file system"),
            "{e:?}"
        );
    }

    /// A `disks.record` answer that two disks go by (a serial both have) is
    /// refused, naming them: it recorded each one asked about.
    #[test]
    fn a_serial_of_two_disks_from_a_file() {
        let needed = vec![("vda".to_string(), "/".to_string())];
        for (twin, rest) in [("vdd", r#""vde""#), ("vda", r#""vdd", "vde""#)] {
            let mut facts = super::super::disks::tests::facts();
            facts.disks.get_mut(twin).unwrap().serial = Some("SB".into());
            let disks = super::super::disks::survey(&facts, &needed, Some("u-sdc1"));
            let answered = |record: &str| -> Result<(), Stop> {
                let mut f = file_answers(&format!(r#", "disks": {{"record": [{record}]}}"#));
                for d in disks.iter().filter(|d| d.role == Role::Ask) {
                    f.disk(d, false)?;
                }
                f.disks_done(&disks)
            };
            for both in ["SB", "/dev/disk/by-id/ata-M_SB"] {
                let e = answered(&format!(r#"{rest}, "{both}""#)).unwrap_err();
                assert_eq!((e.exit, e.code), (Exit::Usage, "bad_answers"), "{both}");
                for d in ["vdb", twin] {
                    let shown = format!("{d} (M, 1 GiB, serial SB)");
                    assert!(e.text.contains(&shown), "{}", e.text);
                }
            }
            answered(r#""vdb", "vdd", "vde""#).unwrap();
        }
    }

    #[test]
    fn password_files_only_their_owner_may_read() {
        use std::os::unix::fs::PermissionsExt;
        let d = bko_holt::testutil::TempDir::new("bkob-first-line");
        let p = d.path().join("login");
        std::fs::write(&p, "hush hush\nmore\n").unwrap();
        let mode = |m: u32| {
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(m)).unwrap();
            first_line("target.login_password_file", &p)
        };
        for m in [0o600, 0o400] {
            assert_eq!(mode(m).unwrap().as_str(), "hush hush", "{m:o}");
        }
        for m in [0o644, 0o640, 0o604, 0o620] {
            let e = mode(m).unwrap_err();
            assert_eq!((e.exit, e.code), (Exit::Usage, "bad_answers"), "{e:?}");
            assert!(
                e.text.contains(&format!("mode {m:o}"))
                    && e.text.starts_with("target.login_password_file ")
                    && !e.text.contains("hush"),
                "{e:?}"
            );
        }
    }
}
