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

    /// As `secret`, but Enter alone is an answer: None.
    fn secret_or_enter(&mut self, prompt: &str) -> Result<Option<Pw>, Stop> {
        loop {
            self.put(prompt);
            let typed = {
                let _quiet = tty::Echo::off(&self.out);
                self.typed()
            };
            self.put("\n");
            let typed = typed?;
            if typed.is_empty() {
                return Ok(None);
            }
            match Pw::new(typed) {
                Ok(pw) => return Ok(Some(pw)),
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
            let enter = self.line("\nPress Enter once they are written down.");
            // Off the screen before an error ends this.
            self.put(Self::CLEAR);
            enter?;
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

/// A password typed at the terminal after PROMPT, without echo; None: Enter
/// alone.  For `stick update`.
///
/// # Errors
///
/// There is no terminal, or its input ended.
pub(crate) fn password_or_enter(prompt: &str) -> Result<Option<Pw>, String> {
    let mut terminal = Terminal::open().map_err(|_| "there is no terminal".to_string())?;
    // Typed before the question shows, it isn't its answer.
    drop_typed(&terminal.out);
    terminal
        .secret_or_enter(prompt)
        .map_err(|_| "the terminal gave no answer".into())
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

/// Throws away what was typed at the terminal F and not read yet: it answers no
/// question that wasn't shown.  False: it couldn't.
pub fn drop_typed(f: &impl std::os::fd::AsRawFd) -> bool {
    tty::drop_typed(f.as_raw_fd())
}

/// Whether a prompt waits, and echo off on the terminal while a password is
/// typed: what the signal handler must know and put back.
mod tty {
    pub(super) use echo::{Echo, drop_typed};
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
        const TCIFLUSH: c_int = 0;

        // SAFETY: glibc's and musl's prototypes; Termios is laid out as
        // their struct termios (x86_64 and aarch64 alike), with spare
        // bytes after it.
        unsafe extern "C" {
            fn tcgetattr(fd: c_int, t: *mut Termios) -> c_int;
            fn tcsetattr(fd: c_int, when: c_int, t: *const Termios) -> c_int;
            fn tcflush(fd: c_int, what: c_int) -> c_int;
        }

        pub(crate) fn drop_typed(fd: c_int) -> bool {
            // SAFETY: tcflush takes no pointer.
            unsafe { tcflush(fd, TCIFLUSH) == 0 }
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

        pub(crate) fn drop_typed(_fd: i32) -> bool {
            false
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::disks::{survey, tests::facts};
    use super::*;
    use crate::config::{LeftOutId, OnFail, exclude_ok};
    use crate::hook::db::{Db, Kind};
    use bko_holt::testutil::TempDir;
    use std::fmt::Debug;
    use std::fs::{self, File, Permissions};
    use std::io::BufReader;
    use std::os::unix::fs::{PermissionsExt, chown, symlink};
    use std::sync::{Mutex, MutexGuard, PoisonError};

    /// Clears the screen, scroll-back included.
    const CLEARED: &str = "\x1b[H\x1b[2J\x1b[3J";

    /// A prompt that waits is marked for the whole program: the tests that
    /// have one run one at a time.
    static PROMPTS: Mutex<()> = Mutex::new(());

    /// (None is marked when the program starts, nor after any test.)
    fn one_at_a_time() -> MutexGuard<'static, ()> {
        let one = PROMPTS.lock().unwrap_or_else(PoisonError::into_inner);
        assert!(!interrupted_at_prompt(), "a prompt marked already");
        one
    }

    /// What ASK gives with TYPED typed at the terminal, and what it shows.
    pub(crate) fn at_terminal<T>(typed: &str, ask: impl FnOnce(&mut Terminal) -> T) -> (T, String) {
        // autorewritten
        let _one = one_at_a_time();
        let d = TempDir::new("bkob-terminal");
        let (keys, screen) = (d.path().join("keys"), d.path().join("screen"));
        fs::write(&keys, typed).unwrap();
        let mut t = Terminal {
            out: File::create(&screen).unwrap(),
            input: BufReader::new(File::open(&keys).unwrap()),
        };
        let r = ask(&mut t);
        assert!(!interrupted_at_prompt(), "a prompt still marked");
        (r, fs::read_to_string(&screen).unwrap())
    }

    /// For `stick update`: Enter alone is an answer, and no answer is none.
    #[test]
    fn a_password_or_enter() {
        let ask = |typed| at_terminal(typed, |t| t.secret_or_enter("Password: "));
        let (pw, screen) = ask("blue horse\n");
        assert_eq!(pw.unwrap().unwrap().as_str(), "blue horse");
        assert_eq!(screen, "Password: \n");
        assert!(ask("\n").0.unwrap().is_none());
        assert_eq!(ask("").0.err(), Some(no_answer()));
    }

    /// ASK shows INTRO and PROMPT; each line typed of a row of TABLE is then
    /// taken as the row's value, or (None) refused with SORRY and PROMPT
    /// shown again, until the input ends.
    fn asks<T: Debug + PartialEq>(
        ask: impl Fn(&mut Terminal) -> Result<T, Stop>,
        [intro, prompt]: [&str; 2],
        sorry: &str,
        table: &[(Option<T>, &[&str])],
    ) {
        // autorewritten
        for (want, lines) in table {
            for typed in *lines {
                let (r, shown) = at_terminal(&format!("{typed}\n"), &ask);
                let screen = match want {
                    Some(_) => format!("{intro}{prompt}"),
                    None => format!("{intro}{prompt}{sorry}\n{prompt}"),
                };
                assert_eq!(shown, screen, "{typed:?}");
                assert_eq!(r.as_ref().ok(), want.as_ref(), "{typed:?}");
                assert!(r.is_ok() || r == Err(no_answer()), "{typed:?}: {r:?}");
            }
        }
    }

    /// `asks`, for a yes-or-no QUESTION after INTRO.
    fn asks_yes(
        ask: impl Fn(&mut Terminal) -> Result<bool, Stop>,
        [intro, question]: [&str; 2],
        default: bool,
    ) {
        // autorewritten
        let prompt = format!("{question} [{}] ", if default { "Y/n" } else { "y/N" });
        let table: [(_, &[&str]); 4] = [
            (Some(default), &["", " "]),
            (Some(true), &["y", " YES "]),
            (Some(false), &["n", "No"]),
            (None, &["ja"]),
        ];
        asks(ask, [intro, &prompt], "Say y or n.", &table);
    }

    fn plain(pw: Result<Pw, Stop>) -> Result<String, Stop> {
        pw.map(|p| p.as_str().to_string())
    }

    fn failed(code: &'static str, text: &str) -> Stop {
        Stop::new(Exit::Failed, code, text)
    }

    fn bad(text: &str) -> Stop {
        Stop::new(Exit::Usage, "bad_answers", text)
    }

    fn xkb(layout: &str, variant: &str) -> Keyboard {
        Keyboard::Xkb {
            layout: layout.into(),
            variant: variant.into(),
        }
    }

    fn hook(name: &str) -> Hook {
        Hook {
            name: name.into(),
            pre: Some(vec!["true".into()]),
            post: None,
            covers: Vec::new(),
            timeout_s: 60,
            on_fail: OnFail::Fail,
        }
    }

    fn offer(kind: Kind) -> Offer {
        Offer {
            db: Db::new(kind, "db.service", "/var/lib/db"),
            hook: hook(kind.as_str()),
        }
    }

    fn item(id: LeftOutId) -> Item {
        Item {
            id,
            path: None,
            why: "vda4 isn't in the backup".into(),
        }
    }

    /// vda (needed), vdb (/srv, fstab's /data), sdc (a USB
    /// drive), vdd (the pool tank), vde (/scratch).
    fn disks() -> Vec<Disk> {
        survey(&facts(), &[("vda".into(), "/".into())], None)
    }

    fn vdb() -> Disk {
        let mut disks = disks().into_iter();
        disks.find(|d| d.name == "vdb").unwrap()
    }

    /// An answers file with the keys it must have.
    fn file_answers() -> FromFile {
        let a = Answers::parse(
            r#"{"format": "bko-backup-answers", "schema": 1, "keyboard": "ssh", "recovery_key": false,
                "target": {"kind": "local", "uuid": "u-sdc1"}, "password_file": "/nonexistent/pw"}"#,
        )
        .unwrap();
        FromFile::new(a)
    }

    /// The entries of RECORD and of `LEAVE_OUT`, between spaces.
    fn disk_answers(record: &str, leave_out: &str) -> FromFile {
        let entries = |s: &str| s.split_whitespace().map(String::from).collect();
        let mut a = file_answers().a;
        a.record = entries(record);
        a.leave_out = entries(leave_out);
        FromFile::new(a)
    }

    /// Twelve times "action" (whose checksum happens to be right): what is
    /// typed back is right at any two places.
    fn action() -> Words {
        recovery::from_entropy(&0x0280_500a_0140_2805_00a0_1402_8050_0a01_u128.to_be_bytes())
    }

    #[test]
    fn passwords() {
        // autorewritten
        for s in ["correct horse", " a ", "  ", "gr\u{fc}n"] {
            let p = Pw::new(s.into()).unwrap();
            assert_eq!(p.as_str(), s);
            assert_eq!(format!("{p:?}"), "Pw(not shown)");
        }
        assert_eq!(Pw::new(String::new()).unwrap_err(), "an empty password");
        for s in ["a\nb", "a\r", "\0"] {
            let e = Pw::new(s.into()).unwrap_err();
            assert_eq!(e, "a password with a line break in it", "{s:?}");
        }
    }

    // The words and the keyboard's names.

    #[test]
    fn words_in_rows() {
        assert_eq!(
            words_rows(&recovery::from_entropy(&[7; 16])),
            "   1. alpha        2. deal         3. scrub\n   \
                4. asthma       5. idea         6. logic\n   \
                7. bright       8. thought      9. alpha\n  \
               10. deal        11. scrub       12. autumn\n"
        );
    }

    #[test]
    fn words_typed_back() {
        for typed in ["absorb", " ABSORB\t", "abso", "absor"] {
            assert!(typed_word_ok(typed, "absorb"), "{typed:?}");
        }
        for typed in ["", " ", "abs", "absorbs", "sorb", "abst"] {
            assert!(!typed_word_ok(typed, "absorb"), "{typed:?}");
        }
        assert!(typed_word_ok("add", "add") && !typed_word_ok("ad", "add"));
    }

    /// Any two places, each pair from some seed.
    #[test]
    fn places_differ() {
        // autorewritten
        for (seed, places) in [
            ([0, 0], [0, 1]),
            ([5, 4], [5, 4]),
            ([5, 5], [5, 6]),
            ([11, 10], [11, 10]),
            ([12, 11], [0, 1]),
            ([255, 255], [3, 2]),
        ] {
            assert_eq!(two_places(seed), places, "{seed:?}");
        }
        let mut pairs = std::collections::BTreeSet::new();
        for a in 0..=255 {
            for b in 0..=255 {
                let [x, y] = two_places([a, b]);
                assert!(x < 12 && y < 12 && x != y, "{a} {b}: {x} {y}");
                pairs.insert((x, y));
            }
        }
        assert_eq!(pairs.len(), 12 * 11);
    }

    #[test]
    fn xkb_typed() {
        // autorewritten
        let longest = "a".repeat(32);
        for (typed, layout, variant) in [
            ("de", "de", ""),
            (" de(nodeadkeys)", "de", "nodeadkeys"),
            ("de ( nodeadkeys )", "de", "nodeadkeys"),
            ("de  nodeadkeys ", "de", "nodeadkeys"),
            ("de()", "de", ""),
            ("latin9(a_z-09)", "latin9", "a_z-09"),
            (&longest, &longest, ""),
        ] {
            assert_eq!(parse_xkb(typed), Some(xkb(layout, variant)), "{typed:?}");
        }
        let too_long = "a".repeat(33);
        let too_long = [&*too_long, &format!("de({too_long})")];
        let shape = ["", " ", "(x)", " de", "de(x", "de(x)y", "de(x) ", "de x y"];
        let letters = ["De", "de(X)", "d\u{e9}", "de,us"];
        for typed in [&too_long[..], &shape, &letters].concat() {
            assert_eq!(parse_xkb(typed), None, "{typed:?}");
        }
    }

    // The person at the terminal.

    #[test]
    fn the_controlling_terminal() {
        let tty = File::options().read(true).write(true).open("/dev/tty");
        let want = tty.map(drop).map_err(|e| {
            let text = format!("setup needs a terminal (/dev/tty: {e}), or --answers FILE");
            Stop::new(Exit::Usage, "no_terminal", text)
        });
        assert_eq!(Terminal::open().map(drop), want);
    }

    #[test]
    fn plain_questions() {
        // autorewritten
        asks_yes(|t| t.confirm("Sure?"), ["", "Sure?"], false);
        let first_run = "\nRun the first backup now?";
        asks_yes(Terminal::first_run, ["", first_run], true);
        let adopt = "The repository at /mnt/r has no backup yet. Is it this machine's own?";
        asks_yes(|t| t.adopt_empty("/mnt/r"), ["", adopt], false);
        let key = "\nA recovery key: 12 words that open the repository without the password.\n";
        asks_yes(|t| t.recovery(false), [key, "Make one?"], true);
        let has_one = format!(
            "{key}This repository has one from setup's earlier run: its words still open it. A new one is added beside it (setup can't take the earlier one away).\n"
        );
        asks_yes(|t| t.recovery(true), [&has_one, "Make another?"], false);
        let refused = "\nThe server has no repository at rest:http://m@nas/m, or it refused the login (it says no more than that).\n";
        let prompt = "Type the login's password again (p), or make a new repository there (n)? ";
        asks(
            |t| t.login_again("rest:http://m@nas/m"),
            [refused, prompt],
            "Say p or n.",
            &[
                (Some(true), &["p", " P "]),
                (Some(false), &["n", "N"]),
                (None, &["", "y"]),
            ],
        );
    }

    /// What asks nothing at the terminal, and the end of the input.
    #[test]
    fn no_questions() {
        // autorewritten
        let ((), shown) = at_terminal("", |t| {
            assert!(t.interactive());
            t.show("Said.");
            assert_eq!((t.bundle(), t.words_file()), (None, None));
            t.words_unused();
            t.disks_done(&disks()).unwrap();
            let stop = t.confirm("Sure?").unwrap_err();
            let text = "setup stopped: the terminal gave no answer";
            assert_eq!(stop, failed("no_answer", text));
        });
        assert_eq!(shown, "Said.\nSure? [y/N] ");
    }

    /// A line that isn't UTF-8 ends setup too: it isn't taken for Enter.
    #[test]
    fn what_isn_t_utf_8_is_no_answer() {
        // autorewritten
        type Asked = fn(&mut Terminal) -> Result<(), Stop>;
        let d = TempDir::new("bkob-bytes");
        let keys = d.path().join("keys");
        fs::write(&keys, b"\xff\n\n\n").unwrap();
        let questions: [Asked; 4] = [
            |t| t.first_run().map(drop),
            |t| t.hint().map(drop),
            |t| t.excludes(&[]).map(drop),
            |t| t.password(0).map(drop),
        ];
        for ask in questions {
            let (r, _) = at_terminal("", |t| {
                t.input = BufReader::new(File::open(&keys).unwrap());
                ask(t)
            });
            assert_eq!(r, Err(no_answer()));
        }
    }

    /// What config.json leaves out is offered again: Enter alone keeps it;
    /// it never does for what is new.
    #[test]
    fn disks_and_items() {
        // autorewritten
        let vdb = vdb();
        let intro = "\nDisk vdb (M, 1 GiB, serial SB), an internal disk the system doesn't need:\n  /srv (xfs /dev/vdb1)\n  fstab's /data (ext4 UUID=u-vdb2)\n";
        let new = "Record this disk (r), or leave its file systems out of the backup (l)? ";
        let old = "Record this disk (r), or still leave its file systems out of the backup (l, or Enter)? ";
        for (earlier, prompt, enter) in [(false, new, None), (true, old, Some(Choice::LeaveOut))] {
            let ask = |t: &mut Terminal| t.disk(&vdb, earlier);
            let table: [(_, &[&str]); 4] = [
                (enter, &[""]),
                (Some(Choice::Record), &["r", " R "]),
                (Some(Choice::LeaveOut), &["l", "L"]),
                (None, &["x"]),
            ];
            asks(ask, [intro, prompt], "Say r or l.", &table);
        }
        let item = item(LeftOutId::Uuid("u-1".into()));
        for (earlier, ask) in [
            (true, "Still leave it out? (No stops setup.)"),
            (false, "Leave it out all the same? (No stops setup.)"),
        ] {
            let intro = "\nvda4 isn't in the backup.\n";
            asks_yes(|t| t.leave_out(&item, earlier), [intro, ask], earlier);
        }
    }

    #[test]
    fn targets_typed() {
        // autorewritten
        let offers = ["a", "b"].map(|x| TargetOffer {
            shown: format!("disk {x}"),
            uuid: format!("u-{x}"),
        });
        let intro = "\nWhere do the backups go?\n  1. disk a\n  2. disk b\n  or a rest-server URL, rest:http[s]://[USER@]HOST[:PORT]/PATH (PATH this machine's own; /id-1 suggested; USER when the server wants a login, whose password is asked for next)\n";
        let prompt = "A number, a file system UUID, or a URL: ";
        let local = |uuid: &str| {
            Some(TargetAnswer::Local {
                uuid: uuid.into(),
                holds_data_ok: false,
            })
        };
        let rest = |url: &str| TargetAnswer::Rest {
            url: url.into(),
            login_password_file: None,
        };
        let port = "rest:http://nas:8000/m";
        let login = "rest:http://m@nas/m";
        let no_scheme = "rest:m@nas:80/m";
        asks(
            |t| t.target(&offers, "/id-1"),
            [intro, prompt],
            "That isn't one of them.",
            &[
                (local("u-a"), &["1"]),
                (local("u-b"), &[" 2 "]),
                (local("0A1B-2C3D"), &["0A1B-2C3D"]),
                (Some(rest(port)), &[port]),
                (Some(rest(login)), &[login]),
                (Some(rest(no_scheme)), &[no_scheme]),
                (None, &["", "0", "3"]),
            ],
        );
        // A password typed in the URL is taken off the screen.
        let url = "rest:http://m:hush@nas/m";
        let (r, shown) = at_terminal(&format!("{url}\n"), |t| t.target(&offers, "/id-1"));
        assert_eq!(r, Ok(rest(url)));
        assert_eq!(shown, format!("{intro}{prompt}\x1b[1A\x1b[2K\r"));
    }

    #[test]
    fn keyboards_typed() {
        // autorewritten
        let offers = [("de", "nodeadkeys"), ("us", "")].map(|(l, v)| KeyboardOffer {
            keyboard: xkb(l, v),
            from: format!("{l}'s place"),
        });
        asks(
            |t| t.keyboard(&offers),
            [
                "\nThe keyboard you typed the password on (a restore offers it first):\n  1. de (nodeadkeys) (de's place)\n  2. us (us's place)\n  s. over SSH (from another computer's keyboard)\n",
                "A number, s, or an XKB layout (de, or de(nodeadkeys)): ",
            ],
            "That isn't one of them, nor an XKB layout.",
            &[
                (Some(xkb("de", "nodeadkeys")), &["1"]),
                (Some(xkb("us", "")), &["2"]),
                (Some(Keyboard::Ssh), &["s", " S "]),
                (Some(xkb("fr", "oss")), &[" fr(oss) "]),
                (None, &["", "0", "3", "FR"]),
            ],
        );
    }

    #[test]
    fn hints_typed() {
        // autorewritten
        for (typed, want) in [
            ("\n", None),
            ("  \n", None),
            (" my dog \r\n", Some("my dog")),
        ] {
            let (r, shown) = at_terminal(typed, Terminal::hint);
            assert_eq!(r, Ok(want.map(String::from)));
            let warning = super::super::HINT_WARNING;
            let screen = format!("\n{warning}\nPassword hint (Enter for none): ");
            assert_eq!(shown, screen);
        }
    }

    /// Enter alone asks again, spaces are kept, two that differ are both
    /// asked for again; the end of the input ends setup.
    #[test]
    fn passwords_typed() {
        // autorewritten
        type Asked = fn(&mut Terminal) -> Result<Pw, Stop>;
        let new: Asked = Terminal::new_password;
        let [first, second, third]: [Asked; 3] =
            [|t| t.password(0), |t| t.password(1), |t| t.password(2)];
        let login: Asked = |t| t.login_password("rest:http://m@nas/m");
        let safe = "\nThe repository's password: a restore asks for it, so keep it safe.\n";
        let there = "\nThe repository is there: its password, to open it.\n";
        let wrong = "The repository doesn't take that password.\n";
        let server = "\nThe server's login, for rest:http://m@nas/m (not the repository's password, which is asked for later):\n";
        let (pw, same) = ("Password: \n", "The same again: \n");
        let its = "The login's password: \n";
        let (empty, differ) = ("an empty password\n", "They differ; again.\n");
        let spaced = "\n a b \n\n a b \n";
        for (asked, typed, want, screen) in [
            (
                new,
                spaced,
                Some(" a b "),
                &[safe, pw, empty, pw, same, empty, same][..],
            ),
            (
                new,
                "a\nb\nc\nc\n",
                Some("c"),
                &[safe, pw, same, differ, pw, same],
            ),
            (new, "a\n\n", None, &[safe, pw, same, empty, same]),
            (first, "a\r\n", Some("a"), &[there, pw]),
            (first, "\n", None, &[there, pw, empty, pw]),
            (second, "a\n", Some("a"), &[wrong, pw]),
            (third, "a", Some("a"), &[wrong, pw]),
            (login, "a\n", Some("a"), &[server, its]),
        ] {
            let (r, on_screen) = at_terminal(typed, asked);
            let want = want.map(String::from).ok_or_else(no_answer);
            assert_eq!(plain(r), want, "{typed:?}");
            assert_eq!(on_screen, screen.concat(), "{typed:?}");
        }
        for attempt in [3, 4] {
            let (r, on_screen) = at_terminal("a\n", |t| t.password(attempt));
            let text = "the repository took none of the passwords typed";
            assert_eq!(plain(r), Err(failed("wrong_password", text)));
            assert_eq!(on_screen, "");
        }
    }

    /// The words are shown until two are typed back right, three times at
    /// most, and leave the screen however it ends.
    #[test]
    fn words_shown_and_typed_back() {
        // autorewritten
        let w = action();
        let write_down = format!(
            "\nWrite these 12 words down, in order, and keep them as safe as the password.\nThey are shown once and stored nowhere:\n\n{}\nPress Enter once they are written down.",
            words_rows(&w)
        );
        let again = "That isn't what was shown; they are shown again.\n";
        let asked = format!("{write_down}{CLEARED}Word N: Word N: {CLEARED}");
        let thrice = [&*asked; 3].join(again);
        let none_asked = format!("{write_down}{CLEARED}");
        let one_asked = format!("{write_down}{CLEARED}Word N: {CLEARED}");
        let never = failed(
            "recovery_words",
            "the recovery words weren't typed back: no recovery key was added; run setup again",
        );
        for (typed, want, screen) in [
            ("\naction\nACTI\n", Ok(()), asked.clone()),
            (
                "\nzoo\naction\n\naction\nzoo\n\naction\naction\n",
                Ok(()),
                thrice.clone(),
            ),
            (
                "\nzoo\nzoo\n\nzoo\naction\n\naction\nzoo\n\naction\naction\n",
                Err(never),
                thrice.clone(),
            ),
            ("", Err(no_answer()), none_asked),
            ("\n", Err(no_answer()), one_asked),
            ("\naction\n", Err(no_answer()), asked.clone()),
        ] {
            let (r, shown) = at_terminal(typed, |t| t.words(&w));
            assert_eq!(r, want, "{typed:?}");
            let numbers = places_asked(&shown);
            let shown = numbers.iter().fold(shown, |s, n| {
                s.replacen(&format!("Word {n}: "), "Word N: ", 1)
            });
            assert_eq!(shown, screen, "{typed:?}");
        }
    }

    /// The numbers of the words SHOWN asks for.
    fn places_asked(shown: &str) -> Vec<usize> {
        shown
            .split("Word ")
            .skip(1)
            .map(|s| s.split(':').next().unwrap().parse().unwrap())
            .collect()
    }

    /// The word asked for is the one of that number, any of the 12.
    #[test]
    fn words_asked_for_by_number() {
        // autorewritten
        // Eleven times "abandon", then "about".
        let w = recovery::from_entropy(&[0; 16]);
        let mut asked = [false; 13];
        // A number not among 200 pairs: once in 10^15 runs.
        for _ in 0..200 {
            let (r, shown) = at_terminal("\nabandon\nabandon\n", |t| t.words(&w));
            let places = places_asked(&shown);
            assert_eq!(places.len(), 2);
            assert_eq!(r.is_ok(), !places.contains(&12), "{places:?}");
            for p in places {
                asked[p] = true;
            }
        }
        assert!(!asked[0] && asked[1..].iter().all(|a| *a), "{asked:?}");
    }

    #[test]
    fn excludes_typed() {
        // autorewritten
        let title = "\nFolders whose contents to leave out (the folder itself is kept; a restore brings it back empty).\n";
        let more = "A folder (Enter when done): ";
        let (r, shown) = at_terminal(
            "/srv/Smith, John\n/srv/x\u{1b}[D\n/srv/x/\n /srv/ok \n/srv/ok\n\n",
            |t| t.excludes(&[]),
        );
        assert_eq!(r.unwrap(), ["/srv/ok"]);
        let refused = ["/srv/Smith, John", "/srv/x\u{1b}[D", "/srv/x/"]
            .map(|e| exclude_ok(e).unwrap_err() + "\n" + more)
            .concat();
        assert_eq!(
            shown,
            format!("{title}{more}{refused}{more}Already given.\n{more}")
        );

        // The earlier ones: Enter alone keeps each, but one no backup can
        // leave out.
        let kept = ["/srv/a", "/srv/Smith, John", "/srv/b"].map(String::from);
        let comma = exclude_ok(&kept[1]).unwrap_err();
        let screen = format!(
            "{title}Still leave out /srv/a? [Y/n] {comma}\nStill leave out /srv/b? [Y/n] {more}"
        );
        let (r, shown) = at_terminal("\n\n\n", |t| t.excludes(&kept));
        assert_eq!(r.unwrap(), ["/srv/a", "/srv/b"]);
        assert_eq!(shown, screen);
        let (r, shown) = at_terminal("n\n\n/srv/c\n/srv/b\n\n", |t| t.excludes(&kept));
        assert_eq!(r.unwrap(), ["/srv/b", "/srv/c"]);
        assert_eq!(shown.matches("Already given.\n").count(), 1, "{shown}");
        let (r, _) = at_terminal("\n\n/srv/c\n", |t| t.excludes(&kept));
        assert_eq!(r, Err(no_answer()));
    }

    #[test]
    fn hooks_typed() {
        // autorewritten
        let kept = [hook("mine")];
        let kinds = [Kind::PostgreSql, Kind::MySql, Kind::MariaDb];
        let offers = kinds.map(offer);
        let kept_shown = format!(
            "\nconfig.json has the hook mine:\n{}\nKeep it? [Y/n] ",
            kept[0].to_json().pretty()
        );
        let [psql, mysql, maria] = [
            ("PostgreSQL", "psql -f"),
            ("MySQL", "mysql <"),
            ("MariaDB", "mysql <"),
        ]
        .map(|(kind, restore)| {
            format!(
                "\ndb.service ({kind}) is running, its data in /var/lib/db: read while it writes, a restore may not start it cleanly. This hook dumps every database into /var/backups/bko-backup before each backup (the dump is backed up; restore it with {restore}):\n{}\nAdd this hook? [y/N] ",
                hook(kind).to_json().pretty()
            )
        });
        for (typed, want) in [
            ("\n\n\n\n", &["mine"][..]),
            ("n\ny\n\n\n", &["PostgreSQL"]),
            ("y\nn\ny\ny\n", &["mine", "MySQL", "MariaDB"]),
        ] {
            let (r, shown) = at_terminal(typed, |t| t.hooks(&kept, &offers));
            assert_eq!(r, Ok(want.iter().map(|n| hook(n)).collect()), "{typed:?}");
            assert_eq!(shown, [&*kept_shown, &psql, &mysql, &maria].concat());
        }
    }

    // The answers file.

    /// What the file states is the answer, whatever setup found or kept.
    #[test]
    fn answers_as_stated() {
        // autorewritten
        let (kept, hooks) = (["/srv/k".to_string()], [hook("mine")]);
        let offers = [offer(Kind::PostgreSql)];
        let mut f = file_answers();
        assert!(!f.interactive());
        f.show("nothing");
        assert_eq!(f.bundle(), None);
        assert_eq!(f.target(&[], "/id-1"), Ok(f.a.target.clone()));
        assert_eq!(f.keyboard(&[]), Ok(Keyboard::Ssh));
        assert_eq!(f.hint(), Ok(None));
        assert_eq!(f.excludes(&kept), Ok(vec![]));
        assert_eq!(f.hooks(&hooks, &offers), Ok(hooks.to_vec()));
        for no in [
            f.adopt_empty("r"),
            f.recovery(true),
            f.first_run(),
            f.confirm("Sure?"),
            f.login_again("r"),
        ] {
            assert_eq!(no, Ok(false));
        }

        let target = TargetAnswer::Local {
            uuid: "u-b".into(),
            holds_data_ok: true,
        };
        f.a.target = target.clone();
        f.a.bundle = Some("/root/b".into());
        f.a.keyboard = xkb("de", "");
        f.a.password_hint = Some("my dog".into());
        f.a.excludes = vec!["/srv/c".into()];
        f.a.adopt_empty = true;
        assert_eq!(f.first_run(), Ok(false));
        f.a.first_run = true;
        assert_eq!(f.target(&[], "/id-1"), Ok(target));
        assert_eq!(f.bundle(), Some("/root/b".into()));
        assert_eq!(f.keyboard(&[]), Ok(xkb("de", "")));
        assert_eq!(f.hint(), Ok(Some("my dog".into())));
        assert_eq!(f.excludes(&kept), Ok(vec!["/srv/c".into()]));
        assert_eq!(f.adopt_empty("r"), Ok(true));
        assert_eq!(f.first_run(), Ok(true));
        assert_eq!(f.confirm("Sure?"), Ok(false));
        for own in [vec![], vec![hook("own")]] {
            f.a.hooks = Some(own.clone());
            assert_eq!(f.hooks(&hooks, &offers), Ok(own));
        }
    }

    /// What F answers for each disk asked about, checked at the end.
    fn chosen(f: &mut FromFile, disks: &[Disk]) -> Result<Vec<Choice>, Stop> {
        let asked = disks.iter().filter(|d| d.role == Role::Ask);
        let choices = asked
            .map(|d| f.disk(d, true))
            .collect::<Result<Vec<_>, _>>()?;
        f.disks_done(disks)?;
        Ok(choices)
    }

    #[test]
    fn disks_from_a_file() {
        // autorewritten
        use Choice::{LeaveOut, Record};
        let disks = disks();
        for (record, leave_out, want) in [
            ("SB vde", "tank", [Record, LeaveOut, Record]),
            ("vde", "/srv u-vdb2 tank", [LeaveOut, LeaveOut, Record]),
            // The system's own disk may be named too.
            ("SA vdb vdd vde", "", [Record, Record, Record]),
        ] {
            let r = chosen(&mut disk_answers(record, leave_out), &disks);
            assert_eq!(r, Ok(want.to_vec()), "{record}, {leave_out}");
        }
        let neither = |missing: &str| {
            format!(
                "the answers neither record vdb (M, 1 GiB, serial SB) (disks.record: its serial or name) nor leave out {missing} (disks.leave_out: a mount point, UUID or ZFS pool)"
            )
        };
        let no_disk = |e: &str| format!("disks.record {e:?} names no internal disk setup lists");
        let needed = "disks.leave_out \"/boot/efi\" is on vda (M, 1 GiB, serial SA), which the system needs: it can't be left out";
        let no_fs = |e: &str| {
            format!(
                "disks.leave_out {e:?} names no file system of an internal disk setup lists, and nothing on a recorded disk that no backup has"
            )
        };
        for (record, leave_out, why) in [
            ("vde", "/srv tank", &*neither("fstab's /data")),
            ("vde", "tank", &neither("/srv, fstab's /data")),
            // `record` is judged before `leave_out`.
            ("SB vde nvme9n1", "tank nosuch", &no_disk("nvme9n1")),
            // Listed, but neither asked about nor needed.
            ("sdc SB vde", "tank", &no_disk("sdc")),
            ("SB vde", "tank /boot/efi", needed),
            // On a disk that is recorded.
            ("SB vde", "tank /srv", &no_fs("/srv")),
            // The first entry that names one is used, and no other.
            ("SB vdb vde", "tank", &no_disk("vdb")),
            ("vde", "/srv /data u-vdb1 tank", &no_fs("u-vdb1")),
        ] {
            let r = chosen(&mut disk_answers(record, leave_out), &disks);
            assert_eq!(r, Err(bad(why)), "{record}, {leave_out}");
        }
    }

    /// A disk left out in part uses none of its entries, and one with no
    /// file system can't be left out.
    #[test]
    fn a_disk_not_wholly_left_out() {
        let mut vdb = vdb();
        let mut f = disk_answers("", "/srv");
        f.disk(&vdb, false).unwrap_err();
        let e = f.disks_done(&disks()).unwrap_err();
        assert!(e.text.starts_with("disks.leave_out \"/srv\" names no"));
        vdb.fss.clear();
        f.disk(&vdb, false).unwrap_err();
    }

    /// `leave_out` names what is on a recorded disk and in no backup too,
    /// by every entry that names it, and still nothing else.
    #[test]
    fn items_from_a_file() {
        // autorewritten
        let mut f = disk_answers("SB vdd vde", "01d8 01D8 BC01-04 tank/old");
        for (id, left_out) in [
            (LeftOutId::Uuid("01D9".into()), false),
            (LeftOutId::Dataset("Tank/old".into()), false),
            (LeftOutId::Uuid("01D8".into()), true),
            (LeftOutId::Partuuid("bc01-04".into()), true),
        ] {
            let r = f.leave_out(&item(id.clone()), !left_out);
            assert_eq!(r, Ok(left_out), "{id:?}");
        }
        let e = chosen(&mut f, &disks()).unwrap_err();
        assert!(e.text.starts_with("disks.leave_out \"tank/old\" names no"));
        let dataset = item(LeftOutId::Dataset("tank/old".into()));
        assert_eq!(f.leave_out(&dataset, false), Ok(true));
        f.disks_done(&disks()).unwrap();
    }

    /// A `disks.record` answer that two disks go by (a serial both have) is
    /// refused, naming them, one of them the system's or not.
    #[test]
    fn a_serial_of_two_disks_from_a_file() {
        // autorewritten
        for (twin, rest, pair) in [
            ("vdd", "vde", ["vdb", "vdd"]),
            ("vda", "vdd vde", ["vda", "vdb"]),
        ] {
            let mut facts = facts();
            facts.disks.get_mut(twin).unwrap().serial = Some("SB".into());
            let disks = survey(&facts, &[("vda".into(), "/".into())], Some("u-sdc1"));
            for both in ["SB", "/dev/disk/by-id/ata-M_SB"] {
                let mut f = disk_answers(&format!("{rest} {both}"), "");
                let e = chosen(&mut f, &disks).unwrap_err();
                let [a, b] = pair.map(|d| format!("{d} (M, 1 GiB, serial SB)"));
                let text = format!(
                    "disks.record {both:?} names {a} and {b}: give the kernel name of the one meant"
                );
                assert_eq!(e, bad(&text));
            }
            chosen(&mut disk_answers("vdb vdd vde", ""), &disks).unwrap();
        }
    }

    #[test]
    fn password_files() {
        // autorewritten
        let d = TempDir::new("bkob-first-line");
        let p = d.path().join("pw");
        let read = || first_line("key", &p).map(|pw| pw.as_str().to_string());
        let refused = |why: &str| Err(bad(&format!("key {}: {why}", p.display())));
        assert_eq!(read(), refused("No such file or directory (os error 2)"));

        let long = "x".repeat(5000);
        for (text, want) in [
            (" hush hush \nmore\n", Ok(" hush hush ")),
            ("hush\r\n", Ok("hush")),
            (&long, Ok(&long[..4096])),
            ("", Err("an empty password")),
            ("\nhush\n", Err("an empty password")),
            ("hu\0sh\n", Err("a password with a line break in it")),
        ] {
            fs::write(&p, text).unwrap();
            fs::set_permissions(&p, Permissions::from_mode(0o600)).unwrap();
            assert_eq!(read(), want.map(String::from).or_else(refused), "{text:?}");
        }
        fs::write(&p, b"hush\n\xff").unwrap();
        assert_eq!(read(), refused("stream did not contain valid UTF-8"));

        // A link to it is followed, whatever the link's own mode.
        fs::write(&p, "hush\n").unwrap();
        let link = d.path().join("link");
        symlink(&p, &link).unwrap();
        assert_eq!(plain(first_line("key", &link)), Ok("hush".into()));

        // Only its owner may read it.
        for mode in [0o600, 0o400, 0o700] {
            fs::set_permissions(&p, Permissions::from_mode(mode)).unwrap();
            assert_eq!(read(), Ok("hush".into()), "{mode:o}");
        }
        for mode in [0o644, 0o640, 0o620, 0o610, 0o604, 0o602, 0o601, 0o4640] {
            fs::set_permissions(&p, Permissions::from_mode(mode)).unwrap();
            let why = format!(
                "it has mode {mode:o}: it holds a password, so only its owner may read it (chmod 600)"
            );
            assert_eq!(read(), refused(&why));
        }

        // A folder opens, but can't be read.
        fs::remove_file(&p).unwrap();
        fs::create_dir(&p).unwrap();
        fs::set_permissions(&p, Permissions::from_mode(0o700)).unwrap();
        assert_eq!(read(), refused("Is a directory (os error 21)"));

        // Root's or the caller's: / is root's, so refused for its mode.
        let e = first_line("key", Path::new("/")).unwrap_err();
        assert!(e.text.starts_with("key /: it has mode "), "{e:?}");
        if bko_holt::sys::euid() == 0 && chown(&p, Some(1), None).is_ok() {
            assert_eq!(read(), refused("it is owned by uid 1, neither root nor 0"));
        }
    }

    #[test]
    fn passwords_from_a_file() {
        // autorewritten
        let d = TempDir::new("bkob-passwords");
        let file = |name: &str| {
            let p = d.path().join(name);
            fs::write(&p, format!("{name}'s\n")).unwrap();
            fs::set_permissions(&p, Permissions::from_mode(0o600)).unwrap();
            p
        };
        let mut f = file_answers();
        let missing = "password_file /nonexistent/pw: No such file or directory (os error 2)";
        assert_eq!(plain(f.new_password()), Err(bad(missing)));
        assert_eq!(plain(f.password(0)), Err(bad(missing)));
        let wrong = "the repository doesn't take the password in /nonexistent/pw";
        assert_eq!(plain(f.password(1)), Err(failed("wrong_password", wrong)));
        f.a.password_file = file("repository");
        assert_eq!(plain(f.new_password()), Ok("repository's".into()));
        assert_eq!(plain(f.password(0)), Ok("repository's".into()));

        let none = Err(bad("no target.login_password_file"));
        assert_eq!(plain(f.login_password("r")), none);
        let rest = |login_password_file| TargetAnswer::Rest {
            url: "rest:http://m@nas/m".into(),
            login_password_file,
        };
        f.a.target = rest(None);
        assert_eq!(plain(f.login_password("r")), none);
        f.a.target = rest(Some(file("login")));
        assert_eq!(plain(f.login_password("r")), Ok("login's".into()));
        f.a.target = rest(Some("/nonexistent/l".into()));
        let e = f.login_password("r").unwrap_err();
        let missing = "target.login_password_file /nonexistent/l: ";
        assert!(e.text.starts_with(missing), "{e:?}");
    }

    /// The words' file is a new one, in a folder that is there.
    #[test]
    fn words_file_checked() {
        // autorewritten
        let d = TempDir::new("bkob-words-file");
        let at = |name: &str| d.path().join(name);
        fs::write(at("file"), "").unwrap();
        symlink("nowhere", at("link")).unwrap();
        let there = |p: &Path| {
            Err(bad(&format!(
                "recovery_words_file {} is there already: name a new file",
                p.display()
            )))
        };
        let no_folder = |p: &Path| {
            Err(bad(&format!(
                "recovery_words_file {}: its folder {} isn't there",
                p.display(),
                p.parent().unwrap().display()
            )))
        };
        let mut f = file_answers();
        for (p, want) in [
            (at("new"), Ok(true)),
            (at("file"), there(&at("file"))),
            (at("link"), there(&at("link"))),
            (at("no/new"), no_folder(&at("no/new"))),
            (at("file/new"), no_folder(&at("file/new"))),
        ] {
            f.a.recovery_words_file = Some(p.clone());
            f.a.recovery_key = true;
            assert_eq!(f.words_file().as_ref(), Some(&p));
            // One made earlier or not.
            assert_eq!([f.recovery(false), f.recovery(true)], [want.clone(), want]);
            f.a.recovery_key = false;
            assert_eq!((f.words_file(), f.recovery(false)), (None, Ok(false)));
        }
        assert!(!at("new").exists());
    }

    #[test]
    fn words_to_a_file() {
        // autorewritten
        let d = TempDir::new("bkob-words");
        let (p, link) = (d.path().join("words"), d.path().join("link"));
        let words = "action ".repeat(12).trim_end().to_string() + "\n";
        let mut f = file_answers();
        let none = "recovery_key without recovery_words_file";
        assert_eq!(f.words(&action()), Err(bad(none)));

        f.a.recovery_words_file = Some(p.clone());
        f.words(&action()).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), words);
        assert_eq!(p.metadata().unwrap().permissions().mode() & 0o7777, 0o600);

        // Of no use after all: zeroed (seen by its other name), removed.
        fs::hard_link(&p, &link).unwrap();
        f.words_unused();
        assert!(!p.exists());
        assert_eq!(fs::read(&link).unwrap(), vec![0; words.len()]);

        // One setup didn't make, or no longer knows of, stays as it is.
        fs::write(&p, "mine").unwrap();
        f.words_unused();
        let refused = |why: &str| {
            let text = format!(
                "recovery_words_file {} (a new file): {why}; no recovery key was added",
                p.display()
            );
            Err(failed("recovery_words", &text))
        };
        assert_eq!(f.words(&action()), refused("File exists (os error 17)"));
        f.words_unused();
        assert_eq!(fs::read_to_string(&p).unwrap(), "mine");

        // Put in its place, a link goes, but not what it names.
        fs::remove_file(&p).unwrap();
        f.words(&action()).unwrap();
        fs::rename(&p, &link).unwrap();
        symlink(&link, &p).unwrap();
        f.words_unused();
        assert!(p.symlink_metadata().is_err());
        assert_eq!(fs::read_to_string(&link).unwrap(), words);

        f.a.recovery_words_file = Some("/nonexistent/words".into());
        let e = f.words(&action()).unwrap_err();
        assert!(
            e.text
                .contains("/nonexistent/words (a new file): No such file")
        );
    }

    // The signal handler's side.

    /// Only while a prompt waits does a signal end setup at once.
    #[test]
    fn prompts_marked() {
        // autorewritten
        let _one = one_at_a_time();
        let at = at_prompt();
        assert!(interrupted_at_prompt());
        drop(at);
        assert!(!interrupted_at_prompt());
        let at = tty::Prompt::start();
        assert!(interrupted_at_prompt());
        drop(at);
        assert!(!interrupted_at_prompt());
    }

    /// The echo of a pseudo-terminal.
    #[cfg(target_os = "linux")]
    pub(crate) mod echo {
        use super::super::{Ask, Stop, Terminal, interrupted_at_prompt, no_answer, tty};
        use super::{TempDir, one_at_a_time};
        use std::fs::File;
        use std::io::{BufReader, Write};
        use std::os::fd::{AsRawFd, FromRawFd};
        use std::os::raw::{c_int, c_ulong};
        use std::time::Duration;

        const TCGETS: c_ulong = 0x5401;
        const TCSETS: c_ulong = 0x5402;
        const TIOCSPTLCK: c_ulong = 0x4004_5431;
        const TIOCGPTPEER: c_ulong = 0x5441;
        const O_RDWR_NOCTTY: c_int = 0o402;
        const ECHO: u32 = 0o10;

        // SAFETY: the C library's prototype.
        unsafe extern "C" {
            fn ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
        }

        /// The kernel's struct termios (36 bytes), with room to spare; its
        /// fourth word is `c_lflag`.
        type Settings = [u32; 16];

        fn settings(tty: &File) -> Settings {
            let mut t = [0; 16];
            // SAFETY: TCGETS writes a struct termios, for which T has room.
            let r = unsafe { ioctl(tty.as_raw_fd(), TCGETS, &raw mut t) };
            assert_eq!(r, 0);
            t
        }

        fn set(tty: &File, t: Settings) {
            // SAFETY: TCSETS reads a struct termios, which T holds.
            let r = unsafe { ioctl(tty.as_raw_fd(), TCSETS, &raw const t) };
            assert_eq!(r, 0);
        }

        fn quiet(mut t: Settings) -> Settings {
            t[3] &= !ECHO;
            t
        }

        /// A new pseudo-terminal, echo on: the person's side, setup's.
        pub(crate) fn pty() -> (File, File) {
            // autorewritten
            let person = File::options().read(true).write(true).open("/dev/ptmx");
            let person = person.unwrap();
            let unlocked: c_int = 0;
            // SAFETY: TIOCSPTLCK reads an int.
            let r = unsafe { ioctl(person.as_raw_fd(), TIOCSPTLCK, &raw const unlocked) };
            assert_eq!(r, 0);
            // SAFETY: TIOCGPTPEER takes open's flags, no pointer.
            let fd = unsafe { ioctl(person.as_raw_fd(), TIOCGPTPEER, O_RDWR_NOCTTY) };
            assert!(fd >= 0);
            // SAFETY: FD was just opened, and nothing else owns it.
            let tty = unsafe { File::from_raw_fd(fd) };
            assert_ne!(settings(&tty), quiet(settings(&tty)));
            (person, tty)
        }

        #[test]
        fn off_while_held() {
            // autorewritten
            let _one = one_at_a_time();
            let (_person, tty) = pty();
            let before = settings(&tty);
            let echo = tty::Echo::off(&tty);
            assert_eq!(settings(&tty), quiet(before));
            drop(echo);
            assert_eq!(settings(&tty), before);
            // A signal puts it back, but only at a prompt.
            let echo = tty::Echo::off(&tty);
            assert!(!interrupted_at_prompt());
            assert_eq!(settings(&tty), quiet(before));
            let at = tty::Prompt::start();
            assert!(interrupted_at_prompt());
            assert_eq!(settings(&tty), before);
            drop(echo);
            // It is no longer setup's to put back.
            set(&tty, quiet(before));
            assert!(interrupted_at_prompt());
            assert_eq!(settings(&tty), quiet(before));
            drop(at);
        }

        /// Not a terminal: nothing to turn off, or to put back.
        #[test]
        fn of_a_file() {
            let _one = one_at_a_time();
            let d = TempDir::new("bkob-echo");
            let f = File::create(d.path().join("f")).unwrap();
            let _echo = tty::Echo::off(&f);
            let _at = tty::Prompt::start();
            assert!(interrupted_at_prompt());
        }

        /// Whether SEEN came true (it is waited for up to 20 s, so that a
        /// failure ends).
        fn wait(seen: impl Fn() -> bool) -> bool {
            (0..20_000).any(|_| {
                std::thread::sleep(Duration::from_millis(1));
                seen()
            })
        }

        fn terminal(tty: &File) -> Terminal {
            Terminal {
                out: tty.try_clone().unwrap(),
                input: BufReader::new(tty.try_clone().unwrap()),
            }
        }

        /// What ASK makes of a line typed while it waits, a prompt marked.
        /// Echo is off by then if the line is SECRET, and put back after it;
        /// if it isn't, the settings are left alone.
        fn asked<T: Send>(secret: bool, ask: fn(&mut Terminal) -> Result<T, Stop>) -> T {
            // autorewritten
            let (mut person, tty) = pty();
            let before = settings(&tty);
            let mut t = terminal(&tty);
            let (r, waits) = std::thread::scope(|s| {
                let asking = s.spawn(move || ask(&mut t));
                // In this order: a signal at the prompt puts the echo back.
                let waits = (!secret || wait(|| settings(&tty) == quiet(before)))
                    && wait(interrupted_at_prompt);
                // Only what turned the echo off puts it back.
                set(&tty, quiet(before));
                // (Asked again, it would find the end of the input.)
                person.write_all(b"blue horse\n\x04").unwrap();
                (asking.join().unwrap(), waits)
            });
            assert!(waits, "no prompt marked, or with the echo on");
            let after = if secret { before } else { quiet(before) };
            assert_eq!(settings(&tty), after);
            r.unwrap()
        }

        #[test]
        fn off_only_for_a_password() {
            let _one = one_at_a_time();
            assert_eq!(asked(true, |t| t.password(0)).as_str(), "blue horse");
            assert_eq!(asked(false, Terminal::hint).as_deref(), Some("blue horse"));
            let pw = asked(true, |t| t.secret_or_enter("Backup password: "));
            assert_eq!(pw.unwrap().as_str(), "blue horse");
        }

        /// The end of the input, and a line that isn't UTF-8.  An echo that
        /// was off before stays off.
        #[test]
        fn put_back_when_no_password_came() {
            // autorewritten
            let _one = one_at_a_time();
            for typed in [&b"\x04"[..], b"\xff\n"] {
                let (mut person, tty) = pty();
                let usual = settings(&tty);
                for before in [usual, quiet(usual)] {
                    set(&tty, before);
                    person.write_all(typed).unwrap();
                    let stop = terminal(&tty).password(0).unwrap_err();
                    assert_eq!(stop, no_answer());
                    assert_eq!(settings(&tty), before);
                }
            }
        }
    }
}
