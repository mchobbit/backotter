//! One step of a plan (`Cmd`), and the steps and words that several stages
//! make: closers that wait for udev, a hostid lent to `zpool`, `lvm`'s
//! arguments, a zvol's links, quoting for a shell.

use crate::json::Value;
use crate::load::late::Late;
use crate::load::{RUN_DIR, shell_quote};
use crate::redact::address;

/// A closer's script, for a device just let go of (an LV, a LUKS mapping,
/// an md array, a pool): udev probes a device when the last writer closes
/// it, and while its worker has it open the device can't be stopped.  So
/// udev is waited for first, and ARGV is tried up to five times, a second
/// apart.
pub(super) fn settled_loop(argv: &[&str]) -> String {
    let cmd = shell_words(argv);
    format!(
        "i=0; until udevadm settle; {cmd}; do i=$((i + 1)); [ $i -lt 5 ] || exit 1; sleep 1; done"
    )
}

/// ARGV as a shell reads it back, word for word.
fn shell_words<S: AsRef<str>>(argv: &[S]) -> String {
    let quoted: Vec<String> = argv.iter().map(|a| shell_quote(a.as_ref())).collect();
    quoted.join(" ")
}

/// A step that runs CHECK first: where that fails, it says GONE and ends 0;
/// else it runs THEN, a script.
fn guarded(check: &[&str], gone: &str, then: &str) -> Cmd {
    let (check, gone) = (shell_words(check), shell_quote(gone));
    let script = format!("{check} >/dev/null 2>&1 || {{ echo {gone}; exit 0; }}; {then}");
    Cmd::new(&["sh", "-c", &script])
}

/// A closer of close's (`settled_loop`) that asks first whether what it
/// closes is there: CHECK fails once it's gone (closed by an earlier close, or
/// never made or opened: assemble or format stopped or failed first), and
/// then it ends 0 and says GONE.  So close can run again, and after an
/// early failure (audit r2rerun-1, open-findings-A 2).  What's there and
/// won't close (busy) still fails it, after the same tries.
pub(super) fn settled_unless_gone(check: &[&str], gone: &str, argv: &[&str]) -> Cmd {
    // autorewritten
    // Without udevadm it only doesn't wait, and without CHECK's tool nothing
    // is there to close.
    guarded(check, gone, &settled_loop(argv)).may_lack(&[
        "udevadm",
        "cryptsetup",
        "vgs",
        "vgchange",
        "zpool",
    ])
}

/// spl's hostid (`OpenZFS` on Linux), which a pool takes when it is created
/// or imported: `spa_add` keeps `zone_get_hostid()` in the pool, and every
/// label it writes after carries it, its export's too.
const SPL_HOSTID: &str = "/sys/module/spl/parameters/spl_hostid";

/// The lock the loads in one kernel take turns at spl's hostid under
/// (`under_hostid`): two at once would each keep the other's value.
const SPL_HOSTID_LOCK: &str = "/run/bko-holt-spl-hostid.lock";

/// A `sh -c` script that runs CMD (shell words: the `zpool create` or
/// `zpool import`) with spl's hostid set to HOSTID, PRE (more settings)
/// after that and POST (theirs put back) after CMD: the restored pool's
/// labels then carry the source's hostid, not this system's (F6, the user's
/// decision of 2026-12-16).  Where it can't be set, a warning, and the pool
/// takes this system's, as before.  The script exits with CMD's status.
///
/// - The value before is put back however the shell ends: by CMD's end, or
///   by SIGHUP, SIGINT or SIGTERM (load passes its own SIGTERM and SIGHUP to
///   the shell alone, `exec::wait_passing_term`; a Ctrl-C reaches its whole
///   process group).  A trapped signal is taken when CMD has ended; the
///   shell then exits 128 + its number.  The put-back runs once (it clears
///   the traps first and ignores the signals while it runs), and a failed
///   write of it is a warning.
/// - One load at a time, between saving the value and putting it back:
///   `flock` on `SPL_HOSTID_LOCK` (the stick's util-linux has it; without
///   it, or without a /run to hold the lock, none), CMD not holding it.
/// - spl loaded first (`modprobe zfs`, as zpool would load it): before it is,
///   there is no `spl_hostid` to read or set, and the first pool made would
///   carry this system's hostid with a warning.
pub(crate) fn under_hostid(hostid: u64, pre: &[String], cmd: &str, post: &[String]) -> String {
    hostid_script(SPL_HOSTID, SPL_HOSTID_LOCK, hostid, pre, cmd, post)
}

/// `under_hostid` with the parameter file PARAM and the lock LOCK (a test's).
pub(super) fn hostid_script(
    param: &str,
    lock: &str,
    hostid: u64,
    pre: &[String],
    cmd: &str,
    post: &[String],
) -> String {
    // autorewritten
    let (param, lock) = (shell_quote(param), shell_quote(lock));
    let put_back = format!(
        "[ -z \"$ho\" ] || {{ echo \"$ho\" > {param}; }} 2>/dev/null || echo \"warning: spl_hostid can not be put back to $ho, so a pool made or imported here before a reboot carries the source hostid 0x{hostid:08x}\" >&2"
    );
    let post: String = post.iter().flat_map(|c| ["; ", c]).collect();
    let pre: String = pre.iter().flat_map(|c| [c, "; "]).collect();
    format!(
        "ho=; pb() {{ trap \"\" HUP INT TERM; trap - EXIT; {put_back}{post}; }}; trap pb EXIT; trap \"pb; exit 129\" HUP; trap \"pb; exit 130\" INT; trap \"pb; exit 143\" TERM; \
         if command -v flock >/dev/null 2>&1 && (exec 9>>{lock}) 2>/dev/null; then exec 9>>{lock}; flock 9; fi; \
         [ -e {param} ] || modprobe -q zfs 2>/dev/null; \
         ho=$(cat {param} 2>/dev/null) && {{ echo {hostid} > {param}; }} 2>/dev/null || {{ ho=; echo \"warning: spl_hostid can not be set to the source hostid 0x{hostid:08x}, so the pool labels carry this system hostid until its first import\" >&2; }}; \
         {pre}{cmd} 9>&-; s=$?; pb; exit $s"
    )
}

/// The tools `under_hostid`'s script does without: no lock then, or a
/// warning that this system's hostid stays.
pub(crate) const HOSTID_MAY_LACK: &[&str] = &["flock", "modprobe", "cat"];

/// What a pool made or imported under the source's HOSTID is, in a plan's
/// words.
pub(crate) fn hostid_words(hostid: u64) -> String {
    format!(
        "under the source's hostid 0x{hostid:08x} (its pool label's), so that the labels carry it, as the source's did, not this system's"
    )
}

/// A step of close's after its closers that asks first whether what it
/// sets is there: CHECK fails when it isn't (never made, assemble or the
/// restore stopped or failed first; or its group closed by an earlier
/// close), and then it says GONE and ends 0.  Else ARGV runs once, and its
/// failure is close's, as before (audit review I-1, I-2: LA2's guard for
/// md-lbs and for the LVs' flags).
pub(crate) fn unless_gone(check: &[&str], gone: &str, argv: &[&str]) -> Cmd {
    // As in settled_unless_gone.
    guarded(check, gone, &shell_words(argv)).may_lack(&["mdadm", "lvs", "lvchange", "zpool"])
}

/// Close's `lvchange --devices DEVICES ... VG/LV` (C: an LV's
/// `ACTIVATION_SKIP` or read-only flag, set back at close), run only when
/// `lvs` finds VG/LV (`unless_gone`): close run again after its group was
/// closed, or after a stop or failure before the LV was made, ends 0.
pub(crate) fn lv_flag_closer(c: Cmd, devices: &str) -> Cmd {
    let argv: Vec<&str> = c.argv.iter().map(String::as_str).collect();
    let lv = argv.last().copied().unwrap_or_default();
    let step = unless_gone(
        &lvm_argv("lvs", devices, &[lv]),
        &format!("{lv}: not found, no flag to set"),
        &argv,
    );
    Cmd { why: c.why, ..step }
}

/// udev's link to the zvol DS: /dev/zvol/DS, with `+` for each space ZFS
/// allows in a name (its `zvol_id`; `+` itself is in no ZFS name).
pub(crate) fn zvol_link(ds: &str) -> String {
    format!("/dev/zvol/{}", ds.replace(' ', "+"))
}

/// The zvol a LINK of udev's is to (`zvol_link`); None: it is no zvol's.
pub(crate) fn zvol_of(link: &str) -> Option<String> {
    Some(link.strip_prefix("/dev/zvol/")?.replace('+', " "))
}

/// A wait for a zvol's /dev/zvol/NAME, which udev's 60-zvol.rules links
/// after `zfs create -V` returns: what's made on it next (Ubuntu's keystore
/// LUKS, a swap) fails without it.  Up to 30 s.
pub(crate) fn zvol_wait(ds: &str) -> Cmd {
    let link = zvol_link(ds);
    let node = shell_quote(&link);
    let script = format!(
        "i=0; until udevadm settle; [ -b {node} ]; do i=$((i + 1)); [ $i -lt 30 ] || {{ echo {node}\": no such block device 30 s after zfs create (udev never linked it)\" >&2; exit 1; }}; sleep 1; done"
    );
    Cmd::new(&["sh", "-c", &script])
        .why(format!("udev links {link} a moment after zfs create"))
        .may_lack(&["udevadm"])
}

/// An LVM command that sees DEVICES only (comma-separated), and no devices
/// file: `CMD --devicesfile "" --devices DEVICES REST...`.
pub(crate) fn lvm_argv<'a>(cmd: &'a str, devices: &'a str, rest: &[&'a str]) -> Vec<&'a str> {
    let mut v = vec![cmd, "--devicesfile", "", "--devices", devices];
    v.extend_from_slice(rest);
    v
}

/// One step: a command, or a file to write (`write` set), or a read-back
/// (`check` set), or only a note.
#[derive(Debug, Clone, PartialEq, Default)]
#[must_use = "a step does nothing until it is pushed onto the plan"]
#[allow(clippy::struct_excessive_bools)] // each a step's own mark, set apart
pub struct Cmd {
    pub argv: Vec<String>,
    pub stdin: Option<String>,
    /// For a file to write: its path; the contents are `stdin`.
    pub write: Option<String>,
    /// For a read-back: the device format just made, and the source's
    /// content it must match (readback.rs).  It runs in-process.
    pub check: Option<(String, Value)>,
    pub why: Option<String>,
    /// Environment variables the command runs with (shown before it).
    pub env: Vec<(String, String)>,
    /// Whether the terminal sees its stderr's `warning:` lines when it
    /// succeeds (the log has all its output either way).  Of a read-back:
    /// that its failure is only such a line.
    pub warns: bool,
    /// For a file to write outside `RUN_DIR`: whether it's made 0600, as
    /// `RUN_DIR`'s own are (a copy of a file that can hold a password).
    pub private: bool,
    /// Whether it runs the archiver, itself or inside a script: the
    /// restore, the msdosfs roots' wrapper, each shared snapshot's script
    /// (holt-json.md: the plan's `archiver`, the stop's SIGINT).
    pub archiver: bool,
    /// For an assemble or format step: the source disks what it makes sits
    /// on, from the builder's own device graph (`Builder::disks_under`), for
    /// the plan's per-target `writes` (`plan::would_run`).  Empty for a step
    /// no loop marked.
    pub on: Vec<String>,
    /// What `plan_sha256` takes for `argv` where `argv` also says something
    /// that isn't the plan's: what only a run that reads the repository
    /// knows (a raw image's SHA-256 beside it, load/rawlist.rs), or where
    /// this rescue system keeps a kept LUKS2 header's file (its SHA-256
    /// stands for it there).  The plan is the same without it.
    pub planned_argv: Option<Vec<String>>,
    /// The repository's address, if it may hold a password: no line or
    /// document shows that where the step has it (`shown_argv`).
    pub repo: Option<String>,
    /// Where in `argv` the repository's password file is named: after the
    /// boot stage's wipe that file is one in RAM (load/reposecrets.rs).
    /// Only on a step that may run after boot, and not part of the plan.
    pub password_at: Option<usize>,
    /// One of the boot stage's key steps (holt-json.md's open question 25:
    /// the restored key files' keyslots, GELI's setkey, the ZFS key file
    /// checks): they come first in the stage, before `wipes_keys`, and a
    /// boot stage run again once they ran (`status::keys_done_marker`)
    /// skips them.
    pub key_step: bool,
    /// The boot stage's wipe of `RUN_DIR/keys`, right after its key steps:
    /// once it has run, exec writes `status::keys_done_marker` and, under
    /// --json, the `keys_done` event, on which bko-rescue wipes its own.
    pub wipes_keys: bool,
    /// For a step of the restore stage that makes a snapshot, once the live
    /// system is restored: its failure doesn't end the stage (load/late.rs).
    pub late: Option<Late>,
    /// The tools (load/shtools.rs `TOOLS`) its script does without where
    /// they aren't installed: no problem of the plan's.
    pub may_lack: &'static [&'static str],
}

impl Cmd {
    pub fn new<S: AsRef<str>>(argv: &[S]) -> Self {
        Self {
            argv: argv.iter().map(|s| s.as_ref().to_string()).collect(),
            ..Self::default()
        }
    }

    /// Whether the restore stage goes on without what it does: a step for a snapshot
    /// that is no part of the live system.
    pub(crate) fn is_late(&self) -> bool {
        self.late.as_ref().is_some_and(|l| !l.is_live)
    }

    /// `sh -c SCRIPT`; or, for one longer than an argument may be (Linux takes
    /// 128 KiB, the NUL at its end included), sh with a file in `RUN_DIR`,
    /// which OUT gets the steps to write first.  (Not as sh's input: restic
    /// asks for the password on the terminal it has there.)
    pub(crate) fn sh(script: &str, out: &mut Vec<Self>) -> Self {
        // autoreviewed: original kept
        if script.len() < 128 << 10 {
            return Self::new(&["sh", "-c", script]);
        }
        let file = Self::script_file();
        out.push(Self::new(&["mkdir", "-p", "-m", "700", RUN_DIR]));
        out.push(
            Self::write_file(&file, format!("{script}\n"))
                .why("the next command's script, longer than an argument may be"),
        );
        Self::new(&["sh", &file])
    }

    /// Where `sh` writes a script.
    fn script_file() -> String {
        format!("{RUN_DIR}/restore.sh")
    }

    /// The script this step writes for the next one to run (`sh`).
    pub(crate) fn written_script(&self) -> Option<&str> {
        let script = self.write.as_deref() == Some(&Self::script_file());
        self.stdin.as_deref().filter(|_| script)
    }

    /// TEXT run by sh, which reads ARGS as `"$1"`, `"$2"`, `"$@"`.  The way
    /// to write a step that needs a shell: TEXT is fixed, so no value (a
    /// name, a path, an ID) can become part of it, and nothing in it needs
    /// quoting.  The scripts from before it put their values into the text,
    /// where each must be `shell_quote`d as a word and `dq_escape`d inside
    /// "..."; `no_new_hand_quoted_scripts` (commands/tests.rs) counts them.
    pub fn script<S: AsRef<str>>(text: &'static str, args: &[S]) -> Self {
        let args = args.iter().map(AsRef::as_ref);
        let argv: Vec<&str> = ["sh", "-c", text, "sh"].into_iter().chain(args).collect();
        Self::new(&argv)
    }

    /// The words of the `mount` command C runs: its argv, or, for one
    /// run by `sh -c '...; exec "$@"' sh mount ...` (load/ostree.rs
    /// `ostree_absent_mount_cmds`), the words after `sh`.  None for any
    /// other command.
    pub fn mount_argv(&self) -> Option<&[String]> {
        // autoreviewed: original kept
        match self.argv.as_slice() {
            [m, ..] if m == "mount" => Some(&self.argv),
            [sh, c, script, zero, m, ..]
                if sh == "sh"
                    && c == "-c"
                    && zero == "sh"
                    && m == "mount"
                    && script.ends_with("; exec \"$@\"") =>
            {
                Some(&self.argv[4..])
            }
            _ => None,
        }
    }

    pub fn note(text: impl Into<String>) -> Self {
        Self {
            why: Some(text.into()),
            ..Self::default()
        }
    }

    pub fn write_file(path: &str, contents: String) -> Self {
        Self {
            write: Some(path.to_string()),
            stdin: Some(contents),
            ..Self::default()
        }
    }

    /// The file it writes is 0600 (`write_file`): a copy of a file that can
    /// hold a password.
    pub fn private(mut self) -> Self {
        self.private = true;
        self
    }

    /// The read-back of DEV, just made from the source's CONTENT.
    pub fn read_back(dev: &str, content: &Value) -> Self {
        Self {
            check: Some((dev.to_string(), content.clone())),
            ..Self::default()
        }
    }

    pub fn why(mut self, w: impl Into<String>) -> Self {
        self.why = Some(w.into());
        self
    }

    /// It makes something on the source disks DISKS (`Cmd::on`).
    pub fn made_on(mut self, disks: Vec<String>) -> Self {
        self.on = disks;
        self
    }

    /// Its stderr's lines with `warning:` in them go to the terminal too,
    /// when it succeeds.
    pub fn warns(mut self) -> Self {
        self.warns = true;
        self
    }

    pub fn input(mut self, s: String) -> Self {
        self.stdin = Some(s);
        self
    }

    /// One of the boot stage's key steps (`key_step`).
    pub fn key_step(mut self) -> Self {
        self.key_step = true;
        self
    }

    /// The boot stage's wipe of `RUN_DIR/keys` (`wipes_keys`).
    pub fn keys_wipe() -> Self {
        Self {
            wipes_keys: true,
            ..Self::new(&["rm", "-rf", &format!("{RUN_DIR}/keys")])
                .why("the key steps are done: bko-holt's own keys go before anything runs from the restored system, each file zeroed first, by bko-holt itself (under --json, bko-rescue wipes its own on keys_done)")
        }
    }

    /// It runs the archiver (`archiver`).
    pub fn archiver(mut self) -> Self {
        self.archiver = true;
        self
    }

    /// Its script does without TOOLS (`may_lack`).
    pub fn may_lack(mut self, tools: &'static [&'static str]) -> Self {
        self.may_lack = tools;
        self
    }

    /// `shell()`, with a private write's text (`private`) left out: in its
    /// heredoc's place, `# (N bytes, private: not shown)` (holt-json.md,
    /// "Common rules": the plan document's `text`).  Any other step is
    /// `shell()`'s.
    pub fn shell_elided(&self) -> String {
        match (&self.write, &self.stdin) {
            (Some(_), Some(text)) if self.private => Self {
                stdin: Some(format!("# ({} bytes, private: not shown)\n", text.len())),
                ..self.clone()
            }
            .shell(),
            _ => self.shell(),
        }
    }

    pub fn is_note(&self) -> bool {
        self.argv.is_empty() && self.write.is_none() && self.check.is_none()
    }

    /// TEXT, of the step's, as whatever shows the step has it: the
    /// repository's address, all of it or a word in a script, with its
    /// password hidden (`address::shown`).
    fn shown(&self, text: &str) -> String {
        let Some(repo) = &self.repo else {
            return text.to_string();
        };
        let shown = address::shown(repo);
        if text == repo {
            return shown;
        }
        text.replace(&shell_quote(repo), &shell_quote(&shown))
    }

    /// `argv`, `shown`.
    pub(crate) fn shown_argv(&self) -> Vec<String> {
        self.argv.iter().map(|a| self.shown(a)).collect()
    }

    /// `stdin`, `shown`: a script it writes may have the address too.
    pub(crate) fn shown_stdin(&self) -> Option<String> {
        self.stdin.as_deref().map(|s| self.shown(s))
    }

    /// The step as a person would type it in a shell (a read-back, which
    /// bko-holt makes itself, as a comment).
    pub fn shell(&self) -> String {
        // autorewritten
        let why = self.why.as_deref().unwrap_or_default();
        let comment: String = why.lines().flat_map(|l| ["# ", l, "\n"]).collect();
        if let Some((dev, content)) = &self.check {
            return comment + &crate::load::readback::line(dev, content);
        }
        if self.is_note() {
            return comment;
        }
        comment + &self.shell_line() + &self.shell_input()
    }

    /// The command itself, without its input or a newline.
    fn shell_line(&self) -> String {
        // autorewritten
        if let Some(path) = &self.write {
            return format!("cat > {}", shell_quote(path));
        }
        let mut words: Vec<String> = if self.env.iter().all(|(k, _)| valid_env_key(k)) {
            let set = |(k, v): &(String, String)| format!("{k}={}", shell_quote(v));
            self.env.iter().map(set).collect()
        } else {
            // `env` sets the names a shell can't; an empty one, or one with
            // a `=` in it, nothing can.
            let settable = self
                .env
                .iter()
                .filter(|(k, _)| !k.is_empty() && !k.contains('='));
            std::iter::once("env".to_string())
                .chain(settable.map(|(k, v)| shell_quote(&format!("{k}={v}"))))
                .collect()
        };
        words.extend(self.shown_argv().iter().map(|a| shell_quote(a)));
        words.join(" ")
    }

    /// What follows the command: its input as a here-document, if it has
    /// one, and the newline.
    fn shell_input(&self) -> String {
        // autorewritten
        let Some(text) = self.shown_stdin() else {
            return "\n".into();
        };
        // An empty standard input (not the terminal's: mkfs -F pcfs then asks
        // nothing) for a command, not a file to write.
        if text.is_empty() && self.write.is_none() {
            return " </dev/null\n".into();
        }
        let eof = heredoc_end(&text);
        let newline = if text.ends_with('\n') { "" } else { "\n" };
        format!(" <<'{eof}'\n{text}{newline}{eof}\n")
    }
}

/// Whether P is an absolute path that stays below the target when it is put
/// after it.
pub(crate) fn safe_target_subpath(p: &str) -> bool {
    p.starts_with('/') && !p.contains('\0') && !p.split('/').any(|c| c == "..")
}

/// A here-document's end mark that is no line of TEXT: EOF, `EOF_1`, ...
fn heredoc_end(text: &str) -> String {
    let mut eof = String::from("EOF");
    let mut n = 1u32;
    while text.lines().any(|l| l == eof) {
        eof = format!("EOF_{n}");
        n += 1;
    }
    eof
}

/// Whether a shell can set K: a letter or _, then letters, digits and _.
fn valid_env_key(k: &str) -> bool {
    !k.starts_with(|c: char| c.is_ascii_digit())
        && !k.is_empty()
        && k.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

/// S for a place inside "..." in a script (a message's `echo "..."`), where
/// `shell_quote`'s quotes would be text and `$` still counts.
pub(crate) fn dq_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '\\' | '"' | '$' | '`') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Marks the steps OUT[FROM..] that nothing marked yet as made on DISKS
/// (`Cmd::on`).
pub(crate) fn mark_on(out: &mut [Cmd], from: usize, disks: &[String]) {
    for c in out.iter_mut().skip(from).filter(|c| c.on.is_empty()) {
        c.on = disks.to_vec();
    }
}

/// `Cmd::on` for the steps a loop pushes, a pass at a time, whatever pass
/// ends early: `next` marks the pass before's and begins one on DISKS,
/// `add` widens it, and `done` marks the last's.
pub(crate) struct OnMark {
    from: usize,
    pub(super) disks: Vec<String>,
}

impl OnMark {
    /// For the steps pushed after the FROM already there.
    pub(crate) fn at(from: usize) -> Self {
        Self {
            from,
            disks: Vec::new(),
        }
    }

    pub(crate) fn next(&mut self, out: &mut [Cmd], disks: Vec<String>) {
        self.done(out);
        self.disks = disks;
    }

    pub(crate) fn add(&mut self, disks: Vec<String>) {
        for d in disks {
            if !self.disks.contains(&d) {
                self.disks.push(d);
            }
        }
    }

    pub(crate) fn done(&mut self, out: &mut [Cmd]) {
        mark_on(out, self.from, &self.disks);
        self.from = out.len();
    }
}

/// BYTES written on DEV from its byte AT.
pub(super) fn write_bytes(dev: &str, at: usize, bytes: &[u8]) -> Cmd {
    let oct: String = bytes.iter().map(|b| format!("\\{b:03o}")).collect();
    Cmd::script(
        "printf \"$1\" | dd of=\"$2\" bs=1 seek=\"$3\" count=\"$4\" conv=notrunc status=none",
        &[oct.as_str(), dev, &at.to_string(), &bytes.len().to_string()],
    )
}
