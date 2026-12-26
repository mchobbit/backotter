//! Every command each writing stage runs, worked out from the layout and
//! the disk mapping before anything is written.  `plan` prints them; the
//! writing stages will run exactly these.
//!
//! Identifiers are the source's (layload.md, "Identity"): partition table
//! and partition GUIDs, md, LUKS, LVM and filesystem UUIDs, labels, and the
//! ZFS pool GUID (vdev GUIDs can't be set).  Features are set on and off as
//! the source had them, never left to the defaults of the tools here.

use super::codes::{Note, NoteCode, Notes, Problem, ProblemCode, Problems};
use super::late::{EXIT_NOT_THERE, Kind, Late, NOT_THERE, STATE};
use super::layout::{Disk, Layout, Part, Table, TableKind, may_mount_btrfs, mounts_btrfs};
use super::lukskeys::{Untabbed, UntabbedKey};
use super::shtools::RUN;
use super::snapshots;
use super::target::Mapping;
use super::{Options, RUN_DIR, Stage, shell_quote};
use crate::json::Value;
use crate::keylink;
use crate::mounts::{last_value, split_options};
use crate::redact::address;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

/// The os-release ids whose GRUB is Debian's (update-grub, and grub-install
/// with Debian's --force-extra-removable).
const DEBIAN_GRUB_IDS: [&str; 11] = [
    "debian",
    "ubuntu",
    "linuxmint",
    "zorin",
    "neon",
    "elementary",
    "anduinos",
    "kali",
    // SparkyLinux 8: Debian 13's grub-efi-amd64 (and shim-signed with
    // grub-efi-amd64-signed when its installer put them in).
    "sparky",
    "peppermint",
    // TUXEDO OS 24.04 (docs/design/tuxedo.md): Ubuntu 24.04's GRUB 2.12.
    "tuxedo",
];

/// Of those, the ones whose GRUB is Ubuntu's, for a dump that has no
/// version of its package (`grub_install_is_ubuntus`).
const UBUNTU_GRUB_IDS: [&str; 7] = [
    "ubuntu",
    "linuxmint",
    "zorin",
    "neon",
    "elementary",
    "anduinos",
    "tuxedo",
];

/// Of those, the ones that install their loader in EFI/ubuntu, not in a
/// directory of their own name (elementary's distinst says so, Mint's
/// grub-install is Ubuntu's: docs/design/elementary.md, sparky.md S4).
const EFI_UBUNTU_IDS: [&str; 2] = ["linuxmint", "elementary"];

/// Directories under EFI/ that an installer names after its system, beside
/// those called by an os-release ID of `osrel::SUPPORTED`
/// (`Builder::others_vendor_dir`).  Not MX's and antiX's: their own
/// os-release says debian, so EFI/MX can be such a "debian"'s own.
const VENDOR_EFI_DIRS: [&str; 3] = ["microsoft", "opensuse", "redhat"];

/// A closer's script, for a device just let go of (an LV, a LUKS mapping,
/// an md array, a pool): udev probes a device when the last writer closes
/// it, and while its worker has it open the device can't be stopped.  So
/// udev is waited for first, and ARGV is tried up to five times, a second
/// apart.
fn settled_loop(argv: &[&str]) -> String {
    let cmd = argv
        .iter()
        .map(|a| shell_quote(a))
        .collect::<Vec<_>>()
        .join(" ");
    format!(
        "i=0; until udevadm settle; {cmd}; do i=$((i + 1)); [ $i -lt 5 ] || exit 1; sleep 1; done"
    )
}

/// A closer of close's (`settled_loop`) that asks first whether what it
/// closes is there: CHECK fails once it's gone (closed by an earlier close, or
/// never made or opened: assemble or format stopped or failed first), and
/// then it ends 0 and says GONE.  So close can run again, and after an
/// early failure (audit r2rerun-1, open-findings-A 2).  What's there and
/// won't close (busy) still fails it, after the same tries.
fn settled_unless_gone(check: &[&str], gone: &str, argv: &[&str]) -> Cmd {
    let check = check
        .iter()
        .map(|a| shell_quote(a))
        .collect::<Vec<_>>()
        .join(" ");
    Cmd::new(&[
        "sh",
        "-c",
        &format!(
            "{check} >/dev/null 2>&1 || {{ echo {}; exit 0; }}; {}",
            shell_quote(gone),
            settled_loop(argv)
        ),
    ])
    // Without udevadm it only doesn't wait, and without CHECK's tool nothing
    // is there to close.
    .may_lack(&["udevadm", "cryptsetup", "vgs", "vgchange", "zpool"])
}

/// spl's hostid (OpenZFS on Linux), which a pool takes when it is created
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
///   there is no spl_hostid to read or set, and the first pool made would
///   carry this system's hostid with a warning.
pub(crate) fn under_hostid(hostid: u64, pre: &[String], cmd: &str, post: &[String]) -> String {
    hostid_script(SPL_HOSTID, SPL_HOSTID_LOCK, hostid, pre, cmd, post)
}

/// `under_hostid` with the parameter file PARAM and the lock LOCK (a test's).
fn hostid_script(
    param: &str,
    lock: &str,
    hostid: u64,
    pre: &[String],
    cmd: &str,
    post: &[String],
) -> String {
    let (p, l) = (shell_quote(param), shell_quote(lock));
    let mut back = format!(
        "[ -z \"$ho\" ] || {{ echo \"$ho\" > {p}; }} 2>/dev/null || echo \"warning: spl_hostid can not be put back to $ho, so a pool made or imported here before a reboot carries the source hostid 0x{hostid:08x}\" >&2"
    );
    for c in post {
        back = format!("{back}; {c}");
    }
    let mut s = format!(
        "ho=; pb() {{ trap \"\" HUP INT TERM; trap - EXIT; {back}; }}; trap pb EXIT; trap \"pb; exit 129\" HUP; trap \"pb; exit 130\" INT; trap \"pb; exit 143\" TERM; \
         if command -v flock >/dev/null 2>&1 && (exec 9>>{l}) 2>/dev/null; then exec 9>>{l}; flock 9; fi; \
         [ -e {p} ] || modprobe -q zfs 2>/dev/null; \
         ho=$(cat {p} 2>/dev/null) && {{ echo {hostid} > {p}; }} 2>/dev/null || {{ ho=; echo \"warning: spl_hostid can not be set to the source hostid 0x{hostid:08x}, so the pool labels carry this system hostid until its first import\" >&2; }}; "
    );
    for c in pre {
        s = format!("{s}{c}; ");
    }
    format!("{s}{cmd} 9>&-; s=$?; pb; exit $s")
}

/// The tools `under_hostid`'s script does without: no lock then, or a
/// warning that this system's hostid stays.
pub(crate) const HOSTID_MAY_LACK: &[&str] = &["flock", "modprobe", "cat"];

/// What a pool made or imported under the source's HOSTID is, in a plan's
/// words.
pub(crate) fn hostid_words(hostid: u64) -> String {
    format!("under the source's hostid 0x{hostid:08x} (its pool label's), so that the labels carry it, as the source's did, not this system's")
}

/// A step of close's after its closers that asks first whether what it
/// sets is there: CHECK fails when it isn't (never made, assemble or the
/// restore stopped or failed first; or its group closed by an earlier
/// close), and then it says GONE and ends 0.  Else ARGV runs once, and its
/// failure is close's, as before (audit review I-1, I-2: LA2's guard for
/// md-lbs and for the LVs' flags).
pub(crate) fn unless_gone(check: &[&str], gone: &str, argv: &[&str]) -> Cmd {
    let q = |v: &[&str]| v.iter().map(|a| shell_quote(a)).collect::<Vec<_>>().join(" ");
    Cmd::new(&[
        "sh",
        "-c",
        &format!(
            "{} >/dev/null 2>&1 || {{ echo {}; exit 0; }}; {}",
            q(check),
            shell_quote(gone),
            q(argv)
        ),
    ])
    // As in settled_unless_gone.
    .may_lack(&["mdadm", "lvs", "lvchange"])
}

/// Takes the physical volume's label off DEV, where one is there (`Undo`).
fn unlabel(dev: &str) -> Cmd {
    unless_gone(
        &["test", "-e", dev],
        &format!("{dev}: not there, no physical volume to take off"),
        &["wipefs", "--all", "--types", "LVM2_member", dev],
    )
}

/// Close's `lvchange --devices DEVICES ... VG/LV` (C: an LV's
/// ACTIVATION_SKIP or read-only flag, set back at close), run only when
/// `lvs` finds VG/LV (`unless_gone`): close run again after its group was
/// closed, or after a stop or failure before the LV was made, ends 0.
pub(crate) fn lv_flag_closer(c: Cmd, devices: &str) -> Cmd {
    let full = c.argv.last().cloned().unwrap_or_default();
    let argv: Vec<&str> = c.argv.iter().map(String::as_str).collect();
    let mut g = unless_gone(
        &lvm_argv("lvs", devices, &[&full]),
        &format!("{full}: not found, no flag to set"),
        &argv,
    );
    g.why = c.why;
    g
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
    let p = shell_quote(&link);
    Cmd::new(&["sh", "-c", &format!("i=0; until udevadm settle; [ -b {p} ]; do i=$((i + 1)); [ $i -lt 30 ] || {{ echo {p}\": no such block device 30 s after zfs create (udev never linked it)\" >&2; exit 1; }}; sleep 1; done")])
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
        let script = self.write.as_ref().is_some_and(|f| *f == Self::script_file());
        self.stdin.as_deref().filter(|_| script)
    }

    /// TEXT run by sh, which reads ARGS as `"$1"`, `"$2"`, `"$@"`.  The way
    /// to write a step that needs a shell: TEXT is fixed, so no value (a
    /// name, a path, an ID) can become part of it, and nothing in it needs
    /// quoting.  The scripts from before it put their values into the text,
    /// where each must be `shell_quote`d as a word and `dq_escape`d inside
    /// "..."; `no_new_hand_quoted_scripts` (commands/tests.rs) counts them.
    pub fn script<S: AsRef<str>>(text: &'static str, args: &[S]) -> Self {
        let mut argv: Vec<String> = ["sh", "-c", text, "sh"].map(str::to_string).to_vec();
        argv.extend(args.iter().map(|a| a.as_ref().to_string()));
        Self {
            argv,
            ..Self::default()
        }
    }

    /// The words of the `mount` command C runs: its argv, or, for one
    /// run by `sh -c '...; exec "$@"' sh mount ...` (load/ostree.rs
    /// `ostree_absent_mount_cmds`), the words after `sh`.  None for any
    /// other command.
    pub fn mount_argv(&self) -> Option<&[String]> {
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
            argv: vec!["rm".into(), "-rf".into(), format!("{RUN_DIR}/keys")],
            why: Some("the key steps are done: bko-holt's own keys go before anything runs from the restored system, each file zeroed first, by bko-holt itself (under --json, bko-rescue wipes its own on keys_done)".into()),
            wipes_keys: true,
            ..Self::default()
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
        let mut out = String::new();
        if let Some(w) = &self.why {
            for l in w.lines() {
                out += &format!("# {l}\n");
            }
        }
        if let Some((dev, content)) = &self.check {
            return out + &super::readback::line(dev, content);
        }
        if self.is_note() {
            return out;
        }
        let line = match &self.write {
            Some(p) => format!("cat > {}", shell_quote(p)),
            None if self.env.iter().all(|(k, _)| valid_env_key(k)) => self
                .env
                .iter()
                .map(|(k, v)| format!("{k}={}", shell_quote(v)))
                .chain(self.shown_argv().iter().map(|a| shell_quote(a)))
                .collect::<Vec<_>>()
                .join(" "),
            None => std::iter::once("env".to_string())
                .chain(
                    self.env
                        .iter()
                        .filter(|(k, _)| !k.is_empty() && !k.contains('='))
                        .map(|(k, v)| shell_quote(&format!("{k}={v}"))),
                )
                .chain(self.shown_argv().iter().map(|a| shell_quote(a)))
                .collect::<Vec<_>>()
                .join(" "),
        };
        match &self.shown_stdin() {
            // An empty standard input (not the terminal's: mkfs -F pcfs
            // then asks nothing) for a command, not a file to write.
            Some(s) if s.is_empty() && self.write.is_none() => {
                out += &format!("{line} </dev/null\n");
            }
            Some(s) => {
                let mut eof = String::from("EOF");
                let mut n = 1u32;
                while s.lines().any(|l| l == eof) {
                    eof = format!("EOF_{n}");
                    n += 1;
                }
                out += &format!("{line} <<'{eof}'\n{s}");
                if !s.ends_with('\n') {
                    out.push('\n');
                }
                out += &format!("{eof}\n");
            }
            None => out += &format!("{line}\n"),
        }
        out
    }
}

/// CMDS with ENV (an sftp repository's variables, crate::sftp, or
/// --repo-file's, crate::repofile, and the thread cap's, archcap.rs) added to each step that runs the archiver
/// (`Cmd::archiver`): the restore, its msdosfs wrapper and `restore
/// --help` check, the shared snapshots' and the raw images' scripts.  Every
/// step knows REPO, the address, if that may hold a password (`Cmd::repo`).
fn with_repo_env(mut cmds: Vec<Cmd>, env: &[(String, String)], repo: &str) -> Vec<Cmd> {
    for c in cmds.iter_mut().filter(|c| c.archiver) {
        c.env.extend(env.iter().cloned());
    }
    if address::shown(repo) != repo {
        for c in &mut cmds {
            c.repo = Some(repo.to_string());
        }
    }
    cmds
}

pub(crate) fn safe_target_subpath(p: &str) -> bool {
    p.starts_with('/') && !p.contains('\0') && !p.split('/').any(|c| c == "..")
}

/// Whether crypttab's key field names a file the restore brings back: an
/// absolute path in the restored tree, not systemd's path:device form, a
/// raw key device or a USB stick under /dev, or /proc, /sys or /run.
pub(crate) fn restorable_key_file(k: &str) -> bool {
    !k.contains(':')
        && safe_target_subpath(k)
        && !["/dev/", "/proc/", "/sys/", "/run/"]
            .iter()
            .any(|d| k.starts_with(d))
}

/// The plan problem for a LUKS container whose key file the restore can't
/// bring back and no --key-file covers.
fn needs_key_file(open_as: &str, k: &str) -> Problem {
    let text = format!(
        "{open_as}: crypttab's key {k:?} isn't a file the restore brings back (it's on another device, or not a path in the restored tree): give --key-file {open_as}=FILE"
    );
    Problem::new(ProblemCode::KeyFileUnrestorable, text)
        .with("name", open_as)
        .with("key_file", k)
}

/// The plan problem for a LUKS container whose crypttab key file K the dump
/// found behind a link the restore can't make a keyslot of (WHY:
/// `keylink::Link::refusal`) and no --key-file covers.
fn needs_key_file_link(open_as: &str, k: &str, why: &str) -> Problem {
    let text = format!(
        "{open_as}: crypttab's key file {why}: the restore can't add a keyslot of it: give --key-file {open_as}=FILE"
    );
    Problem::new(ProblemCode::KeyFileUnrestorable, text)
        .with("name", open_as)
        .with("key_file", k)
}

/// Why crypttab's entry E's key file K, a path the restore brings back,
/// still can't get a keyslot: the dump found a link on its path to
/// something that isn't a regular file it restores (crate::keylink).
/// None for any other entry, and for a dump made before the record
/// existed (2026-12-20): the boot stage's step checks it then.
pub(crate) fn key_file_link_refusal(e: &Value, k: &str) -> Option<String> {
    if !restorable_key_file(k) {
        return None;
    }
    keylink::Link::recorded(e).and_then(|l| l.refusal(k))
}

/// The boot stage's removal of OPEN_AS's temporary key TMP from UNDER,
/// which can run again (a boot stage tried again before its key steps all
/// ran): while TMP still opens UNDER, its keyslot is removed.  With TMP
/// gone (a reboot cleared `RUN_DIR` before the stage ran again) nothing is
/// removed, as before, and the exit status is still 0, but a `warning:`
/// on stderr (the step `warns`, so the terminal has it) says a keyslot of
/// a key nobody has may be left, and how to find and remove it by hand
/// without removing the restored key file K's keyslot (under the target
/// T, read with SLICE, crypttab's keyfile-offset/size as cryptsetup
/// options), a token's, or the last keyslot a key the user has opens.
fn temp_key_removal(tmp: &str, open_as: &str, under: &str, t: &str, k: &str, slice: &str) -> String {
    let (x, u) = (shell_quote(tmp), shell_quote(under));
    let gone = shell_quote(&temp_key_gone_text(tmp, open_as, under, t, k, slice));
    format!(
        "if [ -e {x} ]; then {{ {}; }}; else echo {gone} >&2; fi",
        luks_key_test(&x, &u, &format!("cryptsetup luksRemoveKey {u} {x}"), ":"),
    )
}

/// What follows `||` after the luksAddKey of a boot key step with
/// --key-file GIVEN (the restored key file K's keyslot, for OPEN_AS on
/// UNDER): the step ends with luksAddKey's status, nothing after it
/// running on a keyslot that isn't there.  GIVEN's key not opening UNDER
/// (the plain mixed case: a format stage without --key-file, its
/// temporary key TMP the only keyslot) is said in words, not by
/// cryptsetup's "No key available" alone: which key, that no keyslot
/// changed, TMP's keyslot kept while the run has it, what to do.  A
/// luksAddKey failing for another reason (crypttab's keyslot N taken):
/// cryptsetup's own word alone.
pub(crate) fn given_add_failed(given: &str, under: &str, open_as: &str, k: &str, tmp: Option<&str>) -> String {
    let (g, u) = (shell_quote(given), shell_quote(under));
    let no_open = shell_quote(&format!(
        "{open_as}: --key-file's key does not open {under}, so no keyslot of the restored key file {k} was added and none removed. Give --key-file {open_as}=FILE with a key that opens {under}, or run the boot stage again without --key-file, before rebooting"
    ));
    let still_tmp = match tmp {
        Some(x) => format!(
            "[ -e {} ] && echo {} >&2; ",
            shell_quote(x),
            shell_quote(&format!(
                "{open_as}: the temporary key {x}'s keyslot on {under} (a format stage without --key-file made {under} with it) stays, and opens it while this run has the key: the boot stage without --key-file adds the restored key file's keyslot with it"
            ))
        ),
        None => String::new(),
    };
    format!("{{ ak=$?; cryptsetup open --test-passphrase --key-file={g} {u} 2>/dev/null || {{ echo {no_open} >&2; {still_tmp}}}; exit \"$ak\"; }}")
}

/// The boot stage's --key-file key step (`keylink::Kept::Given`): removal
/// of the temporary key TMP (`RUN_DIR/keys/NAME`) that a format stage run
/// without --key-file made OPEN_AS with (luks), once the step has shown
/// that KEEP (what KEEP_TEST, a `cryptsetup open --test-passphrase`
/// command, tests: the restored key file it has just put in place, or
/// --key-file's key) opens UNDER.  Without it the restored container kept
/// one keyslot more than the source's, of a random key nobody has.
///
/// Only while TMP is there and still opens UNDER: a format stage with
/// --key-file made none (HoltTest1, BackShot1), and with TMP gone (a
/// reboot cleared `RUN_DIR`, and every mark of the format stage with it)
/// nothing knowable says one was made, so a missing TMP is silent, unlike
/// `temp_key_removal`'s, and no cryptsetup command runs then (the step's
/// plan text says to check luksDump after a reboot).  Only when GIVEN
/// (--key-file, shell-quoted) does not hold TMP's bytes, as `cmp -s` says
/// by its exit 1: with TMP's bytes (the temporary key given back as
/// --key-file) that keyslot is --key-file's key's too, and KEEP_TEST
/// (--key-file's key, when it is KEEP) would pass through that very
/// keyslot.  Any other cmp status (no cmp, a file it can't read) proves
/// nothing: the keyslot stays, and a `warning:` says so.
/// KEEP_TEST runs right before luksRemoveKey, so the removal never
/// rests on a step before it having worked (a luksAddKey that failed):
/// with KEEP not opening UNDER then, TMP's keyslot stays and, with
/// FAIL_UNPROVEN, the step fails, saying no keyslot was removed; without
/// it (a key file the step refused, where only --key-file's key is
/// tested), a `warning:` says so and the step goes on.  A random key
/// shares no keyslot with another key, and luksRemoveKey removes only the
/// keyslot TMP opens; after it, KEEP must still open UNDER, and with
/// GIVEN_TOO so must GIVEN if it did before, else the step fails, saying
/// so.
#[allow(clippy::too_many_arguments)]
pub(crate) fn given_temp_key_removal(
    tmp: &str,
    given: &str,
    under: &str,
    open_as: &str,
    keep: &str,
    keep_test: &str,
    given_too: bool,
    fail_unproven: bool,
) -> String {
    let (x, u) = (shell_quote(tmp), shell_quote(under));
    let lost = |what: &str| {
        shell_quote(&format!(
            "{open_as}: the temporary key {tmp}'s keyslot on {under} was removed (a format stage without --key-file made {under} with it), but then {what} no longer opened {under}. Before rebooting, see which keys open it: cryptsetup luksDump {under} lists the keyslots, and cryptsetup open --test-passphrase --key-slot=N --key-file=FILE {under} shows whether FILE opens keyslot N"
        ))
    };
    let unproven = if fail_unproven {
        format!(
            "echo {} >&2; exit 1",
            shell_quote(&format!(
                "{open_as}: {keep} does not open {under}, so no keyslot was removed: the temporary key {tmp}'s keyslot on {under} (a format stage without --key-file made {under} with it) stays. See which keys open it: cryptsetup luksDump {under} lists the keyslots, and cryptsetup open --test-passphrase --key-slot=N --key-file=FILE {under} shows whether FILE opens keyslot N"
            ))
        )
    } else {
        format!(
            "echo {} >&2",
            shell_quote(&format!(
                "warning: {open_as}: {keep} does not open {under}, so the temporary key {tmp}'s keyslot on {under} (a format stage without --key-file made {under} with it) stays, and holds a random key nobody has. Once a key you have opens {under}, remove it: cryptsetup luksRemoveKey {under} {tmp} while this run has the key, else (a reboot since) find its keyslot with cryptsetup luksDump {under} and remove it with cryptsetup luksKillSlot {under} N"
            ))
        )
    };
    let (before, after) = if given_too {
        (
            format!("if cryptsetup open --test-passphrase --key-file={given} {u} 2>/dev/null; then g=1; else g=; fi; "),
            format!(
                "; [ -z \"$g\" ] || cryptsetup open --test-passphrase --key-file={given} {u} 2>/dev/null || {{ echo {} >&2; exit 1; }}",
                lost("--key-file's key")
            ),
        )
    } else {
        (String::new(), String::new())
    };
    let remove = format!(
        "{before}if {keep_test} 2>/dev/null; then cryptsetup luksRemoveKey {u} {x} || exit; {keep_test} 2>/dev/null || {{ echo {} >&2; exit 1; }}{after}; else {unproven}; fi",
        lost(keep)
    );
    // cmp's 1 alone says the two differ: 0 is the temporary key given back,
    // and any other status (no cmp, a file it can't read) proves nothing,
    // so the keyslot stays, with a `warning:` (KEEP_TEST would pass
    // through that very keyslot, and luksRemoveKey remove it).
    let (no_cmp, no_cmp_end) = (
        shell_quote(&format!("warning: {open_as}: cmp could not compare --key-file's key with the temporary key {tmp} (exit ")),
        shell_quote(&format!(
            "), so the temporary key's keyslot on {under} (a format stage without --key-file made {under} with it) stays: it may be --key-file's key's keyslot too. If --key-file's key is not a copy of {tmp}, remove it: cryptsetup luksRemoveKey {under} {tmp} while this run has the key, else (a reboot since) find its keyslot with cryptsetup luksDump {under} and remove it with cryptsetup luksKillSlot {under} N. Never remove the last keyslot a key you have opens."
        )),
    );
    format!(
        "if [ -e {x} ]; then cmp -s {given} {x}; cs=$?; if [ \"$cs\" -eq 1 ]; then {}; elif [ \"$cs\" -ne 0 ]; then echo {no_cmp}\"$cs\"{no_cmp_end} >&2; fi; fi",
        luks_key_test(&x, &u, &remove, ":")
    )
}

/// `temp_key_removal`'s warning when the temporary key TMP is gone: one
/// line, so the terminal shows it whole.  It names the restored key file
/// K (T/K from the rescue system, with crypttab's slice SLICE) and says
/// to keep its keyslot: the restored boot unlocks UNDER with it (GRUB's
/// cryptodisk and the encrypt hook too), and a test with the passphrase
/// alone would take it for the leftover one.  Keyslots a LUKS2 token
/// names (systemd-cryptenroll's TPM2 or FIDO2, clevis), enrolled after
/// the restore, no such test opens: kept too.
pub(crate) fn temp_key_gone_text(tmp: &str, open_as: &str, under: &str, t: &str, k: &str, slice: &str) -> String {
    let at = shell_quote(&format!("{}{k}", t.trim_end_matches('/')));
    format!(
        "warning: {open_as}: the temporary key {tmp} is gone (most likely a reboot cleared {RUN_DIR} before the boot stage ran again), so its keyslot on {under}, if one is left, was not removed, and holds a random key nobody has. To find it: cryptsetup luksDump {under} lists the keyslots; cryptsetup open --test-passphrase --key-slot=N {under} shows whether your passphrase opens keyslot N, and cryptsetup open --test-passphrase --key-slot=N --key-file={at}{slice} {under} whether the restored key file {k} does ({at} from the rescue system while the restored system is mounted at {t}; {k} in the restored system itself). Keep the keyslot of the restored key file: the restored system unlocks {under} with it. Keep, too, every keyslot the Tokens section of luksDump names (systemd-tpm2, systemd-fido2, clevis), which neither test opens. Remove a keyslot that none of these opens with cryptsetup luksKillSlot {under} N, giving a key that opens another keyslot (the passphrase it asks for, or --key-file=FILE). Never remove the last keyslot a key you have opens."
    )
}

/// A boot key step's test of KEY (a shell-quoted key file, its slice
/// options after it) on the LUKS device U, then by cryptsetup's exit
/// status: 0 (a keyslot takes KEY) runs OPENS, 2 (none does: "No key
/// available") runs NOT, and anything else (no memory for argon2, a lock,
/// a key file that can't be read) fails the step with that status, so no
/// keyslot is added twice and none is left behind without a word.
pub(crate) fn luks_key_test(key: &str, u: &str, opens: &str, not: &str) -> String {
    format!(
        "cryptsetup open --test-passphrase --key-file={key} {u} 2>/dev/null; s=$?; case $s in 0) {opens} ;; 2) {not} ;; *) echo \"cryptsetup open --test-passphrase on {}: exit $s\" >&2; exit $s ;; esac",
        u.replace(['"', '\\', '`', '$', '\''], "")
    )
}

/// `luks_key_test` asking keyslot SLOT alone (crypttab's `key-slot=`):
/// cryptsetup exits 1 ("No usable keyslot is available") when that keyslot
/// is empty and 2 when it holds another key, and either runs NOT: a key
/// that opens only another keyslot still gets one in SLOT.
pub(crate) fn luks_key_test_slot(key: &str, slot: u64, u: &str, opens: &str, not: &str) -> String {
    format!(
        "cryptsetup open --test-passphrase --key-slot={slot} --key-file={key} {u} 2>/dev/null; s=$?; case $s in 0) {opens} ;; 1|2) {not} ;; *) echo \"cryptsetup open --test-passphrase --key-slot={slot} on {}: exit $s\" >&2; exit $s ;; esac",
        u.replace(['"', '\\', '`', '$', '\''], "")
    )
}

/// crypttab's `key-slot=N` (or Debian's spelling, `keyslot=N`) in the line
/// E: cryptsetup then tries keyslot N alone at boot, so the key crypttab
/// opens the container with must be made in that keyslot (crypto-5).
/// Ok(None) when E has none; Err(N) when N isn't a keyslot a LUKS VERSION
/// header has (8 in LUKS1, 32 in LUKS2), which load leaves as it was.
pub(crate) fn crypttab_key_slot(e: &Value, version: &str) -> Result<Option<u64>, String> {
    let opts: Vec<&str> = match e.get("options") {
        Some(Value::Arr(a)) => a.iter().filter_map(Value::as_str).collect(),
        Some(Value::Str(o)) => o.split(',').collect(),
        _ => Vec::new(),
    };
    let Some(v) = opts.iter().find_map(|o| {
        o.trim()
            .split_once('=')
            .filter(|(n, _)| matches!(*n, "key-slot" | "keyslot"))
            .map(|(_, v)| v)
    }) else {
        return Ok(None);
    };
    let max = if version == "1" { 8 } else { 32 };
    match v.parse::<u64>() {
        Ok(n) if n < max => Ok(Some(n)),
        _ => Err(v.to_string()),
    }
}

/// The keyslots other than PINNED, lowest first: where the keys go that
/// aren't the one crypttab's `key-slot=` names (luksFormat's key takes
/// the first: crate::keylink's text names it).
pub(crate) fn other_keyslots(pinned: u64) -> impl Iterator<Item = u64> {
    (0..).filter(move |&s| s != pinned)
}

/// What load does with the key file mkinitcpio's encrypt hook opens a
/// container with (`Builder::encrypt_hook_key`).
pub(crate) enum HookKey {
    /// Its keyslot is added (the file's path in the restored tree).
    Add(String),
    /// None is, and the plan says why.
    Note(String),
    /// None is for the file (its path in the restored tree), and the plan
    /// says why: the dump tried dracut's key file on the container and it
    /// didn't open it, or the answer isn't known.  No record of key files
    /// (`content.key_files`) stands in for that answer
    /// (`Builder::untabbed_key`).
    Refused(String, String),
}

/// LUKS2's persistent activation flags (the header's `config.flags`, as
/// cryptsetup's `persistent_flags` table spells them) and the `cryptsetup
/// open` option that asks for each.  `no-journal` (dm-integrity's) isn't
/// here: load makes no integrity device, and refuses it.
pub(crate) const LUKS2_PERSISTENT_FLAGS: &[(&str, &str)] = &[
    ("allow-discards", "--allow-discards"),
    ("same-cpu-crypt", "--perf-same_cpu_crypt"),
    ("submit-from-crypt-cpus", "--perf-submit_from_crypt_cpus"),
    ("no-read-workqueue", "--perf-no_read_workqueue"),
    ("no-write-workqueue", "--perf-no_write_workqueue"),
    ("high_priority", "--perf-high_priority"),
];

/// The `cryptsetup open` options that make a restored LUKS2 header carry
/// the LUKS2 content C's persistent flags (`config_flags`): `--persistent`
/// and one option per flag, in the dump's order; empty when it has none
/// (or none is recorded).  Err names each flag bko-holt can't set (one it
/// doesn't know, or not a string), so that nothing is silently dropped.
pub(crate) fn luks2_persistent_options(c: &Value) -> Result<Vec<String>, String> {
    let flags = match c.get("config_flags") {
        None | Some(Value::Null) => return Ok(vec![]),
        Some(Value::Arr(f)) => f,
        Some(v) => return Err(format!("config_flags {} isn't a list", v.compact())),
    };
    let mut opts: Vec<String> = Vec::new();
    let mut bad = Vec::new();
    for f in flags {
        match f
            .as_str()
            .and_then(|f| LUKS2_PERSISTENT_FLAGS.iter().find(|(n, _)| *n == f))
        {
            Some((_, o)) => {
                if !opts.iter().any(|x| x == o) {
                    opts.push((*o).to_string());
                }
            }
            None => bad.push(f.compact()),
        }
    }
    if !bad.is_empty() {
        return Err(format!(
            "persistent flag{} {} bko-holt can't set (it sets {})",
            if bad.len() == 1 { "" } else { "s" },
            bad.join(", "),
            LUKS2_PERSISTENT_FLAGS
                .iter()
                .map(|(n, _)| *n)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if !opts.is_empty() {
        opts.insert(0, "--persistent".into());
    }
    Ok(opts)
}

/// What a dump that couldn't read a LUKS2 header's metadata doesn't know of
/// the container (`luks_unread`'s and `luks_defaults`' words).  Its UUID,
/// label and subsystem are in the binary header, which was read; its data
/// offset and sector size come from the opened container
/// (luksunread.rs, `geometry`), or it isn't made.
const LUKS2_UNREAD_LOST: &str = "cipher, key size, keyslot cost (PBKDF), tokens and persistent options (such as allow-discards)";

/// The file name of a container's temporary key under `RUN_DIR/keys`, the
/// same in the format and the boot stage; None for a name that can't be one.
pub(crate) fn temp_key_name(open_as: &str) -> Option<String> {
    let n = open_as.replace('/', "_");
    (!n.is_empty() && !matches!(n.as_str(), "." | "..") && !n.contains('\0')).then_some(n)
}

/// Where load mounts the top level (subvolid 5) of the btrfs UUID:
/// `RUN_DIR/btrfs/UUID`, the UUID made one file-name word by
/// `other::safe_run_token`.  A real fsid stays as it is; a layout's `/` or
/// `..` can't take the mount out of `RUN_DIR/btrfs` (ext-audit 002).  Every
/// stage's TOP comes from here, so the format, restore and boot stages
/// agree on it.
pub(crate) fn btrfs_top(uuid: &str) -> String {
    format!(
        "{RUN_DIR}/btrfs/{}",
        crate::other::safe_run_token(uuid, "fs")
    )
}

/// A subvolume the plan makes: what it is a snapshot of, and the
/// directories in it, by their path there, where one is nested (Some: its
/// path) and on the way to one (None).  A snapshot starts with those its
/// origin has by then, but btrfs takes nothing nested along: in its place
/// is an empty directory, in which nothing can be made.
struct MadeSub {
    origin: Option<String>,
    dirs: BTreeMap<String, Option<String>>,
}

/// The subvolumes made so far, by path.
#[derive(Default)]
struct Nesting(BTreeMap<String, MadeSub>);

/// What is in the way of a subvolume that goes in HOLDER, a snapshot of
/// ORIGIN: the paths of those directories in HOLDER, deepest first, each with
/// what is nested there in ORIGIN, or None on the way to one.
struct InWay {
    holder: String,
    origin: Option<String>,
    dirs: Vec<(String, Option<String>)>,
}

impl InWay {
    /// Their removal, for PATH: rmdir, only what is empty.  AT: where a path
    /// is now.
    fn rmdir(&self, path: &str, at: impl Fn(&str) -> String) -> Option<Cmd> {
        let InWay {
            holder,
            origin,
            dirs,
        } = self;
        if dirs.is_empty() {
            return None;
        }
        let place = dirs
            .iter()
            .find_map(|(_, nested)| nested.as_ref())
            .map_or("there".into(), |n| format!("where {n} is nested"));
        let mut rmdir = Cmd::new(&["rmdir"]).why(format!(
            "{holder}, a snapshot of {}, has an empty directory {place}: {path} is made in its place",
            origin.as_deref().unwrap_or_default()
        ));
        // In HOLDER itself: a subvolume made early that goes there has a
        // temporary name yet, which AT would give for its path.
        rmdir
            .argv
            .extend(dirs.iter().map(|(d, _)| format!("{}/{d}", at(holder))));
        Some(rmdir)
    }
}

impl Nesting {
    fn made(&mut self, path: &str, origin: Option<String>) {
        let from = origin.as_ref().and_then(|o| self.0.get(o));
        let mut dirs = from.map(|m| m.dirs.clone()).unwrap_or_default();
        // Made in its own origin, it isn't in itself.
        dirs.retain(|_, nested| nested.as_deref() != Some(path));
        self.0.insert(path.into(), MadeSub { origin, dirs });
    }

    /// The commands that make room for PATH in its place: the directory it
    /// is in, and in a snapshot the removal (rmdir: only what is empty) of
    /// such an empty directory in its way.  That one is where PATH goes
    /// (transactional-update's /etc in each slot), or below there, with the
    /// directories down to it, or above, where a real one is made instead.
    /// AT: where a path is now, under TOP.
    fn place(&mut self, path: &str, top: &str, at: impl Fn(&str) -> String) -> Vec<Cmd> {
        let mut cmds = Vec::new();
        if let Some((parent, _)) = at(path).rsplit_once('/') {
            if parent != top {
                cmds.push(Cmd::new(&["mkdir", "-p", parent]));
            }
        }
        let Some(way) = self.in_way(path, true) else {
            return cmds;
        };
        if let Some(rmdir) = way.rmdir(path, at) {
            let above = way.holder.len() + 1 + way.dirs[0].0.len() < path.len();
            cmds.insert(if above { 0 } else { cmds.len() }, rmdir);
        }
        cmds
    }

    /// What is in the way of PATH, and goes.  NOW: PATH is made there next; if
    /// not (a shared snapshot's, which the restore stage makes), what is in its
    /// very place stays till then.
    fn in_way(&mut self, path: &str, now: bool) -> Option<InWay> {
        let holder = self.0.iter_mut();
        let holder = holder.filter(|(h, _)| path.starts_with(&format!("{h}/")));
        let (holder, made) = holder.max_by_key(|(h, _)| h.len())?;
        let rest = &path[holder.len() + 1..];
        // Deepest first.
        let way: Vec<(String, Option<String>)> = made
            .dirs
            .iter()
            .rev()
            .filter(|(d, nested)| {
                (now && *d == rest)
                    || d.starts_with(&format!("{rest}/"))
                    || (nested.is_some() && rest.starts_with(&format!("{d}/")))
            })
            .map(|(d, nested)| (d.clone(), nested.clone()))
            .collect();
        made.dirs.retain(|d, _| !way.iter().any(|(w, _)| w == d));
        if now {
            for (i, _) in rest.match_indices('/') {
                made.dirs.entry(rest[..i].into()).or_insert(None);
            }
            made.dirs.insert(rest.into(), Some(path.into()));
        }
        Some(InWay {
            holder: holder.clone(),
            origin: made.origin.clone(),
            dirs: way,
        })
    }
}

fn valid_env_key(k: &str) -> bool {
    let mut b = k.bytes();
    b.next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
        && b.all(|c| c.is_ascii_alphanumeric() || c == b'_')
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

/// What prints a message in a script, with VALUES in it (`dq_escape`d):
/// echo, or printf where one has a backslash, which dash's echo reads into
/// (`\c` ends the message there).
pub(crate) fn echo_for(values: &[&str]) -> &'static str {
    if values.iter().any(|v| v.contains('\\')) {
        "printf '%s\\n'"
    } else {
        "echo"
    }
}

/// One question a person answers for a key (holt-json.md, the plan's
/// `keys`): a LUKS container, a kept LUKS2 header, a GELI provider (and its
/// key slot 1), a softraid CRYPTO volume, as the builders meet them.  ZFS's
/// encryption roots are the layout's datasets (jsonout.rs reads them).
#[derive(Debug, Clone, PartialEq)]
pub struct KeyAsk {
    /// luks, `luks_kept_header`, geli, softraid.
    pub kind: &'static str,
    /// The group it is asked in: the first name of the containers the
    /// source unlocked with one passphrase (crypttab's
    /// `keyscript=decrypt_keyctl` with one key name), else its own first.
    pub group: String,
    /// Each NAME `--key-file NAME=FILE` takes for it, the one the plan's
    /// messages name first.
    pub names: Vec<String>,
    /// The source devices it sits on.
    pub devices: Vec<String>,
    /// The source devices it gives (the LUKS mapping, the GELI provider,
    /// the softraid volume): a mount on them, or above them, is under it.
    pub provides: Vec<String>,
    /// passphrase, `old_passphrase`, temporary, `key_file_elsewhere`.
    pub unlock: &'static str,
    /// A --key-file covers it.
    pub given: bool,
    /// What the tool takes and the restored system's prompt takes back.
    pub min_bytes: u64,
    pub max_bytes: u64,
}

pub struct Built {
    pub stages: Vec<(Stage, Vec<Cmd>)>,
    pub problems: Vec<String>,
    pub notes: Vec<String>,
    /// The coded ones among them (codes.rs), each with its text as it is
    /// in `problems` or `notes`: `coded_problems` and `coded_notes` put them
    /// in their places.
    pub codes: Vec<Problem>,
    pub note_codes: Vec<Note>,
    /// What the stages make, for `status` to look for: assemble's device
    /// nodes and pools, format's filesystems (node, type, UUID) and ZFS
    /// datasets, and mount's mount points.
    pub made: Vec<(String, String)>,
    /// The thin snapshots, in `made` too: the restore stage makes them, or
    /// nothing does without --repo, never assemble.
    pub thin_snapshots: Vec<super::rawvol::ThinSnapshot>,
    pub pools: Vec<String>,
    pub filesystems: Vec<(String, String, Option<String>)>,
    pub datasets: Vec<String>,
    pub mount_points: Vec<String>,
    /// Those of them that the restore stage mounts, not the mount stage:
    /// mounted snapshots, which it makes (docs/design/btrfs-snapshots.md).
    pub mounted_later: Vec<String>,
    /// The keys it asks for (`KeyAsk`), in the order it meets them.
    pub keys: Vec<KeyAsk>,
    /// The open stage's steps (load/open.rs): what assemble makes, opened
    /// again.  Not among `stages`, so neither the text plan nor
    /// `plan_sha256` has them.
    pub open: Vec<Cmd>,
    /// What takes down again what assemble makes, in the order it makes it.
    pub undo: Vec<Undo>,
    /// The containers assemble clears before it writes their kept headers
    /// back (load/keptwipe.rs).
    pub kept: Vec<super::keptwipe::KeptWipe>,
    /// Source devices of a ZFS pool's replacing or spare vdev that aren't
    /// made as they were (`one_of`): a replace's old device (nothing made),
    /// a spare that was in use (a spare again).  Close's check of the
    /// labels doesn't look for the pool's GUID on them.
    pub zfs_set_aside: Vec<String>,
    /// The devices among those of an exported pool that has an imported
    /// pool's name but another GUID (an earlier install's rpool, or a
    /// real pool of that name): nothing restores it.  The plan refuses
    /// where a target this run wipes holds its label right now
    /// (load/unbacked.rs `stale_pool_problems`, audit list A entry 6).
    pub zfs_stale: Vec<super::unbacked::StalePool>,
    /// Source devices of md arrays' members the kernel had marked faulty
    /// and out of the array: left out of the create (`md`), so nothing is
    /// made on them.  Close's md-lbs and its check of the signatures skip
    /// them (audit cmds-1).
    pub md_left_out: Vec<String>,
    /// The filesystems format makes anew that were mounted nowhere when the
    /// dump was made, or outside the own tree that is the backup, on the
    /// system's disk (load/unbacked.rs `unbacked_note`), or that another
    /// mount hid (load/covered.rs `covered_notes`), so that no backup has
    /// their files, or not all.  The plan checks whether a target holds one
    /// as the dump found it (`only_copy_problems`).
    pub unbacked: Vec<super::unbacked::Unbacked>,
    /// The containers (source names) the dump found closed, which load
    /// makes nothing on (load/unbacked.rs `closed_container`: crypto-1's
    /// LUKS, an md member of no running array).  The plan checks whether a
    /// target the partition stage wipes holds one as the dump found it
    /// (`only_copy_problems`).  Those beside an own tree are in `unbacked`
    /// (load/apart.rs).
    pub closed: Vec<String>,
    /// The source devices that steps name and that have none here
    /// (`nowhere_problem`), a problem of theirs or not.
    pub(crate) nowhere: Vec<String>,
    /// The options the restore stage gives the archiver's `restore`
    /// (`note_restore_options`); empty when it doesn't run it.  The plan
    /// asks the archiver whether it knows them (`archiver_lacks`).
    pub(crate) restore_options: Vec<String>,
    /// The file systems that the live system can't fit by the dump's figures
    /// (load/space.rs): the plan asks the backup, and refuses where that says
    /// so too.
    pub(crate) space: Vec<super::space::Doubt>,
}

/// What takes down one thing that assemble makes, for a run of it over an
/// earlier attempt that stopped (exec.rs, `undo_assemble`).
#[derive(Debug, Clone)]
pub struct Undo {
    /// Where that is there while it's open: its nodes, or a pool's name.
    pub nodes: Vec<String>,
    pub close: Cmd,
    /// A volume group's: its physical volumes' labels go, as pvcreate takes
    /// none that is in a group, open or not.
    pub wipe: Vec<Cmd>,
}

impl Built {
    pub fn stage(&self, s: Stage) -> &[Cmd] {
        if s == Stage::Open {
            return &self.open;
        }
        self.stages
            .iter()
            .find(|(st, _)| *st == s)
            .map_or(&[], |(_, c)| c.as_slice())
    }

    /// Whether stage S makes something anew on source disk SRC (`Cmd::on`)
    /// that holds nothing then: not an md array, which holds what it held.
    pub(crate) fn empties(&self, s: Stage, src: &str) -> bool {
        self.stage(s).iter().any(|c| {
            let makes = !c.is_note() && c.check.is_none();
            let array = s == Stage::Assemble && c.argv.first().is_some_and(|p| p == "mdadm");
            makes && !array && (c.on.is_empty() || c.on.iter().any(|d| d == src))
        })
    }

    /// The problems in their order, each with its code (`other` where its
    /// site has none yet).
    pub fn coded_problems(&self) -> Problems {
        self.problems
            .iter()
            .map(|t| {
                self.codes
                    .iter()
                    .find(|p| p.text == *t)
                    .cloned()
                    .unwrap_or_else(|| t.into())
            })
            .collect()
    }

    /// The notes, as `coded_problems`.
    pub fn coded_notes(&self) -> Notes {
        self.notes
            .iter()
            .map(|t| {
                self.note_codes
                    .iter()
                    .find(|n| n.text == *t)
                    .cloned()
                    .unwrap_or_else(|| t.into())
            })
            .collect()
    }
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_string)
}

/// Whether two entries of a dump's ESP file list (`esp_inventory`) are byte
/// copies of each other, as its `same_as` says (the first copy found):
/// either names the other, or both name a third; paths matched without
/// case, as FAT does.
fn esp_entries_same(a: &Value, b: &Value) -> bool {
    let names = |x: &Value, y: &Value| {
        s(x, "same_as")
            .zip(s(y, "path"))
            .is_some_and(|(x, y)| x.eq_ignore_ascii_case(&y))
    };
    names(a, b)
        || names(b, a)
        || s(a, "same_as")
            .zip(s(b, "same_as"))
            .is_some_and(|(x, y)| x.eq_ignore_ascii_case(&y))
}

/// The directory under EFI/ (not EFI/BOOT) a loader's path F names
/// ("debian" of `\EFI\debian\shimx64.efi`), as the source spells it
/// (BigLinux's EFI/BigLinux): FAT ignores case, but the plan says what
/// the installer did.
fn efi_dir_of(f: &str) -> Option<String> {
    let parts: Vec<&str> = f.split(['\\', '/']).filter(|p| !p.is_empty()).collect();
    (parts.len() >= 3
        && parts[0].eq_ignore_ascii_case("EFI")
        && !parts[1].eq_ignore_ascii_case("BOOT"))
    .then(|| parts[1].to_string())
}

/// Whether FILES, an ESP's file list in the dump, has a file under EFI/DIR
/// whose path ends in END (lower case).
fn dir_has(files: &[Value], dir: &str, end: &str) -> bool {
    files.iter().filter_map(|f| s(f, "path")).any(|p| {
        p.to_ascii_lowercase().ends_with(end)
            && efi_dir_of(&p).is_some_and(|d| d.eq_ignore_ascii_case(dir))
    })
}

/// What to do when this system, its directory EFI/OWN, doesn't start.
fn own_first_fix(own: &str) -> String {
    format!("choose EFI/{own}'s entry in the firmware's boot menu and put it first (efibootmgr --bootorder), or make one (efibootmgr --create --loader)")
}

/// Whose loader a boot entry starts (`Builder::loader_of`).
enum Loader<'a> {
    /// This system's.
    Own,
    /// The one in this directory under EFI/, another system's, on this ESP.
    Other(String, &'a Value),
    /// Nobody's that the dump shows.
    Unknown,
}

/// Of FOUND (directories under EFI/, each with its shim or GRUB files, as
/// `Builder::esp_loader_dirs` gives them), those whose files the fallback
/// loader FALLBACK is a byte copy of one of (`esp_entries_same`).
fn copied_by_fallback<'a, 'v>(
    found: &'a [(String, Vec<&'v Value>)],
    fallback: Option<&Value>,
) -> Vec<&'a (String, Vec<&'v Value>)> {
    found
        .iter()
        .filter(|(_, fs)| fallback.is_some_and(|fb| fs.iter().any(|f| esp_entries_same(f, fb))))
        .collect()
}

/// `Builder::esp_loader_dirs`'s answer: the directories under EFI/ holding
/// the shim or GRUB image, each with those files; the fallback loader; and
/// the file list of the ESP they are on.
type EspLoaders<'v> = (Vec<(String, Vec<&'v Value>)>, Option<&'v Value>, Vec<&'v Value>);

/// Calamares's bootloader module's `efi_label`: the --bootloader-id it
/// makes of a name, space, '/', '(' and ')' each made '_', '-', '_' and
/// '_', char by char (docs/design/openmandriva.md).
fn calamares_efi_label(name: &str) -> String {
    name.chars()
        .map(|c| match c {
            ' ' | '(' | ')' => '_',
            '/' => '-',
            c => c,
        })
        .collect()
}

/// K's number in V as load reads a dump's numbers: `Value::get_u64_lenient`
/// (a number, decimal text as LUKS2 keeps its offsets and sizes, or "0x"
/// and hex digits; `RustAudit1` H7-09).
fn num(v: &Value, k: &str) -> Option<u64> {
    v.get_u64_lenient(k)
}

/// The device node of partition `n` of disk `disk` (a kernel name).
pub fn part_path(disk: &str, n: u32) -> String {
    if disk.ends_with(|c: char| c.is_ascii_digit()) {
        format!("/dev/{disk}p{n}")
    } else {
        format!("/dev/{disk}{n}")
    }
}

/// The node of partition `n` of target disk `t`, for source disk `d`: the
/// Linux kernel's name, or on another system its own (`crate::other`).
pub fn part_node(layout: &Layout, d: &Disk, t: &str, n: u32) -> String {
    match crate::other::Family::of_layout(&layout.v) {
        Some(fam) => crate::other::load::part_node(fam, d, t, n),
        None => part_path(t, n),
    }
}

/// Source device names to the device nodes they'll have here.
pub(crate) struct Names<'a> {
    pub(crate) layout: &'a Layout,
    pub(crate) mapping: &'a Mapping,
    pub(crate) made: BTreeMap<String, String>,
    /// The source devices `node` had none for.
    pub(crate) nowhere: RefCell<BTreeSet<String>>,
}

impl Names<'_> {
    /// SRC's device node here, for a command to name.  Where it has none,
    /// `<SRC>`, and the plan is refused (`Builder::nowhere_problem`): such a
    /// command fails, or names something else, once the disks are wiped.
    pub(crate) fn node(&self, src: &str) -> String {
        self.dev(src).unwrap_or_else(|| {
            self.nowhere.borrow_mut().insert(src.to_string());
            format!("<{src}>")
        })
    }

    pub(crate) fn dev(&self, src: &str) -> Option<String> {
        if let Some(p) = self.made.get(src) {
            return Some(p.clone());
        }
        for d in &self.layout.disks {
            let Some(t) = self.mapping.target_of(&d.name) else {
                continue;
            };
            if d.name == src {
                // illumos names a pool's whole-disk vdev by the disk; ZFS
                // is on its slice, which the restored table has.
                if crate::other::Family::of_layout(&self.layout.v)
                    == Some(crate::other::Family::Illumos)
                {
                    if let Some(p) = d.parts.iter().find(|p| {
                        p.content.get("type").and_then(Value::as_str) == Some("zfs_member")
                    }) {
                        return Some(part_node(self.layout, d, t, p.number));
                    }
                    return Some(format!("/dev/dsk/{t}"));
                }
                return Some(format!("/dev/{t}"));
            }
            if let Some(n) = crate::other::load::label_node(self.layout, d, t, src) {
                return Some(n);
            }
            if let Some(p) = d.parts.iter().find(|p| p.name == src) {
                return Some(part_node(self.layout, d, t, p.number));
            }
        }
        None
    }

    /// A source device by a path as the source knew it: /dev/vda3, or a
    /// /dev/disk/by-* link the dump recorded.
    pub(crate) fn src_of_path(&self, path: &str) -> Option<String> {
        let tail = path.strip_prefix("/dev/").unwrap_or(path);
        if self.layout.device(tail).is_some() {
            return Some(tail.to_string());
        }
        if let Some(n) = tail.strip_prefix("mapper/") {
            for d in self.layout.arr(&["storage", "dm_devices"]) {
                if d.at(&["dm", "dm_name"]).and_then(Value::as_str) == Some(n) {
                    return s(d, "name");
                }
            }
        }
        for sect in ["disks", "md_arrays", "dm_devices"] {
            for d in self.layout.arr(&["storage", sect]) {
                let mut all = vec![d];
                all.extend(
                    d.get("partitions")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten(),
                );
                for x in all {
                    if x.get("links")
                        .and_then(Value::as_array)
                        .is_some_and(|l| l.iter().any(|v| v.as_str() == Some(path)))
                    {
                        return s(x, "name");
                    }
                }
            }
        }
        None
    }
}

/// A Timeshift snapshot's subvolume (`BigLinux`'s; Mint's or Manjaro's with
/// Timeshift in btrfs mode): `timeshift-btrfs/snapshots/NAME/@...` in the
/// top level, mounted nowhere and in no backup path (shared.rs), so the
/// backup has none of it.  Its NAME (Timeshift's date), or None.  Made, it
/// would be an empty restore point: restoring it would empty `/`.
fn timeshift_snapshot<'a>(
    path: &'a str,
    mounts: &[crate::load::shared::Mount],
    others: &[String],
) -> Option<&'a str> {
    let name = crate::load::shared::timeshift_name(path)?;
    unbacked(path, mounts, others).then_some(name)
}

/// The subvolume `path` is mounted nowhere and in no backup path
/// (shared.rs): the backup has none of it, and load makes it empty.
fn unbacked(path: &str, mounts: &[crate::load::shared::Mount], others: &[String]) -> bool {
    let mounted = mounts.iter().any(|m| m.subvol == path);
    !mounted && crate::load::shared::backup_path(mounts, others, path).is_none()
}

/// A Nobara updater rollback subvolume (docs/design/nobara.md, gap (a)):
/// `.nobara-updater/JOB/NAME` in the top level, JOB nobara-updater's job ID
/// (32 lowercase hex digits), NAME `saved` (the read-only snapshot of `/`
/// before an update), `root` (its writable snapshot, the recovery entry's
/// root) or `displaced` (the old root, once a recovered root took its
/// name): `update_recovery.py`'s `create_recovery` and `prune_recovery`,
/// `update_btrfs.py`'s `MANAGED`.  Mounted nowhere and in no backup path,
/// so the backup has none of it.  Its JOB, or None.  Made, it would be an
/// empty rollback target: the recovery entry would boot an empty `/`.
fn nobara_updater_snapshot<'a>(
    path: &'a str,
    mounts: &[crate::load::shared::Mount],
    others: &[String],
) -> Option<&'a str> {
    let (job, name) = nobara_job_path(path)?;
    (matches!(name, "saved" | "root" | "displaced") && unbacked(path, mounts, others))
        .then_some(job)
}

/// `.nobara-updater/JOB/NAME` split: JOB a nobara-updater job ID (32
/// lowercase hex digits), NAME a single name.
fn nobara_job_path(path: &str) -> Option<(&str, &str)> {
    let (job, name) = path.strip_prefix(".nobara-updater/")?.split_once('/')?;
    let hex = job.len() == 32 && job.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'));
    (hex && !name.contains('/')).then_some((job, name))
}

/// A subvolume load doesn't make, since the backup has none of it: a
/// snapshot tool's own copy of the system (`timeshift_snapshot`,
/// `nobara_updater_snapshot`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum NotMade {
    Timeshift,
    NobaraUpdater,
}

impl NotMade {
    /// The kind of `path`'s subvolume and its snapshot's name (Timeshift's
    /// NAME, nobara-updater's JOB), if it's one load doesn't make.
    fn of<'a>(
        path: &'a str,
        mounts: &[crate::load::shared::Mount],
        others: &[String],
    ) -> Option<(Self, &'a str)> {
        timeshift_snapshot(path, mounts, others)
            .map(|n| (Self::Timeshift, n))
            .or_else(|| {
                nobara_updater_snapshot(path, mounts, others).map(|j| (Self::NobaraUpdater, j))
            })
    }

    fn what(self) -> &'static str {
        match self {
            Self::Timeshift => "Timeshift snapshot",
            Self::NobaraUpdater => "Nobara updater snapshot",
        }
    }
}

pub fn build(layout: &Layout, opts: &Options, mapping: &Mapping) -> Built {
    // A filesystem that was hidden where fstab has it, but read at another
    // place, comes back there (load/elsewhere.rs).
    let mut hidden = crate::covered::Hidden::of(&layout.v);
    let (settled, moved) = super::elsewhere::settle(layout, &mut hidden).unzip();
    let dumped = layout;
    let layout = settled.as_ref().unwrap_or(layout);
    let mut b = Builder {
        layout,
        dumped,
        opts,
        names: Names {
            layout,
            mapping,
            made: BTreeMap::new(),
            nowhere: RefCell::default(),
        },
        problems: vec![],
        notes: vec![],
        codes: vec![],
        note_codes: vec![],
        closers: vec![],
        openers: vec![],
        undo: vec![],
        kept: vec![],
        pools: vec![],
        filesystems: vec![],
        datasets: vec![],
        mount_points: vec![],
        mounted_later: vec![],
        fam: crate::other::Family::of_layout(&layout.v),
        btrfs: BTreeMap::new(),
        not_made: BTreeMap::new(),
        readonly_later: vec![],
        be_mounts: vec![],
        be_restored: vec![],
        key_asks: vec![],
        under: BTreeMap::new(),
        accepted: BTreeSet::new(),
        luks_unread: Vec::new(),
        unmade: BTreeSet::new(),
        lost_said: BTreeSet::new(),
        own_first: None,
        unlisted_btrfs_ways: vec![],
        unlisted_globs: vec![],
        grub_efi_written: None,
        zfs_set_aside: vec![],
        zfs_stale: vec![],
        md_left_out: vec![],
        unbacked: vec![],
        closed: vec![],
        unmounted: vec![],
        left_empty_paths: vec![],
        restore_options: vec![],
        hidden,
        moved: moved.unwrap_or_default(),
        moved_globs: vec![],
        moved_dirs: vec![],
        last: super::landing::Last::default(),
    };
    b.be_mounts = b.find_be_mounts();
    b.be_restored = b.find_restored_bes();
    b.be_problems();
    b.zfs_name_problems();
    // What the dump couldn't find out because a tool it runs was missing or
    // failed (report::zfs_tools_json, other::firmware_unknown): it would
    // have been a wrong answer, so it is said and refused instead.
    if let Some(e) = layout.str_at(&["storage", "zfs", "tools", "error"]) {
        b.problems.push(format!("ZFS: {e}"));
    }
    if [
        &["firmware", "mode"][..],
        &["boot", "loader", "firmware"][..],
    ]
    .iter()
    .any(|p| layout.str_at(p) == Some("unknown"))
    {
        b.problems.push("the dump couldn't tell UEFI from BIOS (its firmware mode is unknown; its warnings say why), so load can't choose the boot code to install: dump again once that tool works".into());
    }
    b.btrfs_plans();
    b.btrfs_twin_problems();
    b.btrfs_seeds();
    b.btrfs_unread();
    b.qubes_problems();
    b.unread_problems();
    b.qubes_note();
    b.thin_problems();
    b.raw_stack_problems();
    b.rawpart_problems();
    b.dmcrypt_problems();
    if b.fam.is_none() {
        b.resume_offset_note();
        b.partition_grub_note();
    }
    // --reformat's findings (reformat.rs), carried in the edited layout
    // with their codes.
    for p in layout
        .arr(&["load_reformat", "problems"])
        .iter()
        .filter_map(Problem::from_json)
    {
        b.coded(p);
    }
    for n in layout
        .arr(&["load_reformat", "notes"])
        .iter()
        .filter_map(Note::from_json)
    {
        b.coded_note(n);
    }
    if !opts.reformats.is_empty() && opts.fit_largest.is_some() {
        b.problems.push("--reformat and --fit-largest don't go together: a reformatted filesystem fills its partition as it is, and --fit-largest would resize it from figures the new type doesn't have".into());
    }
    if !opts.reformats.is_empty() && !opts.fits.is_empty() {
        b.problems.push("--reformat and --fit don't go together: a reformatted filesystem fills its partition as it is, and --fit would resize it from figures the new type doesn't have".into());
    }
    if opts.new_uuids {
        b.coded(Problem::new(ProblemCode::Unsupported, "--new-uuids isn't built yet: it also has to rewrite the restored fstab, crypttab and boot configuration").with("what", "--new-uuids"));
    }
    if opts.new_machine && super::snapcore::of(&layout.v).is_none() {
        b.problems
            .push("--new-machine is for an encrypted Ubuntu Core; this layout isn't one".into());
    }
    if opts.no_inactive_bes && b.fam != Some(crate::other::Family::Illumos) {
        b.problems
            .push("--no-inactive-bes is for an illumos layout's boot environments; this layout isn't illumos'".into());
    }
    b.steamos_unrecognised();
    b.other_disk_problems();
    b.unmakeable_problems();
    let partition = b.partition();
    let assemble = b.assemble();
    b.luks_defaults_unknown();
    b.boot_area_problems();
    b.unrecognised_problems();
    b.apart_notes();
    let mut format = b.format();
    // EasyOS: no running-flag times from an earlier load (load/easyos.rs,
    // `flags_cmd`); then the mark that this format stage made the working
    // ext4, last.
    if let Some(c) = b.easyos_flags_clear() {
        format.push(c);
    }
    if let Some(c) = b.easyos_format_mark(&format) {
        format.push(c);
    }
    let mount = b.mount();
    b.misread_problems(&[&partition, &assemble, &format], &mount);
    let restore = b.restore();
    let boot = b.boot();
    let close = b.close();
    let thin_snapshots = b.thin_snapshots();
    #[cfg(debug_assertions)]
    [&partition, &assemble, &format, &mount, &restore, &boot, &close]
        .into_iter()
        .flatten()
        .for_each(|c| super::shtools::assert_declared(c, &opts.archiver));
    let nowhere = b.nowhere_problem(&[
        &partition, &assemble, &format, &mount, &restore, &boot, &close,
    ]);
    b.landing_notes();
    let space = b.space(&format, &restore);
    Built {
        stages: vec![
            (Stage::Partition, partition),
            (Stage::Assemble, assemble),
            (Stage::Format, format),
            (Stage::Mount, mount),
            (Stage::Restore, restore),
            (Stage::Boot, boot),
            (Stage::Close, close),
        ],
        problems: b.problems,
        notes: b.notes,
        codes: b.codes,
        note_codes: b.note_codes,
        made: b.names.made.into_iter().collect(),
        thin_snapshots,
        pools: b.pools,
        filesystems: b.filesystems,
        datasets: b.datasets,
        mount_points: b.mount_points,
        mounted_later: b.mounted_later.into_iter().map(|(d, _)| d).collect(),
        keys: b.key_asks,
        open: b.openers,
        undo: b.undo,
        kept: b.kept,
        zfs_set_aside: b.zfs_set_aside,
        zfs_stale: b.zfs_stale,
        md_left_out: b.md_left_out,
        unbacked: b.unbacked,
        closed: b.closed,
        nowhere,
        restore_options: b.restore_options,
        space,
    }
}

pub(crate) struct Builder<'a> {
    pub(crate) layout: &'a Layout,
    /// The layout as the dump has it, before load/elsewhere.rs settled it.
    pub(crate) dumped: &'a Layout,
    pub(crate) opts: &'a Options,
    pub(crate) names: Names<'a>,
    pub(crate) problems: Vec<String>,
    pub(crate) notes: Vec<String>,
    /// Built's codes and `note_codes`.
    pub(crate) codes: Vec<Problem>,
    pub(crate) note_codes: Vec<Note>,
    /// What close undoes, in the order assemble made it.
    pub(crate) closers: Vec<Cmd>,
    /// What the open stage runs, in the order assemble made it
    /// (load/open.rs).
    pub(crate) openers: Vec<Cmd>,
    /// Built's `undo`.
    pub(crate) undo: Vec<Undo>,
    /// Built's `kept`.
    pub(crate) kept: Vec<super::keptwipe::KeptWipe>,
    pub(crate) pools: Vec<String>,
    pub(crate) filesystems: Vec<(String, String, Option<String>)>,
    pub(crate) datasets: Vec<String>,
    pub(crate) mount_points: Vec<String>,
    /// Built's, each with the command that mounts it.
    pub(crate) mounted_later: Vec<(String, Cmd)>,
    /// The source's system, when it isn't Linux (`crate::other`).
    pub(crate) fam: Option<crate::other::Family>,
    /// Each btrfs's shared snapshots and aliases, by UUID (shared.rs).
    pub(crate) btrfs: BTreeMap<String, crate::load::shared::Plan>,
    /// Each btrfs's subvolumes that a snapshot tool keeps outside the backup
    /// (Timeshift's, nobara-updater's), by UUID: their paths and kinds.  Not
    /// in the backup, so not made (`NotMade`).
    pub(crate) not_made: BTreeMap<String, BTreeMap<String, NotMade>>,
    /// The datasets (names here) whose readonly=on `ds_props` held back: set
    /// at the end of the boot stage (`load/zfs_be.rs`).
    pub(crate) readonly_later: Vec<String>,
    /// The inactive ZFS boot environments' datasets the dump has backup
    /// sources for, and those BEs (`load/zfs_be.rs`), worked out once.
    pub(crate) be_mounts: Vec<super::zfs_be::BeMount>,
    pub(crate) be_restored: Vec<crate::zfs_be::BootEnv>,
    /// Built's keys.
    pub(crate) key_asks: Vec<KeyAsk>,
    /// Each device assemble makes (a source name), and the source disks it
    /// sits on: its item's inputs', walked down (`disks_under`).
    pub(crate) under: BTreeMap<String, Vec<String>>,
    /// --accept-empty's LVs (`VG/LV`) whose content the dump didn't read
    /// (load/rawvol.rs), and its devices with nothing recognised on them or
    /// of a pool that wasn't imported.
    pub(crate) accepted: BTreeSet<String>,
    /// The LUKS2 containers assemble makes anew whose header metadata the
    /// dump couldn't read (`luks_unread`): what messages call each, and its
    /// source name.
    pub(crate) luks_unread: Vec<(String, String)>,
    /// Those devices (source names), which nothing mounts
    /// (load/unrecognised.rs).
    pub(crate) unmade: BTreeSet<String>,
    /// The groups `lost_group` has said (load/unmakeable.rs).
    pub(crate) lost_said: BTreeSet<String>,
    /// The boot entry `efi_entries` makes first, and why: this system's,
    /// where the source's first one starts another system's loader that
    /// has nothing to start (`put_own_first`).
    pub(crate) own_first: Option<(Value, String)>,
    /// What becomes of each btrfs mount no fstab line made (unlisted.rs),
    /// by path: `btrfs_plans` decides, the mount stage acts.
    pub(crate) unlisted_btrfs_ways: Vec<(String, super::unlisted::BtrfsWay)>,
    /// The restore's exclusions of a filesystem's second mount point
    /// (unlisted.rs): its files are restored at its first.
    pub(crate) unlisted_globs: Vec<String>,
    /// Where the boot stage's grub-install writes this system's EFI loader:
    /// (the ESP's directory in the tree, `--efi-directory`; its
    /// `--bootloader-id`; whether shim goes there with GRUB).  For
    /// `efi_entries`' entries of a lost disk's ESP (`lost_esp_entry`).
    pub(crate) grub_efi_written: Option<(String, String, bool)>,
    /// Built's `zfs_set_aside`.
    pub(crate) zfs_set_aside: Vec<String>,
    /// Built's `zfs_stale`.
    pub(crate) zfs_stale: Vec<super::unbacked::StalePool>,
    /// Built's `md_left_out`.
    pub(crate) md_left_out: Vec<String>,
    /// Built's `unbacked`.
    pub(crate) unbacked: Vec<super::unbacked::Unbacked>,
    /// Built's `closed`.
    pub(crate) closed: Vec<String>,
    /// The fstab lines whose place had nothing mounted when the source was
    /// dumped, and that aren't mounted for the restore (load/unlisted.rs).
    pub(crate) unmounted: Vec<super::unlisted::UnmountedLine>,
    /// The fstab mount points (as in the restored system) on an NTFS or
    /// exFAT the format stage leaves empty, not mounted: the restore leaves
    /// out what the backup has under them (`left_empty_globs`).
    pub(crate) left_empty_paths: Vec<String>,
    /// Built's `restore_options`.
    pub(crate) restore_options: Vec<String>,
    /// The mounts of the dump that others hid (load/covered.rs).
    pub(crate) hidden: crate::covered::Hidden,
    /// Those that come back at another place (load/elsewhere.rs).
    pub(crate) moved: Vec<super::elsewhere::Moved>,
    /// The restore's exclusions for what was seen in their place, and goes
    /// back nowhere.
    pub(crate) moved_globs: Vec<String>,
    /// The directories that the mount stage makes for those.
    pub(crate) moved_dirs: Vec<super::elsewhere::MovedDir>,
    /// What the last look at the plan goes by (load/landing.rs).
    pub(crate) last: super::landing::Last,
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
    disks: Vec<String>,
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

impl Builder<'_> {
    /// A step that names a source device with no node here (`Names::node`)
    /// must never run.  What makes one says why itself; this is for what
    /// doesn't, so only where nothing else refuses the plan.  (A name asked
    /// for before what makes it was planned, a GELI provider's, is in none
    /// of the STAGES.)  Returns those devices.
    fn nowhere_problem(&mut self, stages: &[&Vec<Cmd>]) -> Vec<String> {
        let mut at = self.names.nowhere.take();
        at.retain(|src| {
            let named = format!("<{src}>");
            let mut all = stages.iter().flat_map(|s| s.iter());
            all.any(|c| {
                let mut words = c.argv.iter().chain(&c.stdin);
                words.any(|w| w.contains(&named))
            })
        });
        let nowhere: Vec<String> = at.iter().cloned().collect();
        if at.is_empty() || !self.problems.is_empty() {
            return nowhere;
        }
        let what = |d: &String| {
            if d.is_empty() {
                "a device the dump doesn't name".to_string()
            } else {
                d.clone()
            }
        };
        let at: Vec<String> = at.iter().map(what).collect();
        self.problems.push(format!(
            "{}: steps of this plan need it, and it has no device here (a disk that isn't mapped, or that the dump lacks), so they would fail with the disks wiped: map every disk of the layout, or dump and back up again with all of them attached",
            at.join(", ")
        ));
        nowhere
    }

    /// Beside the refusal of source device SRC, which nothing makes: why,
    /// where it's an LV whose volume group the dump lacks and LVM metadata
    /// couldn't be read.  Every such PV is named, once a plan: the group can
    /// have been on several.
    fn unread_vg_problem(&mut self, src: &str) {
        let vgs = self.layout.arr(&["storage", "lvm", "volume_groups"]);
        let Some(vg) = self
            .layout
            .device(src)
            .filter(|d| d.str_at(&["dm", "target"]) == Some("lvm"))
            .and_then(|d| d.str_at(&["dm", "vg"]))
            .filter(|vg| !vgs.iter().any(|g| g.str_at(&["name"]) == Some(*vg)))
        else {
            return;
        };
        let pvs: Vec<String> =
            crate::probe::lvm::unread_pvs(super::layout::all_devices(&self.layout.v), vgs)
                .into_iter()
                .map(|(d, why)| {
                    let n = d.str_at(&["name"]).unwrap_or_default();
                    format!("{} ({why})", super::unrecognised::called(d, n))
                })
                .collect();
        if pvs.is_empty() {
            return;
        }
        let p = format!(
            "volume group {vg} isn't in this layout: the dump couldn't read the LVM metadata on {}; if the source still runs, dump it and back up again with this version of bko-holt; if not, make the group by hand (its description may be in the backup's /etc/lvm/backup) and restore the files into it",
            pvs.join(", ")
        );
        self.problem_once(p);
    }

    /// The source disks source device SRC sits on: the disk itself, the
    /// disk of one of its partitions (a BSD label's too), what assemble
    /// made it on (under), else its slaves' (md members, device-mapper).
    /// Exact names, never a prefix.
    pub(crate) fn disks_under(&self, src: &str) -> Vec<String> {
        fn walk(b: &Builder<'_>, src: &str, depth: usize, out: &mut Vec<String>) {
            let mut add = |d: &str| {
                if !out.iter().any(|x| x == d) {
                    out.push(d.to_string());
                }
            };
            if let Some(ds) = b.under.get(src) {
                ds.iter().for_each(|d| add(d));
                return;
            }
            if let Some(d) = b.layout.disks.iter().find(|d| {
                d.name == src
                    || d.parts.iter().any(|p| p.name == src)
                    || crate::other::load::label_node(b.layout, d, "", src).is_some()
            }) {
                add(&d.name);
                return;
            }
            if depth < 8 {
                for s in b.layout.slaves(src) {
                    walk(b, &s, depth + 1, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(self, src, 0, &mut out);
        out
    }

    /// The source disks the vdevs of the layout's pool POOL sit on.
    pub(crate) fn pool_disks(&self, pool: &str) -> Vec<String> {
        let pools = self
            .layout
            .arr(&["storage", "zfs", "tools", "imported_pools"]);
        let Some(p) = pools.iter().find(|p| s(p, "name").as_deref() == Some(pool)) else {
            return Vec::new();
        };
        let (mut words, mut leaves, mut probs) = (vec![], vec![], vec![]);
        vdev_words(
            &self.names,
            p.at(&["vdevs", "vdevs"])
                .and_then(|v| v.as_object())
                .and_then(|o| o.first())
                .and_then(|(_, root)| root.get("vdevs"))
                .unwrap_or(&Value::Null),
            "",
            &mut words,
            &mut leaves,
            &mut probs,
            &mut vec![],
        );
        let mut out: Vec<String> = Vec::new();
        for l in leaves {
            for d in self.disks_under(&l) {
                if !out.contains(&d) {
                    out.push(d);
                }
            }
        }
        out
    }
}

// ---- partition ----------------------------------------------------------

/// GPT attribute bits as sfdisk names them.
/// The disk signature of a GPT disk's protective MBR (the dump's first
/// entry's uuid, blkid's SIGNATURE-01), when it isn't zero.
pub fn pmbr_signature(disk: Option<&Value>) -> Option<u32> {
    let u = disk?
        .at(&["partition_table", "protective_mbr", "entries", "0", "uuid"])?
        .as_str()?;
    u32::from_str_radix(u.split('-').next()?, 16)
        .ok()
        .filter(|&n| n != 0)
}

pub fn gpt_attrs(a: u64) -> Result<String, u32> {
    let mut out = Vec::new();
    for bit in 0..64u32 {
        if a & (1u64 << bit) == 0 {
            continue;
        }
        match bit {
            0 => out.push("RequiredPartition".to_string()),
            1 => out.push("NoBlockIOProtocol".to_string()),
            2 => out.push("LegacyBIOSBootable".to_string()),
            48..=63 => out.push(format!("GUID:{bit}")),
            _ => return Err(bit),
        }
    }
    Ok(out.join(" "))
}

/// S as an sfdisk script's quoted value.  A newline, carriage return or
/// NUL would end the script's line (or its string) early: an error (ext-audit
/// 005).  libfdisk's script parser (script.c, `next_token`) has no escapes:
/// a `"` always opens or closes the string, so one inside can't be
/// written; and newer libfdisk unhexmangles a name= (`\x22` is read as
/// `"`), so a backslash isn't sure to stay itself.  Either is an error
/// here too: `sfdisk_script` leaves such a name out, and
/// `sfdisk_late_names` sets it from argv.  Any other byte is the source's
/// and is kept.
fn sfdisk_quote(s: &str) -> Result<String, String> {
    if s.contains(['\n', '\r', '\0']) {
        return Err(format!(
            "{s:?} has a newline, carriage return or NUL, which an sfdisk script can't hold"
        ));
    }
    if !sfdisk_script_holds(s) {
        return Err(format!(
            "{s:?} has a double quote or a backslash, which an sfdisk script can't hold as it is"
        ));
    }
    Ok(format!("\"{s}\""))
}

/// Whether S (a GPT partition name) goes into an sfdisk script byte for
/// byte (`sfdisk_quote`): no double quote, no backslash.
fn sfdisk_script_holds(s: &str) -> bool {
    !s.contains(['"', '\\'])
}

/// Whether GPT partition name S is set by `sfdisk_late_names` (from argv,
/// after the script) rather than by the script: a double quote or a
/// backslash, and nothing that makes it an error (a newline, carriage
/// return or NUL).
pub fn gpt_name_set_late(s: &str) -> bool {
    !sfdisk_script_holds(s) && !s.contains(['\n', '\r', '\0'])
}

/// The `sfdisk --part-label` commands that give `d`'s GPT partitions on
/// /dev/TARGET the names `sfdisk_script` left out (a double quote or a
/// backslash, `sfdisk_quote`): sfdisk takes the name from argv as it is,
/// no quoting, no escapes (OG4 H-1).  A name with a newline, carriage
/// return or NUL stays `sfdisk_script`'s error: no plan line (nor argv,
/// for NUL) holds it.
pub fn sfdisk_late_names(d: &Disk, target: &str) -> Vec<Cmd> {
    if d.table.as_ref().is_none_or(|t| t.kind != TableKind::Gpt) {
        return Vec::new();
    }
    let dev = format!("/dev/{target}");
    let mut parts: Vec<&Part> = d.parts.iter().collect();
    parts.sort_by_key(|p| p.number);
    parts
        .into_iter()
        .filter_map(|p| {
            let l = p.label.as_ref().filter(|l| gpt_name_set_late(l))?;
            let n = p.number.to_string();
            // `--`: a name that starts with '-' is no option.
            Some(
                Cmd::new(&["sfdisk", "--part-label", "--", &dev, &n, l]).why(format!(
                    "partition {n}'s GPT name, as the source's: it has a double quote or a backslash, which sfdisk's script can't hold as it is"
                )),
            )
        })
        .collect()
}

/// An MBR partition type as sfdisk's script takes it: the hex byte without
/// its 0x ("0x83": "83"), else an error (ext-audit 005).
fn mbr_type(t: &str) -> Result<&str, String> {
    let h = t.trim_start_matches("0x");
    if h.bytes().all(|c| c.is_ascii_hexdigit()) && u8::from_str_radix(h, 16).is_ok() {
        Ok(h)
    } else {
        Err(format!("MBR partition type {t:?} isn't a hex byte"))
    }
}

/// G when it is a GUID (`stick::is_uuid`), else an error naming WHAT
/// (ext-audit 005): the dump's GPT GUIDs go into the script as they are.
fn gpt_guid<'a>(g: &'a str, what: &str) -> Result<&'a str, String> {
    if crate::stick::is_uuid(g) {
        Ok(g)
    } else {
        Err(format!("{what} {g:?} isn't a GUID"))
    }
}

/// The sectors of SS bytes that ENTRIES entries of a GPT take: sfdisk
/// writes 128-byte ones, 128 of them where the dump gives no count (the
/// script has no table-length line then).
pub(crate) fn gpt_entry_sectors(entries: Option<u64>, ss: u64) -> u64 {
    entries.unwrap_or(128).saturating_mul(128).div_ceil(ss.max(1))
}

/// The last usable LBA sfdisk gives a GPT on a disk of TOTAL sectors when
/// the script has no last-lba line, and the most it takes in one (past it,
/// "Last LBA specified by script is out of range", and no table): the
/// backup's ENTRY_SECTORS of entries and its header end the disk.
pub(crate) fn sfdisk_last_usable(total: u64, entry_sectors: u64) -> u64 {
    total.saturating_sub(2 + entry_sectors)
}

/// The last-lba line `sfdisk_script` gives D's GPT T; None where it gives
/// none, and sfdisk ends the usable range (`sfdisk_last_usable`).  NEW_END
/// as `sfdisk_script`'s.  On one the same size the last usable LBA stays
/// put.  On a bigger disk the backup header goes to its end (sfdisk's
/// default), and the last usable LBA keeps the source's tail before it,
/// moved by the growth (writetable::gpt_last_kept: FreeBSD's 4 KiB-aligned
/// end, illumos' entry reserve).  Given only where that tail is longer than
/// sfdisk's own (the backup entries and header), so a table with the usual
/// tail is scripted as before.  sfdisk refuses a partition past the last
/// usable LBA, and a line past its own: sizes::past_target refuses both
/// before the wipe.
pub(crate) fn gpt_last_lba(d: &Disk, t: &Table, new_end: Option<u64>) -> Option<u64> {
    let Some(bytes) = new_end else {
        return t.last_usable_lba;
    };
    let ss = d.sector_size.max(1);
    let entry_sectors = gpt_entry_sectors(t.entry_count, ss);
    let total = bytes / ss;
    let last = super::writetable::gpt_last_kept(
        d.size_bytes / ss,
        t.last_usable_lba,
        t.backup_lba,
        total,
        entry_sectors,
    )
    // A partition the source ran into its own tail (a table out of spec)
    // still ends inside the usable range: sfdisk refuses one past last-lba,
    // and took it before the tail was kept.
    .max(
        d.parts
            .iter()
            .map(|p| (p.start_lba + p.sectors).saturating_sub(1))
            .max()
            .unwrap_or(0),
    );
    (last < sfdisk_last_usable(total, entry_sectors)).then_some(last)
}

/// The sfdisk script that makes `d`'s table on `target` (a kernel name).
/// NEW_END: None where the table stays the source's length (a target the
/// same size); the target's bytes where its end moves there (a bigger
/// target, or one --fit-largest sized the table to).
pub fn sfdisk_script(d: &Disk, target: &str, new_end: Option<u64>) -> Result<String, String> {
    let t = d.table.as_ref().ok_or("no partition table")?;
    let mut out = String::new();
    match t.kind {
        TableKind::Gpt => {
            out += "label: gpt\n";
            if let Some(id) = &t.id {
                out += &format!("label-id: {}\n", gpt_guid(id, "the disk GUID")?);
            }
        }
        TableKind::Mbr => {
            out += "label: dos\n";
            if let Some(id) = &t.id {
                out += &format!("label-id: {id}\n");
            }
        }
    }
    out += "unit: sectors\n";
    out += &format!("sector-size: {}\n", d.sector_size);
    if t.kind == TableKind::Gpt {
        if let Some(n) = t.entry_count {
            out += &format!("table-length: {n}\n");
        }
        if let Some(f) = t.first_usable_lba {
            out += &format!("first-lba: {f}\n");
        }
        if let Some(l) = gpt_last_lba(d, t, new_end) {
            out += &format!("last-lba: {l}\n");
        }
    }
    out.push('\n');
    let mut parts: Vec<&Part> = d.parts.iter().collect();
    parts.sort_by_key(|p| p.number);
    for p in parts {
        if p.sectors == 0 {
            return Err(format!(
                "the layout gives partition {} a size of 0, which none has: the layout file is damaged or was changed",
                p.number
            ));
        }
        let mut f = vec![
            format!("start={}", p.start_lba),
            format!("size={}", p.sectors),
        ];
        match t.kind {
            TableKind::Gpt => {
                let num = p.number;
                let ty = gpt_guid(&p.ptype, &format!("partition {num}'s type"))?;
                f.push(format!("type={}", ty.to_ascii_uppercase()));
                if let Some(u) = &p.uuid {
                    let guid = gpt_guid(u, &format!("partition {num}'s GUID"))?;
                    f.push(format!("uuid={}", guid.to_ascii_uppercase()));
                }
                // A name the script can't hold as it is is set after it
                // (sfdisk_late_names); one no plan line holds, an error.
                if let Some(l) = p.label.as_ref().filter(|l| !gpt_name_set_late(l)) {
                    let q = sfdisk_quote(l).map_err(|e| format!("partition {num}'s name {e}"))?;
                    f.push(format!("name={q}"));
                }
                let a = gpt_attrs(p.attributes).map_err(|bit| {
                    format!(
                        "partition {} has GPT attribute bit {bit}, which sfdisk can't set",
                        p.number
                    )
                })?;
                if !a.is_empty() {
                    f.push(format!("attrs={}", sfdisk_quote(&a)?));
                }
            }
            TableKind::Mbr => {
                let ty = mbr_type(&p.ptype).map_err(|e| format!("partition {}: {e}", p.number))?;
                f.push(format!("type={ty}"));
                if p.bootable {
                    f.push("bootable".into());
                }
            }
        }
        out += &format!("{} : {}\n", part_path(target, p.number), f.join(", "));
    }
    Ok(out)
}

/// How much of a disk's (and each new partition's) start and end the
/// partition stage zeroes.  wipefs erases only the magic it recognizes, on
/// the device it's given; these cover what sits around it: a GPT and its
/// backup at the disk's end, the LVM label and metadata area, LUKS2's two
/// headers, md 1.1/1.2 superblocks at the start and 0.90/1.0 ones at the
/// end, ZFS's two labels at each end, filesystem superblocks.
pub const ZERO_HEAD: u64 = 4 << 20;
pub const ZERO_TAIL: u64 = 1 << 20;
/// As `ZERO_HEAD`, for what a kept LUKS2 header brings back (`kept_wipe`):
/// past 4 MiB, the furthest from its start that a LUKS2 container's second
/// header can be.
const KEPT_HEAD: u64 = 8 << 20;

/// `dracut_keep_read`!'s first part: `l` and `m`.
macro_rules! dracut_keep_mods {
    ($ls:literal) => {
        concat!(
            "l=$(lsinitrd ",
            $ls,
            " 2>/dev/null); m=; ",
            "for p in $(printf '%s\\n' \"$l\" | sed -n 's|^.* \\(\\(usr/\\)*lib/modules/[^ ]*\\.ko[.a-z0-9]*\\)$|\\1|p'); do [ -e \"/$p\" ] && b=${p##*/} && m=\"$m ${b%%.ko*}\"; done; "
        )
    };
}

/// What `DRACUT_EACH_KERNEL` and `DRACUT_ONE_IMAGE` read from the restored
/// image, as sh, one copy for both (`RustAudit1` XH3-01): `l` lsinitrd's
/// listing of the image `lsinitrd LS` names, `m` its kernel modules still
/// in the tree, and with dracut's resume module `a=resume` and `f` a
/// temporary copy of its 95resume.conf (`lsinitrd LSF`), for
/// `dracut_keep_args`! and `dracut_keep_done`!.  With `LS` alone, `l`,
/// `m` and `a` only: no 95resume.conf read, no temporary file
/// (`KAOS_DRACUT`, whose dracut is --no-hostonly-cmdline).
macro_rules! dracut_keep_read {
    ($ls:literal) => {
        concat!(
            dracut_keep_mods!($ls),
            "a=; if printf '%s\\n' \"$l\" | sed -n '/^dracut modules:$/,/^=/p' | grep -qx resume; then a=resume; fi; "
        )
    };
    ($ls:literal, $lsf:literal) => {
        concat!(
            dracut_keep_mods!($ls),
            "a=; f=; if printf '%s\\n' \"$l\" | sed -n '/^dracut modules:$/,/^=/p' | grep -qx resume; then a=resume; r=$(lsinitrd ",
            $lsf,
            " 2>/dev/null); ",
            "[ -z \"$r\" ] || { f=$(mktemp) && printf '%s\\n' \"$r\" > \"$f\"; } || exit; fi; "
        )
    };
}

/// dracut's arguments for what `dracut_keep_read`! found.
macro_rules! dracut_keep_args {
    () => {
        "${m:+--add-drivers \"$m\"} ${a:+--add \"$a\"} ${f:+--include \"$f\" /etc/cmdline.d/95resume.conf}"
    };
}

/// Right after dracut: `s` its status, and `dracut_keep_read`!'s temporary
/// file removed.
macro_rules! dracut_keep_done {
    () => {
        "s=$?; [ -z \"$f\" ] || rm -f \"$f\"; "
    };
}

/// `dracut_keep_tab`!'s sh functions.
///
/// `t` reads a crypttab and prints each line as `ID NAME DEV`: DEV its
/// device (UUID= and the like as their /dev/disk link), ID that device's
/// MAJ:MIN, or DEV again when it isn't a block device that is there.
///
/// `h` reads such lines and prints dracut's --add-device for each device
/// there and those under it.  Only a device named in a way that stays the
/// same: a kernel name (/dev/sda3, /dev/dm-1) may be another device's in the
/// rescue system, and dracut would take it as this machine's.  Any other
/// name of a device-mapper device stays: /dev/VG/LV.
///
/// `u MAJ:MIN` prints a block device and those under it (a partition's
/// disk, an LV's PVs, an array's members), as dracut's
/// `check_block_and_slaves_all` follows them: `..` only when it is a block
/// device.  An NVMe disk's is its controller's character device, and
/// /dev/block/MAJ:MIN of that number is another device or none.
macro_rules! dracut_tab_fns {
    () => {
        "t() { while read -r x d _ || [ -n \"$x\" ]; do case $x in ''|\\#*) continue ;; esac; \
case $d in UUID=*) d=/dev/disk/by-uuid/${d#*=} ;; PARTUUID=*) d=/dev/disk/by-partuuid/${d#*=} ;; ID=*) d=/dev/disk/by-id/${d#*=} ;; \
LABEL=*) d=/dev/disk/by-label/${d#*=} ;; PARTLABEL=*) d=/dev/disk/by-partlabel/${d#*=} ;; '') continue ;; esac; \
set -- $(stat -L -c '%f %t %T' \"$d\" 2>/dev/null); case ${1-} in 6???) set -- \"$(printf '%d:%d' \"0x$2\" \"0x$3\")\" ;; *) set -- \"$d\" ;; esac; \
printf '%s %s %s\\n' \"$1\" \"$x\" \"$d\"; done; }; \
u() { echo \"$1\"; for y in \"/sys/dev/block/$1/slaves/\"* \"/sys/dev/block/$1/..\"; do \
[ ! -e \"$y/dev\" ] || [ ! \"$y/subsystem\" -ef /sys/class/block ] || u \"$(cat \"$y/dev\")\"; done; }; \
h() { while read -r d v p; do case $d:$p in [0-9]*:/dev/disk/*|[0-9]*:/dev/mapper/*|[0-9]*:/dev/md*) u \"$d\" ;; \
[0-9]*:/dev/dm-*) ;; [0-9]*) [ ! -e \"/sys/dev/block/$d/dm\" ] || u \"$d\" ;; esac; done | sort -u | sed 's/^/--add-device /'; }; "
    };
}

/// Before dracut: `c`, the restored image's own crypttab (`lsinitrd LSF`);
/// empty when its listing `l` names none.
macro_rules! dracut_tab_read {
    ($lsf:literal) => {
        concat!(
            "c=; case $l in *etc/crypttab*) c=$(lsinitrd ",
            $lsf,
            " 2>/dev/null) ;; esac; "
        )
    };
}

/// dracut with `dracut_keep_args`! and `$to`, its image arguments, run so
/// that the remade image keeps the crypttab lines the restored one had
/// (docs/design/centos.md, "The swap's crypttab line").  Host-only, dracut
/// takes a line of /etc/crypttab only for a device it counts as the
/// host's (or with `force` or `x-initrd.attach`), and a swap counts only
/// when it is on, which the rescue system's never is.  So a LUKS swap of
/// its own lost its line, and with it its key, and the boot asked for its
/// passphrase.
///
/// dracut runs as it always did.  `g` then prints the lines the restored
/// image had and the remade one lacks (`$lsf` reads both), by their device,
/// of those still in /etc/crypttab.  Only when there are any whose device
/// `h` gives --add-device for does it run again, with that: dracut then
/// writes the line itself, and the rd.luks.uuid= the source's image had
/// where it writes a host-only command line.  Any other system's image is
/// the first run's.  The second run failing (a dracut without the option),
/// the first is run once more, and its status is the step's.  `w` is what
/// is lost after the last run, for `dracut_tab_warn`!.
///
/// A device goes as MAJ:MIN, a form `_get_fs_type` takes (dracut 049 to
/// 109) and 99base doesn't: by its /dev name, a host-only command line
/// would also make the boot wait for the device with no time limit, which
/// the source's, where it was a swap, didn't.  `x` is digits, colons and
/// the option alone, so it goes unquoted.  Each device once: dracut's
/// `push_user_devs` stops at the first it already has.
macro_rules! dracut_keep_tab {
    ($opts:literal, $to:literal, $lsf:literal) => {
        concat!(
            "g() { j=\" $(lsinitrd ", $lsf, " 2>/dev/null | t | tr '\\n' ' ') \"; ",
            "e=\" $(t 2>/dev/null </etc/crypttab | tr '\\n' ' ') \"; ",
            "printf '%s\\n' \"$c\" | t | while read -r d v p; do case $j in *\" $d \"*) continue ;; esac; ",
            "case $e in *\" $d \"*) printf '%s %s %s\\n' \"$d\" \"$v\" \"$p\" ;; esac; done; }; w=; ",
            "dracut --force ", $opts, dracut_keep_args!(), $to,
            " && { [ -z \"$c\" ] || w=$(g); x=$(printf '%s\\n' \"$w\" | h); ",
            "[ -z \"$x\" ] || { { dracut --force ", $opts, dracut_keep_args!(), " $x", $to,
            " || dracut --force ", $opts, dracut_keep_args!(), $to, "; } && { w=$(g); :; }; }; }; "
        )
    };
}

/// After dracut's last run and `dracut_keep_done`!: a warning naming the
/// crypttab lines that image (`$what`) still lacks, and one for those whose
/// device isn't there.  The step's status stays dracut's.  Its command needs
/// `Cmd::warns`, or only load.log has them.
macro_rules! dracut_tab_warn {
    ($what:literal) => {
        concat!(
            "[ \"$s\" -ne 0 ] || [ -z \"$w\" ] || printf '%s\\n' \"$w\" | { r=; y=; while read -r d v p; do ",
            "if stat -L -c '%f %t %T' \"$p\" >/dev/null 2>&1; then r=\"$r${r:+, }$v ($p)\"; else y=\"$y${y:+, }$v ($p)\"; fi; done; ",
            "q='warning: the remade initramfs %s lacks crypttab lines the restored one had: %s; %s\\n'; ",
            "[ -z \"$r\" ] || printf \"$q\" \"", $what, "\" \"$r\" 'the boot may ask for their passphrases' >&2; ",
            "[ -z \"$y\" ] || printf \"$q\" \"", $what, "\" \"$y\" 'device not found' >&2; }; "
        )
    };
}

/// The boot stage's dracut, in the restored system's chroot: each installed
/// kernel's initramfs remade (not --regenerate-all: it takes every
/// directory in /lib/modules, and a removed kernel can leave one behind
/// with only depmod's indexes), with every kernel module the restored image
/// for that kernel had (lsinitrd -k, those still in the tree) as
/// --add-drivers.  Host-only dracut (the default on Fedora, openSUSE and
/// others) takes the modules loaded on the machine it runs on, and that is
/// the rescue system: what its kernel has built in, the source's kernel may
/// have as a module, which host-only then leaves out.  efivarfs is one
/// (built into Ubuntu's kernel, a module in openSUSE Leap 16's): without it
/// in the initramfs, systemd mounts no /sys/firmware/efi/efivars, and the
/// restored machine boots with no UEFI variable readable (mokutil, the
/// boot entries, shim's MOK lists; t2h-20261118T2037-e7d1).  The image
/// still gets the drivers this machine needs.
///
/// The list is all the restored image's modules, not only the ones the
/// rescue system hides: which those are (built into its kernel, or not
/// loaded in it) can't be told from the chroot, and naming them by kind
/// (file systems, efivarfs, crypto) would miss the next one.  It is no
/// longer than what the source's own image had: a host-only image's tens
/// of modules, or a generic one's few thousand, which dracut takes anyway
/// (well under the kernel's 128 KiB for one argument).  The remade image is
/// the source's and this machine's together; the next dracut run on the
/// restored machine makes it host-only for that machine alone.
///
/// So with dracut's resume module: host-only takes it only when this
/// machine has swap on (and the rescue system has none), so an image that
/// had it gets it by --add, and the resume= its host-only command line
/// had (etc/cmdline.d/95resume.conf, from the source's swap) by
/// --include.  Without them the restored machine can't resume from
/// hibernation (docs/design/leap16.md).
pub(crate) const DRACUT_EACH_KERNEL: &str = concat!(
    "n=0; for k in /lib/modules/*; do [ -d \"$k/kernel\" ] || continue; ",
    dracut_keep_read!(
        "-k \"${k##*/}\"",
        "-k \"${k##*/}\" -f etc/cmdline.d/95resume.conf"
    ),
    "dracut --force --kver \"${k##*/}\" ",
    dracut_keep_args!(),
    "; ",
    dracut_keep_done!(),
    "[ \"$s\" -eq 0 ] || exit \"$s\"; n=$((n + 1)); done; [ \"$n\" -gt 0 ]"
);

/// `DRACUT_EACH_KERNEL` for a source with a crypttab: each remade image also
/// keeps the crypttab lines the restored one had (`dracut_keep_tab`!).
pub(crate) const DRACUT_EACH_KERNEL_TAB: &str = concat!(
    dracut_tab_fns!(),
    "n=0; for k in /lib/modules/*; do [ -d \"$k/kernel\" ] || continue; ",
    dracut_keep_read!(
        "-k \"${k##*/}\"",
        "-k \"${k##*/}\" -f etc/cmdline.d/95resume.conf"
    ),
    dracut_tab_read!("-k \"${k##*/}\" -f etc/crypttab"),
    dracut_keep_tab!(
        "--kver \"${k##*/}\" ",
        "",
        "-k \"${k##*/}\" -f etc/crypttab"
    ),
    dracut_keep_done!(),
    dracut_tab_warn!("of kernel ${k##*/}"),
    "[ \"$s\" -eq 0 ] || exit \"$s\"; n=$((n + 1)); done; [ \"$n\" -gt 0 ]"
);

/// openmamba's (docs/design/openmamba.md, "Kernel and initramfs"):
/// `DRACUT_EACH_KERNEL` with `--hostonly` (dracut's -H) and each kernel's
/// image named, /boot/initramfs-K.img (`i`).  openmamba's dracut (113) has
/// no host-only default (no configuration file sets `hostonly`: the
/// subdirectories of /usr/lib/dracut/dracut.conf.d it ships aren't read),
/// and every image the system makes is host-only by its command line: the
/// installer's (Calamares's dracut module, `dracut -f -H`) and each kernel
/// package's %posttrans (`dracut -H -f -q /boot/initramfs-K.img K`).
/// Without it the boot stage would make a generic image, every module and
/// firmware in it, which GRUB then reads through the LUKS1 root at every
/// boot.  The image is named as %posttrans names it, where grub.cfg loads
/// it: left to itself, dracut could pick /boot/efi/MACHINE-ID/K/initrd or
/// /lib/modules/K/initrd (as for Gentoo, `DRACUT_ONE_IMAGE`), and GRUB would
/// go on loading the restored image, not the remade one.  lsinitrd
/// reads that same file, so the remade image keeps the restored one's
/// modules and resume, as `DRACUT_EACH_KERNEL`'s do.  Only the option and
/// the image's name differ (a unit test holds it to that).
pub(crate) const OPENMAMBA_DRACUT_EACH_KERNEL: &str = concat!(
    "n=0; for k in /lib/modules/*; do [ -d \"$k/kernel\" ] || continue; ",
    "i=\"/boot/initramfs-${k##*/}.img\"; ",
    dracut_keep_read!("\"$i\"", "-f etc/cmdline.d/95resume.conf \"$i\""),
    "dracut --force --hostonly ",
    dracut_keep_args!(),
    " \"$i\" \"${k##*/}\"; ",
    dracut_keep_done!(),
    "[ \"$s\" -eq 0 ] || exit \"$s\"; n=$((n + 1)); done; [ \"$n\" -gt 0 ]"
);

/// `OPENMAMBA_DRACUT_EACH_KERNEL` for a source with a crypttab (its
/// "Encrypt system" install): `DRACUT_EACH_KERNEL_TAB` with `--hostonly`
/// on each of its dracut runs, each kernel's image named and read as there.
pub(crate) const OPENMAMBA_DRACUT_EACH_KERNEL_TAB: &str = concat!(
    dracut_tab_fns!(),
    "n=0; for k in /lib/modules/*; do [ -d \"$k/kernel\" ] || continue; ",
    "i=\"/boot/initramfs-${k##*/}.img\"; ",
    dracut_keep_read!("\"$i\"", "-f etc/cmdline.d/95resume.conf \"$i\""),
    dracut_tab_read!("-f etc/crypttab \"$i\""),
    dracut_keep_tab!(
        "--hostonly ",
        " \"$i\" \"${k##*/}\"",
        "-f etc/crypttab \"$i\""
    ),
    dracut_keep_done!(),
    dracut_tab_warn!("of kernel ${k##*/}"),
    "[ \"$s\" -eq 0 ] || exit \"$s\"; n=$((n + 1)); done; [ \"$n\" -gt 0 ]"
);

/// `DRACUT_ONE_IMAGE`'s script, with PRE before what it reads and POST
/// after dracut (`s` its status), before its exit.  With `tab`, for a source
/// with a crypttab: the crypttab lines kept too (`dracut_keep_tab`!), so PRE
/// is before its first dracut and POST after its last.
macro_rules! dracut_one_image {
    ($pre:literal, $post:literal) => {
        dracut_one_image!(
            @ "",
            $pre,
            "",
            concat!("dracut --force ", dracut_keep_args!(), " \"$i\" \"$k\"; "),
            $post
        )
    };
    (tab, $pre:literal, $post:literal) => {
        dracut_one_image!(
            @ dracut_tab_fns!(),
            $pre,
            dracut_tab_read!("-f etc/crypttab \"$i\""),
            dracut_keep_tab!("", " \"$i\" \"$k\"", "-f etc/crypttab \"$i\""),
            concat!($post, dracut_tab_warn!("$i"))
        )
    };
    (@ $fns:expr, $pre:literal, $read:expr, $run:expr, $post:expr) => {
        concat!(
            $fns,
            "k=$1; i=$2; ",
            $pre,
            dracut_keep_read!("\"$i\"", "-f etc/cmdline.d/95resume.conf \"$i\""),
            $read,
            $run,
            dracut_keep_done!(),
            $post,
            "exit \"$s\""
        )
    };
}

/// sh functions that read a dracut image where lsinitrd can't
/// (docs/design/openmandriva.md, "The initramfs and bsdcpio"): `bko_skip
/// IMAGE` finds what reads past an early cpio (uncompressed, with
/// `early_cpio` or microcode in it), dracut's skipcpio, in `bko_y` (empty
/// when there is none to read past), and is 2, with a message, when there
/// is one and no skipcpio; `bko_main IMAGE`, the image's main archive,
/// still compressed; `bko_ls IMAGE`, its names (no leading ./), by
/// libarchive's bsdtar, which takes any compression.  `bko_ls` is 2 when a
/// tool is missing (no bsdtar, or `bko_skip`'s 2), 1 when bsdtar fails,
/// even after some names (a partial listing is no listing: its status is
/// taken before sed's).  `OpenMandriva`'s cpio is bsdcpio, which has no
/// --to-stdout: there lsinitrd lists an image but reads no file of it, so
/// its "dracut modules:" section is empty and -f prints nothing, and it
/// exits non-zero.  The same reading as openmandriva-bootstrap.sh's
/// `initrd_read`, which its rehearsal ran.  POSIX sh (no pipefail): the
/// scripts run as `chroot T sh -c`.
macro_rules! dracut_bsdtar_read {
    () => {
        concat!(
            "bko_skip() { bko_y=; case $(head -c 6 \"$1\" | tr -d '\\000') in 07070[12]) ",
            "if bsdtar -tf \"$1\" | grep -Eqx '(\\./)?(early_cpio|kernel/[^/]+/microcode/[^/]+\\.bin)'; then ",
            "for y in /usr/lib/dracut/skipcpio /usr/lib/dracut/src/skipcpio/skipcpio; do [ -x \"$y\" ] && { bko_y=$y; return 0; }; done; ",
            "echo \"$1 starts with an early cpio, but there's no /usr/lib/dracut/skipcpio to read past it\" >&2; return 2; fi ;; esac; }; ",
            "bko_main() { bko_skip \"$1\" || return; if [ -n \"$bko_y\" ]; then \"$bko_y\" \"$1\"; else cat \"$1\"; fi; }; ",
            "bko_ls() { command -v bsdtar >/dev/null || { echo \"there's no bsdtar to read $1 with\" >&2; return 2; }; bko_skip \"$1\" || return; ",
            "bko_t=$(bko_main \"$1\" | bsdtar -tf -) || return 1; printf '%s\\n' \"$bko_t\" | sed 's|^\\./||'; }; "
        )
    };
}

/// `dracut_bsdtar_read`!, for rewrite.rs's image check.
pub(crate) const DRACUT_BSDTAR_READ: &str = dracut_bsdtar_read!();

/// `OpenMandriva`'s `DRACUT_EACH_KERNEL` (docs/design/openmandriva.md): the
/// same dracut for each kernel, with what it keeps of the restored image
/// read by `dracut_bsdtar_read`! instead of lsinitrd: the kernel modules
/// still in the tree from the names, the resume module from the image's
/// `modules.txt` (lsinitrd's own places, in its order) and its
/// `95resume.conf`.  dracut is still `--force --kver`, so its configuration
/// is the restored system's: `calamares-luks.conf`'s `install_items` (the
/// key file and crypttab) go in as on the source.
///
/// The image is `/boot/initrd-K.img`, where `OpenMandriva`'s dracut writes.
/// When that isn't there, a line says so, and the image read is the one
/// dracut 112's `lsinitrd -k K` would find (its
/// `find_initrd_for_kernel_version`, in its order: `{/efi,/boot,/boot/efi}/
/// ID/K/initrd` with ID `Default` or the machine-id, `/lib/modules/K/initrd`
/// and `initramfs.img`, `/boot/initramfs-K.img`,
/// `/usr/lib/modules/K/initramfs.img`, then the first of
/// `/boot/initr*K*`); with none, dracut makes one with nothing kept, as
/// `DRACUT_EACH_KERNEL` does where lsinitrd finds no image.
///
/// An image that is there but can't be read (bsdtar fails, even after some
/// names, or lists nothing) says so and is made again without them, as
/// `DRACUT_EACH_KERNEL` does with one lsinitrd can't read.  A missing tool
/// is not that: with no bsdtar, or an early cpio and no skipcpio, the step
/// stops (2) before dracut, with a message, since remaking a host-only
/// image here would drop the source's storage drivers and resume.
pub(crate) const DRACUT_EACH_KERNEL_BSDTAR: &str = concat!(
    dracut_bsdtar_read!(),
    "n=0; for k in /lib/modules/*; do [ -d \"$k/kernel\" ] || continue; i=\"/boot/initrd-${k##*/}.img\"; l=; m=; a=; f=; ",
    "if [ ! -f \"$i\" ]; then if [ -d \"/efi/Default\" ] || [ -d \"/boot/Default\" ] || [ -d \"/boot/efi/Default\" ]; then u=Default; ",
    "elif [ -s \"/etc/machine-id\" ]; then read -r u < \"/etc/machine-id\"; [ \"$u\" != uninitialized ] || u=Default; else u=Default; fi; ",
    "j=; for g in \"/efi/$u/${k##*/}/initrd\" \"/boot/$u/${k##*/}/initrd\" \"/boot/efi/$u/${k##*/}/initrd\" \"$k/initrd\" \"$k/initramfs.img\" \"/boot/initramfs-${k##*/}.img\" \"/usr/lib/modules/${k##*/}/initramfs.img\"; do [ -f \"$g\" ] && { j=$g; break; }; done; ",
    "[ -n \"$j\" ] || for g in \"/boot/\"initr*\"${k##*/}\"*; do [ -f \"$g\" ] && j=$g; break; done; ",
    "if [ -n \"$j\" ]; then echo \"${k##*/} has no $i: read $j instead, the image lsinitrd -k finds\" >&2; i=$j; ",
    "else echo \"${k##*/} has no $i, nor an image where lsinitrd -k looks: dracut makes one with no kernel modules or resume kept\" >&2; fi; fi; ",
    "if [ -f \"$i\" ]; then l=$(bko_ls \"$i\"); e=$?; ",
    "[ \"$e\" -ne 2 ] || { echo \"$i: not read, for want of the tool above: stopped before dracut, which would make it again without its kernel modules and resume\" >&2; exit 2; }; ",
    "[ \"$e\" -eq 0 ] && [ -n \"$l\" ] || { l=; echo \"$i: bsdtar can't read it: made again without its kernel modules and resume kept\" >&2; }; fi; ",
    "for p in $(printf '%s\\n' \"$l\" | sed -n 's|^\\(\\(usr/\\)*lib/modules/[^ ]*\\.ko[.a-z0-9]*\\)$|\\1|p'); do [ -e \"/$p\" ] && b=${p##*/} && m=\"$m ${b%%.ko*}\"; done; ",
    "for d in lib64/dracut lib/dracut usr/lib64/dracut usr/lib/dracut; do printf '%s\\n' \"$l\" | grep -qxF \"$d/modules.txt\" || continue; ",
    "if bko_main \"$i\" 2>/dev/null | bsdtar -xOf - \"$d/modules.txt\" 2>/dev/null | grep -qx resume; then a=resume; ",
    "r=$(bko_main \"$i\" 2>/dev/null | bsdtar -xOf - etc/cmdline.d/95resume.conf 2>/dev/null); ",
    "[ -z \"$r\" ] || { f=$(mktemp) && printf '%s\\n' \"$r\" > \"$f\"; } || exit; fi; break; done; ",
    "dracut --force --kver \"${k##*/}\" ",
    dracut_keep_args!(),
    "; ",
    dracut_keep_done!(),
    "[ \"$s\" -eq 0 ] || exit \"$s\"; n=$((n + 1)); done; [ \"$n\" -gt 0 ]"
);

/// `DRACUT_EACH_KERNEL`'s dracut for one kernel and one image, both named:
/// `sh -c DRACUT_ONE_IMAGE sh KVER IMAGE`.  Gentoo's (`gentoo_initramfs)`:
/// its 01-gentoo.conf is host-only too, so the image IMAGE was (read by
/// lsinitrd before dracut replaces it) gives the remade one its kernel
/// modules still in the tree, its resume module and its 95resume.conf, as
/// `DRACUT_EACH_KERNEL`'s restored images do.  With no image lsinitrd can
/// read, it is plain `dracut --force IMAGE KVER`.
pub(crate) const DRACUT_ONE_IMAGE: &str = dracut_one_image!("", "");

/// `DRACUT_ONE_IMAGE`, with IMAGE's mode and owner as they were before
/// dracut put back after it (docs/design/gentoo-finish.md, GF1 and D2):
/// dracut writes its image under its umask 077, so it comes out 0600 where
/// the restored one (installkernel's) was 0644.  Only a regular file IMAGE
/// (not a link) is read; with none, dracut's mode stays.  A failed chown or
/// chmod is the script's failure.  Gentoo's alone (`gentoo_initramfs`):
/// the other users of `DRACUT_ONE_IMAGE` keep it as it is.
pub(crate) const DRACUT_ONE_IMAGE_KEEP_MODE: &str = dracut_one_image!(
    "o=; if [ -f \"$i\" ] && [ ! -h \"$i\" ]; then o=$(stat -c '%a %u:%g' \"$i\") || exit; fi; ",
    "[ \"$s\" -ne 0 ] || [ -z \"$o\" ] || { chown \"${o#* }\" \"$i\" && chmod \"${o%% *}\" \"$i\"; } || s=$?; "
);

/// `DRACUT_ONE_IMAGE_KEEP_MODE` for a source with a crypttab: the mode and
/// owner IMAGE had before the first dracut, put back after the last (user,
/// 2026-12-14).
pub(crate) const DRACUT_ONE_IMAGE_KEEP_MODE_TAB: &str = dracut_one_image!(
    tab,
    "o=; if [ -f \"$i\" ] && [ ! -h \"$i\" ]; then o=$(stat -c '%a %u:%g' \"$i\") || exit; fi; ",
    "[ \"$s\" -ne 0 ] || [ -z \"$o\" ] || { chown \"${o#* }\" \"$i\" && chmod \"${o%% *}\" \"$i\"; } || s=$?; "
);

/// `DRACUT_ONE_IMAGE` for a source with a crypttab (`dracut_keep_tab`!).
pub(crate) const DRACUT_ONE_IMAGE_TAB: &str = dracut_one_image!(tab, "", "");

/// `EndeavourOS`'s and Garuda's dracut-rebuild (host-only images, then
/// non-host-only fallbacks), with dracut's resume module kept as
/// `DRACUT_EACH_KERNEL` keeps it: when a restored host-only image had it, a
/// dracut.conf.d drop-in adds it while dracut-rebuild runs, and is removed
/// after, and dracut.conf.d gets back the mtime it had (a file made and
/// removed in it changes it, and the restored tree is the source's).
/// (Their dracut-rebuild passes --no-hostonly-cmdline: resume= is the
/// kernel command line's.)  The drop-in goes, and the mtime comes back, on
/// every exit, a signal's too (an EXIT trap, run once; HUP, INT and TERM
/// exit 129, 130 and 143, as dash runs no EXIT trap on a fatal signal).
/// The cleanup ignores those three from its start, so that one arriving
/// while it runs can't cut it short.
///
/// A SIGKILL (bko-holt's, `TERM_GRACE` after a stop) or a power cut runs no
/// trap (audit mut-7): so dracut.conf.d's mtime is kept in a file there,
/// `.bko-holt-resume` (dracut reads only `*.conf`), made before the drop-in
/// (in /tmp, then renamed in) and removed after it.  While it is there the
/// drop-in is this script's: a run again removes it first, keeps the mtime
/// the first run kept, and makes the drop-in again only if it is wanted.
pub(crate) const DRACUT_REBUILD_RESUME: &str = "c=/etc/dracut.conf.d/zz-bko-holt-resume.conf; k=${c%/*}/.bko-holt-resume; a=; w=; g=; \
u() { trap '' HUP INT TERM; [ -n \"$g\" ] || return 0; g=; rm -f \"$c\" && mv -f \"$k\" \"$w\" && touch -r \"$w\" \"${c%/*}\"; }; \
trap 'u; [ -z \"$w\" ] || rm -f \"$w\"' EXIT; trap 'exit 129' HUP; trap 'exit 130' INT; trap 'exit 143' TERM; \
if [ -e \"$k\" ]; then w=$(mktemp) && g=1 && rm -f \"$c\" || exit; fi; \
for i in /boot/initramfs-*.img; do case $i in *-fallback.img) continue ;; esac; \
if lsinitrd \"$i\" 2>/dev/null | sed -n '/^dracut modules:$/,/^=/p' | grep -qx resume; then a=1; fi; done; \
if [ -n \"$a\" ] && [ ! -e \"$c\" ]; then if [ -z \"$g\" ]; then w=$(mktemp) && touch -r \"${c%/*}\" \"$w\" && mv -f \"$w\" \"$k\" && w=$(mktemp) && g=1 || exit; fi; \
printf 'add_dracutmodules+=\" resume \"\\n' > \"$c\" || exit; fi; dracut-rebuild; s=$?; \
u || [ \"$s\" -ne 0 ] || s=1; exit \"$s\"";

/// KaOS (docs/design/kaos.md): the images Limine's two entries boot,
/// `/boot/initramfs-linux.img` and `/boot/initramfs-linux-fallback.img`,
/// remade as on the source, by linux's pacman hook (99-linux.hook's
/// `/usr/share/libalpm/scripts/dracut-install`, which builds both for the
/// kernel its package was built with: `dracut -f --no-hostonly-cmdline` for
/// the first, with `--no-hostonly` for the fallback; mkinitcpio -p linux
/// where /usr/bin/dracut is missing).  dracut's own choice of path
/// (`DRACUT_EACH_KERNEL`'s --kver) would write an image nothing boots.
///
/// Without the hook script: the same two dracut commands, for the one
/// kernel with modules in /lib/modules (KaOS isn't usr-merged); more than
/// one, and which goes with vmlinuz-linux can't be told.  Only where linux's
/// files are all there already (both images and /boot/vmlinuz-linux):
/// otherwise the names are wrong for this system, and the step fails rather
/// than leave new files in the restored tree.
///
/// What `DRACUT_EACH_KERNEL` keeps, kept here too (t2h-20261118T2037-e7d1):
/// a host-only dracut in the rescue system's chroot takes the rescue
/// kernel's loaded modules, and what that kernel has built in KaOS's may
/// have as a module.  The hook takes no arguments, so the restored
/// `/boot/initramfs-linux.img`'s kernel modules still in the tree
/// (`dracut_keep_read`!) and its resume module go into a drop-in,
/// `/etc/dracut.conf.d/zz-bko-holt-keep.conf` (`add_drivers`,
/// `add_dracutmodules`), while the images are made, and it is removed after;
/// dracut.conf.d gets back the mtime it had (or, made for it, is removed
/// and /etc gets its mtime back), as `DRACUT_REBUILD_RESUME` does.  Not the
/// image's 95resume.conf (not even read: `dracut_keep_read`! with one
/// argument): both commands are --no-hostonly-cmdline, so resume= is
/// Limine's command line's, as on the source.  dracut sources the drop-in
/// as bash, so a module name outside [A-Za-z0-9_-] fails the step before
/// anything is written.  A drop-in of that name already there (a dangling
/// symlink too) is left alone and none is made; so where dracut.conf.d is
/// there but not a directory.
///
/// The hook's script returns only its last command's status, so either way
/// both images must be newer than a mark made before (dated 2 s back, past
/// the coarse clock that stamps files), or the step fails.  The drop-in
/// (with the mtimes put back), the mark and the other temporary file go on
/// every exit, a signal's too: an EXIT trap, its cleanup run at most once,
/// and HUP, INT and TERM exit 129, 130 and 143 (dash runs no EXIT trap on a
/// fatal signal).  Those three are ignored from the cleanup's start, and
/// while a dracut.conf.d is made for the drop-in until the cleanup knows to
/// remove it (then trapped again, before the hook or dracut runs, which
/// would inherit an ignored signal).
pub(crate) const KAOS_DRACUT: &str = concat!(
    "h=/usr/share/libalpm/scripts/dracut-install; i=/boot/initramfs-linux.img; j=/boot/initramfs-linux-fallback.img; z=/boot/vmlinuz-linux; ",
    "d=/etc/dracut.conf.d; c=$d/zz-bko-holt-keep.conf; w=; e=; g=; o=; ",
    "u() { trap '' HUP INT TERM; [ -n \"$g\" ] || return 0; g=; rm -f \"$c\" || return; if [ -n \"$o\" ]; then rmdir \"$d\" && touch -r \"$e\" /etc; else touch -r \"$e\" \"$d\"; fi; }; ",
    "trap 'u || echo \"KaOS: $c not taken away again\" >&2; rm -f \"$w\" \"$e\"' EXIT; trap 'exit 129' HUP; trap 'exit 130' INT; trap 'exit 143' TERM; ",
    "w=$(mktemp) && touch -d \"@$(($(date +%s) - 2))\" \"$w\" || exit; ",
    "if [ ! -x \"$h\" ]; then for x in \"$i\" \"$j\" \"$z\"; do [ -e \"$x\" ] || { echo \"KaOS: no $h, and no $x: not linux's images to remake\" >&2; exit 1; }; done; ",
    "n=0; for k in /lib/modules/*; do [ -d \"$k/kernel\" ] || continue; n=$((n + 1)); v=${k##*/}; done; ",
    "[ \"$n\" -eq 1 ] || { echo \"KaOS: no $h, and $n kernels with modules in /lib/modules, where $i is one kernel's\" >&2; exit 1; }; fi; ",
    dracut_keep_read!("\"$i\""),
    "if [ -n \"$m$a\" ] && [ ! -e \"$c\" ] && [ ! -L \"$c\" ] && { [ -d \"$d\" ] || { [ ! -e \"$d\" ] && [ ! -L \"$d\" ]; }; }; then ",
    "case $m in *[!ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_\\ -]*) echo \"KaOS: a kernel module in $i has a name outside [A-Za-z0-9_-], not for $c\" >&2; exit 1 ;; esac; ",
    "e=$(mktemp) || exit; ",
    "if [ -d \"$d\" ]; then touch -r \"$d\" \"$e\" && g=1 || exit; else trap '' HUP INT TERM; touch -r /etc \"$e\" && mkdir \"$d\" && o=1 && g=1 || exit; trap 'exit 129' HUP; trap 'exit 130' INT; trap 'exit 143' TERM; fi; ",
    "{ [ -z \"$m\" ] || printf 'add_drivers+=\" %s \"\\n' \"${m# }\"; [ -z \"$a\" ] || printf 'add_dracutmodules+=\" %s \"\\n' \"$a\"; } > \"$c\" || exit 1; fi; ",
    "if [ -x \"$h\" ]; then \"$h\" </dev/null; s=$?; ",
    "else dracut -f --no-hostonly-cmdline \"$i\" --kver \"$v\" && dracut -f --no-hostonly --no-hostonly-cmdline \"$j\" --kver \"$v\"; s=$?; fi; ",
    "u || { echo \"KaOS: $c not taken away again\" >&2; [ \"$s\" -ne 0 ] || s=1; }; ",
    "if [ \"$s\" -eq 0 ]; then for x in \"$i\" \"$j\"; do [ -s \"$x\" ] && [ \"$x\" -nt \"$w\" ] || { echo \"KaOS: $x wasn't remade\" >&2; s=1; }; done; fi; ",
    "exit \"$s\""
);

/// `MocaccinoOS` (docs/design/mocaccino.md, load/mocaccino.rs): each
/// kernel's image `/boot/initramfs-TYPE-ARCH-K` (its kernel
/// `/boot/kernel-TYPE-ARCH-K`, K ending in `-mocaccino`) remade as its
/// installer and kernel packages make it, by `mocaccino-dracut
/// --rebuild-all` (host-only dracut without its systemd modules, under
/// that name; /etc/mocaccino-dracut.conf read if there, the plan refusing
/// one that renames or moves the images), never dracut's own choice of
/// path (`DRACUT_EACH_KERNEL`'s /boot/initramfs-K.img, which
/// `MocaccinoOS`'s GRUB `10_linux` wouldn't pick).  Not `--force`: that
/// makes an image (of type `vanilla`) for a kernel that had none, a file
/// the source hadn't; without it mocaccino-dracut rebuilds only the
/// kernels that have an image, each under its own type, and says "No
/// image ... found" of the others.
///
/// What `KAOS_DRACUT` keeps, kept the same way, since mocaccino-dracut takes
/// no dracut arguments: every restored image's kernel modules still in the
/// tree (`dracut_keep_read`!) and its resume module go into the drop-in
/// `/etc/dracut.conf.d/zz-bko-holt-keep.conf` while it runs (with more than
/// one kernel, only the modules every one of them has, by `modinfo -k`, so
/// none makes dracut fail), removed after with dracut.conf.d's mtime put
/// back.  So does an image's etc/cmdline.d/95resume.conf (host-only
/// dracut's `resume=`, from the source's swap), as `kernel_cmdline+=`
/// (dracut writes it to etc/cmdline.d/01-default.conf): the images must
/// agree on it, and it must be letters, digits, spaces and `=/:._,+-`.
///
/// mocaccino-dracut swallows each kernel's dracut failure and exits 0, so
/// the checks after are the only guard: each image must be newer than a
/// mark made before (2 s back), and hold what the restored one held of
/// dracut's crypt module and each PATH (`sh -c MOCACCINO_DRACUT sh
/// PATH...`: /etc/crypttab, the key file `install_items` carries;
/// lsinitrd lists them without the /) and each word of its 95resume.conf
/// (in 95resume.conf or 01-default.conf); and /boot must have no
/// `initramfs-*` it hadn't before.  Else the step fails.
/// Only kernels with an image are looked at; none is a failure.  The
/// drop-in and the temporary files go on every exit, a signal's too, as in
/// `KAOS_DRACUT`.
pub(crate) const MOCACCINO_DRACUT: &str = concat!(
    "d=/etc/dracut.conf.d; c=$d/zz-bko-holt-keep.conf; w=; e=; x=; g=; o=; B=; ",
    "u() { trap '' HUP INT TERM; [ -n \"$g\" ] || return 0; g=; rm -f \"$c\" || return; if [ -n \"$o\" ]; then rmdir \"$d\" && touch -r \"$e\" /etc; else touch -r \"$e\" \"$d\"; fi; }; ",
    "trap 'u || echo \"MocaccinoOS: $c not taken away again\" >&2; rm -f \"$w\" \"$e\" \"$x\" \"$B\"' EXIT; trap 'exit 129' HUP; trap 'exit 130' INT; trap 'exit 143' TERM; ",
    "command -v mocaccino-dracut >/dev/null || { echo \"MocaccinoOS: no mocaccino-dracut in the restored system\" >&2; exit 1; }; ",
    "h() { r=; printf '%s\\n' \"$l\" | sed -n '/^dracut modules:$/,/^=/p' | grep -qx crypt && r=crypt; for p in \"$@\"; do p=${p#/}; printf '%s\\n' \"$l\" | awk -v f=\"$p\" '$NF == f { y = 1 } END { exit !y }' && r=\"$r $p\"; done; printf '%s\\n' \"$r\"; }; ",
    "w=$(mktemp) && x=$(mktemp) && B=$(mktemp) && touch -d \"@$(($(date +%s) - 2))\" \"$w\" || exit; ",
    "for F in /boot/initramfs-*; do [ -e \"$F\" ] || [ -L \"$F\" ] || continue; printf '%s\\n' \"$F\"; done > \"$B\" || exit; ",
    "M=; A=; K=; P=; n=0; ",
    "for z in /boot/kernel-*-mocaccino; do [ -f \"$z\" ] || continue; i=/boot/initramfs-${z#/boot/kernel-}; [ -f \"$i\" ] || continue; ",
    "k=${z#/boot/kernel-}; k=${k#*-}; k=${k#*-}; ",
    dracut_keep_read!("\"$i\""),
    "v=; [ -z \"$a\" ] || v=$(lsinitrd -f etc/cmdline.d/95resume.conf \"$i\" 2>/dev/null | tr -s ' \\t\\n' '   '); v=${v# }; v=${v% }; ",
    "case $v in *[!ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789=/:._,+\\ -]*) echo \"MocaccinoOS: $i's etc/cmdline.d/95resume.conf has more than letters, digits, spaces and =/:._,+-, not for $c\" >&2; exit 1 ;; esac; ",
    "if [ -n \"$v\" ]; then if [ -z \"$P\" ]; then P=$v; elif [ \"$P\" != \"$v\" ]; then echo \"MocaccinoOS: the restored images' etc/cmdline.d/95resume.conf differ ($P; $v): one drop-in can't keep both\" >&2; exit 1; fi; fi; ",
    "M=\"$M $m\"; [ -z \"$a\" ] || A=resume; K=\"$K $k\"; n=$((n + 1)); printf '%s|%s|%s\\n' \"$i\" \"$(h \"$@\")\" \"$v\" >> \"$x\" || exit; done; ",
    "[ \"$n\" -gt 0 ] || { echo \"MocaccinoOS: no /boot/kernel-*-mocaccino with its /boot/initramfs-*: no image of mocaccino-dracut's to remake\" >&2; exit 1; }; ",
    "m=; for b in $(printf '%s\\n' $M | sort -u); do y=1; if [ \"$n\" -gt 1 ]; then for k in $K; do modinfo -k \"$k\" \"$b\" >/dev/null 2>&1 || { y=; break; }; done; fi; [ -z \"$y\" ] || m=\"$m $b\"; done; ",
    "if [ -n \"$m$A$P\" ] && [ ! -e \"$c\" ] && [ ! -L \"$c\" ] && { [ -d \"$d\" ] || { [ ! -e \"$d\" ] && [ ! -L \"$d\" ]; }; }; then ",
    "case $m in *[!ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_\\ -]*) echo \"MocaccinoOS: a kernel module in a restored image has a name outside [A-Za-z0-9_-], not for $c\" >&2; exit 1 ;; esac; ",
    "e=$(mktemp) || exit; ",
    "if [ -d \"$d\" ]; then touch -r \"$d\" \"$e\" && g=1 || exit; else trap '' HUP INT TERM; touch -r /etc \"$e\" && mkdir \"$d\" && o=1 && g=1 || exit; trap 'exit 129' HUP; trap 'exit 130' INT; trap 'exit 143' TERM; fi; ",
    "{ [ -z \"$m\" ] || printf 'add_drivers+=\" %s \"\\n' \"${m# }\"; [ -z \"$A\" ] || printf 'add_dracutmodules+=\" %s \"\\n' \"$A\"; [ -z \"$P\" ] || printf 'kernel_cmdline+=\" %s \"\\n' \"$P\"; } > \"$c\" || exit 1; fi; ",
    "mocaccino-dracut --rebuild-all </dev/null; s=$?; ",
    "u || { echo \"MocaccinoOS: $c not taken away again\" >&2; [ \"$s\" -ne 0 ] || s=1; }; ",
    "if [ \"$s\" -eq 0 ]; then while IFS='|' read -r i r v; do ",
    "[ -s \"$i\" ] && [ \"$i\" -nt \"$w\" ] || { echo \"MocaccinoOS: $i wasn't remade\" >&2; s=1; continue; }; ",
    "l=$(lsinitrd \"$i\" 2>/dev/null); q=\" $(h \"$@\") \"; ",
    "for p in $r; do case $q in *\" $p \"*) ;; *) echo \"MocaccinoOS: the remade $i has no $p, which the restored one had\" >&2; s=1 ;; esac; done; ",
    "[ -z \"$v\" ] || { q=\" $( { lsinitrd -f etc/cmdline.d/95resume.conf \"$i\"; lsinitrd -f etc/cmdline.d/01-default.conf \"$i\"; } 2>/dev/null | tr -s ' \\t\\n' '   ') \"; ",
    "for p in $v; do case $q in *\" $p \"*) ;; *) echo \"MocaccinoOS: the remade $i has no $p on its command line (etc/cmdline.d), which the restored one had\" >&2; s=1 ;; esac; done; }; done < \"$x\"; fi; ",
    "for F in /boot/initramfs-*; do [ -e \"$F\" ] || [ -L \"$F\" ] || continue; grep -Fqx -e \"$F\" \"$B\" || { echo \"MocaccinoOS: $F is new: mocaccino-dracut made an image the restored system hadn't\" >&2; s=1; }; done; ",
    "exit \"$s\""
);

/// initramfs-tools' update-initramfs, with the resume device kept.  With
/// RESUME unset (or auto), its resume hook picks the largest swap in
/// /proc/swaps, and writes it into the image (conf/conf.d/zz-resume-auto),
/// but not in a chroot (ischroot), and the rescue system has no swap on:
/// the remade image would have no resume device.  So the one a restored
/// image had (unmkinitramfs) goes in /etc/initramfs-tools/conf.d under
/// that name while update-initramfs runs, which copies it into each image
/// as it was, and is removed after; conf.d then gets back the mtime it had,
/// as the restored tree is the source's (in t2h-20261118T2305-edbb,
/// mint22's and pop24's conf.d mtime differed).  A RESUME in the
/// environment wouldn't do: what the image gets is conf.d's files.
///
/// A stop while update-initramfs runs (no trap here) or a power cut leaves
/// that file (audit mut-6): so conf.d's mtime is kept in a file there,
/// `.bko-holt-resume` (conf.d/* skips it, so it is neither read nor copied
/// into an image), made before the conf (in /tmp, then renamed in) and
/// removed after it.  While it is there the conf is this script's: a run
/// again removes it first, keeps the mtime the first run kept, and writes
/// the conf again from a restored image's as a first run does.
pub(crate) const UPDATE_INITRAMFS_RESUME: &str = "c=/etc/initramfs-tools/conf.d/zz-resume-auto; k=${c%/*}/.bko-holt-resume; r=; w=; g=; \
if [ -e \"$k\" ]; then rm -f \"$c\" || exit; g=1; fi; \
if [ ! -e \"$c\" ] && command -v unmkinitramfs >/dev/null; then for i in /boot/initrd.img-*; do [ -f \"$i\" ] || continue; d=$(mktemp -d) || exit; \
unmkinitramfs \"$i\" \"$d\" 2>/dev/null; r=$(cat \"$d/conf/conf.d/zz-resume-auto\" \"$d/main/conf/conf.d/zz-resume-auto\" 2>/dev/null | sed -n 's/^RESUME=//p' | head -n 1); rm -rf \"$d\"; [ -z \"$r\" ] || break; done; fi; \
[ -z \"$r\" ] || { { [ -n \"$g\" ] || { w=$(mktemp) && touch -r \"${c%/*}\" \"$w\" && mv -f \"$w\" \"$k\" && g=1; }; } && printf 'RESUME=%s\\n' \"$r\" > \"$c\"; } || exit; update-initramfs -u -k all; s=$?; \
[ -z \"$g\" ] || { rm -f \"$c\" && w=$(mktemp) && mv -f \"$k\" \"$w\" && touch -r \"$w\" \"${c%/*}\" && rm -f \"$w\"; } || [ \"$s\" -ne 0 ] || s=1; exit \"$s\"";

/// initramfs-tools' update-initramfs, with the LUKS swaps a restored image
/// unlocked kept in the image it remakes: `sh -c CRYPT_SWAPS_VIEW sh T
/// NAME... -- COMMAND...` runs COMMAND (the chroot's update-initramfs, or
/// `UPDATE_INITRAMFS_RESUME`'s script) with the target's /proc/swaps showing
/// those of NAME's mappings whose line the restored images'
/// cryptroot/crypttab has.
///
/// cryptsetup-initramfs's cryptroot hook writes cryptroot/crypttab: the
/// lines for / and /usr's devices, crypttab's `initramfs` ones, and the
/// resume device's (its `get_resume_devno`).  That last one is RESUME when
/// it is set (conf.d, `UPDATE_INITRAMFS_RESUME`'s zz-resume-auto), else
/// /proc/swaps' biggest /dev entry: on the source, update-initramfs ran with
/// the encrypted swap on (Calamares's installs do; so does a running
/// system), so the image unlocks it; in the chroot no swap is on, the line
/// is gone, and the restored system never opens its swap (Linux Lite 8.2
/// on g3, 2026-12-19: swap.target failed, verify's "the same swap is in
/// use" with it).  So for each NAME (load: a LUKS container in crypttab
/// that holds a swap) whose line a restored /boot/initrd.img-* has
/// (unmkinitramfs, in the chroot), its open mapping (`/dev/dm-N`, opened by
/// assemble and still open: its key isn't needed) goes in a file of the
/// rescue system's that is bound over T/proc/swaps while COMMAND runs,
/// its line as the kernel's swap_show writes it: the path padded with
/// spaces to column 40 (at least one), then `partition` and tabs.  The
/// hook reads the device with `grep ^/dev/ /proc/swaps | sort -rnk3 |
/// head -n 1 | cut -d " " -f 1` (initramfs-tools' resume hook too), so a
/// tab right after the path would give it the whole line, no device.
/// Nothing is turned on or written on the target, and the hook sees what
/// it saw at the source's build: the mapping by its /dev path.  T/proc is
/// an rbind made rslave, so the rescue's own /proc/swaps is untouched.  No
/// such line (or no unmkinitramfs): COMMAND as it is, no mount.  The view
/// and the file go on every exit, a signal's too (an EXIT trap; HUP, INT
/// and TERM exit 129, 130 and 143, ignored while the bind is made and
/// while it is taken away, and caught again for the check after); a view
/// not taken away fails the step.  unmkinitramfs unpacks into the
/// target's /tmp (the rescue's /run may be too small for an image's
/// firmware); its dir goes on the chroot shell's every exit, and
/// T/tmp's atime and mtime, kept in a rescue-side file first, are put
/// back on every exit (not put back: the step fails).  After a COMMAND
/// that succeeded, a remade image set without a NAME's line is a
/// `warning:` (the restored system wouldn't unlock it, but boots).
pub(crate) const CRYPT_SWAPS_VIEW: &str = concat!(
    "set -f; t=$1; shift; n=; while [ $# -gt 0 ] && [ \"$1\" != -- ]; do n=\"$n $1\"; shift; done; [ $# -gt 1 ] || exit 2; shift; ",
    "v=$t/proc/swaps; f=; g=; k=; m=; h=; ",
    "a() { trap 'exit 129' HUP; trap 'exit 130' INT; trap 'exit 143' TERM; }; ",
    "u() { trap '' HUP INT TERM; [ -n \"$g\" ] || return 0; g=; umount \"$v\" || { echo \"$v: the view of the swaps not taken away\" >&2; return 1; }; }; ",
    "b() { [ -z \"$h\" ] || { h=; touch -r \"$m\" \"$t/tmp\" || { echo \"$t/tmp: its times not put back\" >&2; return 1; }; }; [ -z \"$m\" ] || rm -f \"$m\"; m=; }; ",
    "trap 'u; rm -f \"$f\"; b' EXIT; a; ",
    "if [ -d \"$t/tmp\" ] && [ ! -L \"$t/tmp\" ]; then m=$(mktemp) && touch -r \"$t/tmp\" \"$m\" && h=1 || exit; fi; ",
    "r() { chroot \"$t\" sh -c 'command -v unmkinitramfs >/dev/null || exit 0; d=; c() { [ -z \"$d\" ] || rm -rf \"$d\"; }; trap c EXIT; trap \"exit 1\" HUP INT TERM; ",
    "for i in /boot/initrd.img-*; do [ -f \"$i\" ] || continue; d=$(mktemp -d) || exit; ",
    "unmkinitramfs \"$i\" \"$d\" 2>/dev/null; cat \"$d/cryptroot/crypttab\" \"$d/main/cryptroot/crypttab\" 2>/dev/null; rm -rf \"$d\"; d=; done' | awk '$1 !~ /^#/ { print $1 }'; }; ",
    "o=$(r); for x in $n; do printf '%s\\n' \"$o\" | grep -qxF -e \"$x\" || continue; ",
    "if d=$(readlink -f \"/dev/mapper/$x\") && z=$(blockdev --getsize64 \"$d\"); then ",
    "if [ -z \"$f\" ]; then f=$(mktemp) && printf 'Filename\\t\\t\\t\\tType\\t\\tSize\\t\\tUsed\\t\\tPriority\\n' > \"$f\" || exit; fi; ",
    "z=$((z / 1024)); { printf '%-39s partition\\t%s\\t' \"$d\" \"$z\"; [ \"$z\" -ge 10000000 ] || printf '\\t'; printf '0\\t\\t-2\\n'; } >> \"$f\" || exit; k=\"$k $x\"; ",
    "echo \"$x: a restored initramfs unlocks it (its cryptroot/crypttab has its line): the chroot's /proc/swaps shows $d while the initramfs is remade\"; ",
    "else echo \"warning: $x: a restored initramfs unlocks it, but /dev/mapper/$x isn't open: the remade one won't\" >&2; fi; done; ",
    "if [ -n \"$f\" ]; then [ -f \"$v\" ] || { echo \"$v: not there (the target's /proc isn't mounted)\" >&2; exit 1; }; ",
    "trap '' HUP INT TERM; mount --bind \"$f\" \"$v\" && g=1 || exit; a; fi; ",
    "\"$@\"; s=$?; u || { [ \"$s\" -ne 0 ] || s=1; }; a; ",
    "if [ \"$s\" -eq 0 ] && [ -n \"$k\" ]; then o=$(r); for x in $k; do printf '%s\\n' \"$o\" | grep -qxF -e \"$x\" || ",
    "echo \"warning: $x: no remade initramfs's cryptroot/crypttab has its line, which the restored one had: the restored system won't unlock it at boot\" >&2; done; fi; ",
    "b || { [ \"$s\" -ne 0 ] || s=1; }; exit \"$s\""
);

/// BIOS grub-install onto a disk that may end in a NILFS2 partition: `sh -c
/// GRUB_BIOS_NILFS2 sh DISK COMMAND...` runs COMMAND with the disk's last
/// 4 KiB not looking like a NILFS2 superblock.  grub-bios-setup won't embed
/// core.img in a disk where it finds a filesystem besides the partition
/// table ("multiple partition labels", then "will not proceed with
/// blocklists"), and GRUB's NILFS2 driver finds one on the whole disk when
/// the last partition is NILFS2 and runs to the disk's end (an MBR disk's
/// last partition filled to it, as zorin18's /): with no superblock at the
/// disk's byte 1024, it takes the secondary one, at the device's last 4 KiB,
/// which is then the partition's own.  What it reads next is the
/// partition's blocks at the whole disk's offsets, and whether that makes a
/// directory GRUB can list is down to what the restore wrote, so
/// grub-install failed now and then (t2h-20261119T1959-f82c, zorin18: the
/// first 1 MiB a clean MBR, that superblock in the disk's last 4 KiB).  The
/// source's own grub-install is as lucky.  So the superblock's magic
/// (0x3434, at byte 6) is cleared through the whole disk while COMMAND
/// runs, then put back.  The mounted NILFS2 keeps its superblocks in
/// memory, magic and all, and writes them through the partition, the two
/// in turn: a commit (`sync`, or its periodic one once the last is 10 s
/// old) can write the secondary one back while COMMAND runs, and GRUB,
/// which flushes the whole disk's cache before it reads, sees it again
/// (holt:zorin18 on clementi, t2h-20261209T0427-7ba7: cleared, and refused
/// all the same).  So a `sync` goes first, leaving NILFS2 nothing to commit
/// for a while, and when COMMAND fails with the magic back on the disk, it
/// is cleared and COMMAND run again, three runs at most; a failed
/// grub-install that refused blocklists wrote nothing a later run doesn't
/// write again.  Each read of the magic drops the disk's cache first, so it
/// is the disk's and not the zeros the partition stage wrote there through
/// it (which, cached, hid the superblock from GRUB too, until the restore's
/// reads pushed them out), nor a copy older than what NILFS2 wrote since.
/// Each write of it does too: dd's 2 bytes are a read-modify-write of the
/// whole disk's cached block, and NILFS2 writes through the partition,
/// whose cache is another, so a block cached by the last read (the `sync`
/// that follows it commits a superblock) would put an older superblock
/// back over NILFS2's.  When NILFS2 put the magic back itself, its
/// superblock is left as it wrote it.
pub(crate) const GRUB_BIOS_NILFS2: &str = "d=$1; shift; n=$(blockdev --getsize64 \"$d\") || exit; o=$(( (n / 4096 - 1) * 4096 + 6 )); \
get() { blockdev --flushbufs \"$d\" && m=$(dd if=\"$d\" bs=1 skip=\"$o\" count=2 status=none | od -An -tx1 | tr -d ' \\n'); }; get || exit; [ \"$m\" = 3434 ] || exec \"$@\"; \
put() { blockdev --flushbufs \"$d\" && printf \"$1\" | dd of=\"$d\" bs=1 seek=\"$o\" count=2 conv=notrunc,fsync status=none; }; back() { get && [ \"$m\" = 3434 ] || put 44; }; \
echo \"$d: its last 4 KiB is a NILFS2 superblock (the last partition's, which ends at the disk's end): its magic cleared while GRUB looks at the whole disk\"; \
i=1; while :; do sync; put '\\000\\000' || exit; trap 'back; exit 1' HUP INT TERM; \"$@\"; r=$?; trap - HUP INT TERM; \
get || { put 44; exit 1; }; [ \"$m\" = 3434 ] || { put 44 || r=1; break; }; [ \"$r\" -ne 0 ] && [ \"$i\" -lt 3 ] || break; i=$((i + 1)); \
echo \"$d: GRUB exited $r with that superblock back on the disk (NILFS2 wrote it while GRUB ran): its magic cleared again, run $i of 3\"; done; exit \"$r\"";

/// Ubuntu's UEFI grub-install with the fallback path (EFI/BOOT) kept as it
/// is: `chroot T sh -c GRUB_KEEP_FALLBACK sh COMMAND...` runs COMMAND
/// (grub-install and its arguments) with --no-extra-removable after them
/// when its own --help lists that option, else as given.  In the chroot, and
/// COMMAND in the argv, so that the step is grub-install's as a bare `chroot
/// T grub-install ...` is (`jsonout::program_of`, exec.rs's
/// `writes_efi_vars`).
pub(crate) const GRUB_KEEP_FALLBACK: &str = "case \"$(\"$1\" --help 2>&1)\" in *--no-extra-removable*) set -- \"$@\" --no-extra-removable ;; esac; exec \"$@\"";

/// Mageia's /boot/grub2/install.sh in the target T made to name DISK, where
/// BIOS GRUB was just installed (docs/design/mageia.md, decision 11), by
/// a name the restored machine gives it too; `PCLinuxOS`'s likewise
/// (docs/design/pclinuxos.md), OS saying which and PACKAGE whose %posttrans
/// runs it.  `DrakX` (mylive-install's drakx) writes it as the one
/// line `grub2-install /dev/X`, and grub2-common's (grub2's) %posttrans runs
/// it again after each GRUB update, when detectloader finds GRUB in X's MBR:
/// restored as it was, it names the source's disk, so on renamed hardware
/// the update leaves the MBR's GRUB old (or puts GRUB on whichever disk has
/// that name now).  DISK itself is the rescue system's name, which the
/// restored machine can give another disk (the stick or the backup drive
/// took an earlier letter here), so what's written is DISK's
/// `/dev/disk/by-id/` link, read when this runs: a model-and-serial one
/// (`ata-`, `scsi-`, `virtio-`, `nvme-`) first, then `wwn-`, then NVMe's
/// `nvme-eui.`.  A USB disk (a `usb-` link), or one with no such link, is
/// left alone, as are all but that one-line form (UEFI's plain
/// `grub2-install`, a missing file) and a line naming that link already.
/// detectloader takes the link: `read_grub2_install_sh` takes any
/// `/dev/\S+`, and `typeOfMBR` opens it through `devices::make`, which
/// returns an existing path as it is.
fn drakx_install_sh(t: &str, disk: &str, os: &str, package: &str) -> Cmd {
    let (f, d) = (
        shell_quote(&format!("{t}/boot/grub2/install.sh")),
        shell_quote(disk),
    );
    Cmd::new(&[
        "sh",
        "-c",
        &format!("f={f}; d={d}; [ -f \"$f\" ] && [ \"$(wc -l < \"$f\")\" -le 1 ] && grep -qx 'grub2-install /dev/[^ ]*' \"$f\" || exit 0; \
r=$(readlink -f \"$d\") && [ -n \"$r\" ] || exit 0; b=/dev/disk/by-id; s=; \
for l in \"$b\"/usb-*; do [ -L \"$l\" ] && [ \"$(readlink -f \"$l\")\" = \"$r\" ] || continue; echo \"$d is a USB disk: $f left naming the source's disk\"; exit 0; done; \
for g in 'ata-*' 'scsi-*' 'virtio-*' 'nvme-*' 'wwn-*' 'nvme-eui.*'; do for l in \"$b\"/$g; do [ -L \"$l\" ] && [ \"$(readlink -f \"$l\")\" = \"$r\" ] || continue; \
case $g:${{l##*/}} in nvme-\\*:nvme-eui.*|nvme-\\*:nvme-nvme.*) continue;; esac; case $l in *[!A-Za-z0-9._:+/-]*) continue;; esac; s=$l; break 2; done; done; \
[ -n \"$s\" ] || {{ echo \"$d has no /dev/disk/by-id name: $f left naming the source's disk\"; exit 0; }}; \
grep -qxF \"grub2-install $s\" \"$f\" || sed -i \"1s|^grub2-install /dev/[^ ]*\\$|grub2-install $s|\" \"$f\""),
    ])
    .why(format!("{os}: /boot/grub2/install.sh, which {package}'s updates run, made to name {disk}, where GRUB is now, by its /dev/disk/by-id name, not the source's disk"))
}

/// `dd` writing COUNT blocks of BS zero bytes to DEV, SEEK blocks in.
pub(crate) fn zero(dev: &str, bs: u64, seek: u64, count: u64) -> Cmd {
    let mut a = vec![
        "dd".to_string(),
        "if=/dev/zero".into(),
        format!("of={dev}"),
        format!("bs={bs}"),
    ];
    if seek > 0 {
        a.push(format!("seek={seek}"));
    }
    a.push(format!("count={count}"));
    a.push("conv=fsync".into());
    Cmd::new(&a)
}

/// A target disk's first 4 MiB and last 1 MiB, its size read when it runs
/// (`blockdev --getsz`, in 512-byte sectors, whatever the disk's own).
pub(crate) fn zero_disk(dev: &str) -> Vec<Cmd> {
    let tail = ZERO_TAIL / 512;
    let q = shell_quote(dev);
    vec![
        Cmd::new(&["dd", "if=/dev/zero", &format!("of={dev}"), "bs=1M", &format!("count={}", ZERO_HEAD >> 20), "conv=fsync"]).why(format!("{dev}: its first {} MiB zeroed, and its last {} MiB (a GPT's backup, md 0.90/1.0 superblocks, ZFS's end labels)", ZERO_HEAD >> 20, ZERO_TAIL >> 20)),
        Cmd::new(&["sh", "-c", &format!("n=$(blockdev --getsz {q}) && dd if=/dev/zero of={q} bs=512 seek=$((n - {tail})) count={tail} conv=fsync")]),
    ]
}

/// LEN zero bytes at byte OFFSET of DEV (both whole 512-byte sectors), in
/// the largest blocks they are whole numbers of.
fn zero_at(dev: &str, offset: u64, len: u64) -> Cmd {
    let bs = [1 << 20, 4096]
        .into_iter()
        .find(|bs| offset % bs == 0 && len % bs == 0)
        .unwrap_or(512);
    zero(dev, bs, offset / bs, len / bs)
}

/// The data segment of a LUKS2 container on DEV that starts at byte OFFSET
/// and has SIZE bytes (None: `dynamic`, to DEV's end, read when it runs):
/// its first 8 MiB and its last 1 MiB, or all of it when it's smaller.
fn zero_segment(dev: &str, offset: u64, size: Option<u64>) -> Cmd {
    let end = size.map_or_else(
        || "e=$n".to_string(),
        |s| format!("e={}", offset.saturating_add(s) / 512),
    );
    let (o, head, tail) = (offset / 512, KEPT_HEAD / 512, ZERO_TAIL / 512);
    Cmd::new(&[
        "sh",
        "-c",
        &format!(
            "d={}; o={o}; n=$(blockdev --getsz \"$d\") || exit; {end}; \
[ \"$o\" -lt \"$e\" ] && [ \"$e\" -le \"$n\" ] || {{ echo \"$d has $n sectors: the data segment ($o to $e) isn't in it\" >&2; exit 1; }}; \
h=$((o + {head})); [ \"$h\" -le \"$e\" ] || h=$e; t=$((e - {tail})); [ \"$t\" -ge \"$h\" ] || t=$h; \
z() {{ [ \"$1\" -ge \"$2\" ] || dd if=/dev/zero of=\"$d\" bs=512 seek=\"$1\" count=$(($2 - $1)) conv=notrunc,fsync; }}; z \"$o\" \"$h\" && z \"$t\" \"$e\"",
            shell_quote(dev)
        ),
    ])
}

/// Where the LVs of VG start and end on its physical volume PV, in bytes
/// of PV: (LV, offset, length), the first HEAD and the last 1 MiB of each
/// (of each of its stripes).  Any number the dump lacks, or that overflows,
/// leaves that LV out.
pub(super) fn lv_ends(vg: &Value, pv: &Value, head: u64) -> Vec<(String, u64, u64)> {
    let mut out = Vec::new();
    let (Some(pv_name), Some(start), Some(ext)) = (
        s(pv, "name"),
        num(pv, "pe_start_bytes"),
        num(vg, "extent_size_bytes"),
    ) else {
        return out;
    };
    for lv in vg
        .get("logical_volumes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let name = s(lv, "name").unwrap_or_default();
        let segs = lv.get("segments").and_then(Value::as_array);
        let segs = segs.map_or(&[][..], |a| a);
        // How far into the LV the segment starts.
        let mut into = 0u64;
        for (i, seg) in segs.iter().enumerate() {
            let last = i + 1 == segs.len();
            let stripes = seg.get("stripes").and_then(Value::as_array);
            let stripes = stripes.map_or(&[][..], |a| a);
            let n = (stripes.len() / 2) as u64;
            let Some(len) = num(seg, "extent_count")
                .and_then(|c| c.checked_div(n))
                .and_then(|c| c.checked_mul(ext))
                .filter(|&l| l > 0)
            else {
                continue;
            };
            let head = head.saturating_sub(into / n).min(len);
            into = into.saturating_add(len.saturating_mul(n));
            for st in stripes.chunks_exact(2) {
                let at = st[1]
                    .as_u64()
                    .and_then(|e| e.checked_mul(ext))
                    .and_then(|b| b.checked_add(start))
                    .filter(|b| b.checked_add(len).is_some());
                let Some(at) = at.filter(|_| st[0].as_str() == Some(pv_name.as_str())) else {
                    continue;
                };
                let tail = if last { (len - head).min(ZERO_TAIL) } else { 0 };
                for (o, l) in [(at, head), (at + len - tail, tail)] {
                    if l > 0 {
                        out.push((name.clone(), o, l));
                    }
                }
            }
        }
    }
    out
}

/// Each partition the table will have: its first 4 MiB (all of it when
/// it's smaller) and its last 1 MiB, written through the disk before the
/// table is, so neither udev nor LVM's autoactivation, md's incremental
/// assembly or a ZFS import ever sees an old layer on a new partition (the
/// old partitions' content is all still there; wipefs saw only the disk's).
/// A partition inside the disk's first 4 MiB is zeroed already; the
/// extended partition holds only the EBRs sfdisk writes.
fn zero_parts(d: &Disk, dev: &str) -> Vec<Cmd> {
    let ss = d.sector_size;
    let (head, tail) = (ZERO_HEAD / ss, ZERO_TAIL / ss);
    let mut parts: Vec<&Part> = d
        .parts
        .iter()
        .filter(|p| !p.extended && p.sectors > 0 && p.start_lba + p.sectors > head)
        .collect();
    parts.sort_by_key(|p| p.number);
    let mut out = Vec::new();
    if !parts.is_empty() {
        out.push(Cmd::note(format!("the new partitions' old content zeroed through {dev}, before its table names them (blocks of {ss} bytes, at their start= sectors)")));
    }
    for p in parts {
        let h = p.sectors.min(head);
        if h == p.sectors {
            out.push(zero(dev, ss, p.start_lba, h).why(format!("{}: all of it", p.name)));
            continue;
        }
        let t = (p.sectors - h).min(tail);
        out.push(zero(dev, ss, p.start_lba, h).why(format!(
            "{}: its first {} MiB and its last {} MiB",
            p.name,
            ZERO_HEAD >> 20,
            ZERO_TAIL >> 20
        )));
        out.push(zero(dev, ss, p.start_lba + p.sectors - t, t));
    }
    out
}

/// What holds the targets named with --erase, let go of from the top of
/// each stack down (target.rs and release.rs worked out that none of it is
/// mounted, swap, open, or on a disk that isn't named with --erase), with
/// udev let finish before and after, so wipefs's `O_EXCL` open finds the
/// disks free.  Each command refuses a device still in use, and the stage
/// stops there: nothing is written.  Plain commands, not `settled`'s retry
/// loop, so the plan reads as what a person would type.
fn release_cmds(steps: &[super::release::Step]) -> Vec<Cmd> {
    use super::release::Action;
    if steps.is_empty() {
        return vec![];
    }
    let mut disks: Vec<String> = Vec::new();
    for d in steps
        .iter()
        .flat_map(|s| s.disks.iter())
        .map(|d| format!("/dev/{d}"))
    {
        if !disks.contains(&d) {
            disks.push(d);
        }
    }
    let mut out = vec![Cmd::new(&["udevadm", "settle"]).why(format!(
        "--erase {}: what this system started on it (at boot, most often) is let go of first, top of the stack down; none of it is mounted, swap, open, or on a disk not named with --erase",
        disks.join(", ")
    ))];
    for st in steps {
        let why = format!("{} ({})", st.what(), st.stops.join(", "));
        let c = match &st.action {
            Action::Pool(n) => Cmd::new(&["zpool", "export", n]),
            Action::Crypt(n) => Cmd::new(&["cryptsetup", "close", n]),
            Action::Lvm { vg, pvs } => {
                let devices = pvs.join(",");
                Cmd::new(&lvm_argv("vgchange", &devices, &["--activate", "n", vg]))
            }
            Action::Md(n) => Cmd::new(&["mdadm", "--stop", &format!("/dev/{n}")]),
            Action::Dm(n) => Cmd::new(&["dmsetup", "remove", n]),
        };
        out.push(c.why(why));
    }
    out.push(
        Cmd::new(&["udevadm", "settle"])
            .why("udev done with what was let go of, before wipefs opens the disks O_EXCL"),
    );
    out
}

/// BYTES written on DEV from its byte AT.
fn write_bytes(dev: &str, at: usize, bytes: &[u8]) -> Cmd {
    let oct: String = bytes.iter().map(|b| format!("\\{b:03o}")).collect();
    Cmd::script(
        "printf \"$1\" | dd of=\"$2\" bs=1 seek=\"$3\" count=\"$4\" conv=notrunc status=none",
        &[oct.as_str(), dev, &at.to_string(), &bytes.len().to_string()],
    )
}

/// A LUKS cipher the partition stage tries before any disk is written
/// (`cipher_probes`), as the container's luksFormat will use it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CipherProbe {
    /// The LUKS version, 1 or 2.
    pub version: u8,
    pub cipher: String,
    /// The volume key's bits.
    pub bits: Option<u64>,
    /// LUKS2's encryption sector size (`--sector-size`).
    pub sector: Option<u64>,
}

/// The LUKS ciphers that aren't AES of LAYOUT's containers that RESTORED
/// says are on disks being restored (by the container's device name) and
/// that load makes and opens (`Builder::luks`), each once.  Not one that was
/// closed when the dump was made: load makes nothing on its partition, and
/// needs no cipher for that.  AES is every rescue kernel's (and
/// `cipher_null`, an OPAL drive's container, is no cipher to miss); another
/// (openKylin's sm4-xts-plain64, serpent, twofish, adiantum) may be missing
/// from the rescue's kernel or unusable by its cryptsetup.  The notes: a container
/// passed over, with why (a LUKS version that isn't 1 or 2; LUKS2 with
/// authenticated encryption, whose probe would need `--integrity` and a
/// dm-integrity format of its own).
pub(crate) fn non_aes_ciphers(
    layout: &Layout,
    restored: &dyn Fn(&str) -> bool,
) -> (Vec<CipherProbe>, Vec<String>) {
    let mut out: Vec<CipherProbe> = Vec::new();
    let mut notes: Vec<String> = Vec::new();
    for d in super::layout::all_devices(&layout.v) {
        let Some(c) = d
            .get("content")
            .filter(|c| c.get("type").and_then(Value::as_str) == Some("crypto_LUKS"))
        else {
            continue;
        };
        let name = s(d, "name").unwrap_or_default();
        let is_opened = layout.arr(&["storage", "dm_devices"]).iter().any(|dm| {
            let dm_name = dm.get_str("name").unwrap_or_default();
            dm.str_at(&["dm", "target"]) == Some("crypt")
                && layout.slaves(dm_name).first() == Some(&name)
                && layout.random_key_crypt(dm_name).is_none()
        });
        if !is_opened || !restored(&name) {
            continue;
        }
        let version = match s(c, "version").as_deref() {
            Some("1") => 1u8,
            Some("2") | None => 2,
            Some(v) => {
                notes.push(format!(
                    "LUKS on {name}: version {v:?}, neither 1 nor 2: no cipher probe before the disks are written"
                ));
                continue;
            }
        };
        let seg = c.at(&["segments", "0"]).cloned().unwrap_or(Value::Null);
        let (cipher, bits, sector) = if version == 1 {
            (s(c, "cipher"), num(c, "key_bits"), None)
        } else {
            let ks = luks_passphrase_keyslot(c);
            (
                s(&seg, "encryption"),
                num(&ks, "key_bits")
                    .or_else(|| c.at(&["keyslots", "0"]).and_then(|k| num(k, "key_bits"))),
                num(&seg, "sector_size"),
            )
        };
        let Some(cipher) = cipher.filter(|x| !x.is_empty() && !x.starts_with("aes-") && !x.starts_with("cipher_null")) else {
            continue;
        };
        if let Some(i) = s(&seg, "integrity").filter(|i| !i.is_empty()) {
            notes.push(format!(
                "LUKS2 on {name}: {cipher} with integrity {i}: no cipher probe before the disks are written (it would need --integrity and a dm-integrity format of its own)"
            ));
            continue;
        }
        let e = CipherProbe {
            version,
            cipher,
            bits,
            sector,
        };
        if !out.contains(&e) {
            out.push(e);
        }
    }
    (out, notes)
}

/// The partition stage's first steps for PROBES (`non_aes_ciphers`): a
/// throwaway container of each cipher, key and sector size made in
/// `RUN_DIR`, opened and closed, before anything is written to a disk, so
/// a rescue whose kernel or cryptsetup can't use it stops here, not after
/// wipefs.  Not `cryptsetup benchmark`: it goes through `AF_ALG` only,
/// which kernel 7.3's `af_alg_restrict` (1 by default) refuses for SM4,
/// where luksFormat and open fall back to dm-crypt
/// (docs/design/openkylin.md, "SM4 on the `BackOtter` rescue").  A close
/// that fails says so, not that the cipher is unusable.  The 17 MiB that
/// luksFormat writes (LUKS2's header and keyslots take 16) are written
/// first, so that a full /run is dd's error, not the cipher's.  Nothing for
/// an AES-only layout.
pub(crate) fn cipher_probes(probes: &[CipherProbe]) -> Vec<Cmd> {
    probes
        .iter()
        .map(|p| {
            let f = format!("{RUN_DIR}/cipher-probe.img");
            let n = "bko-holt-cipher-probe";
            let ks = p.bits.map(|b| format!(" --key-size={b}")).unwrap_or_default();
            let ss = p
                .sector
                .map(|b| format!(" --sector-size={b}"))
                .unwrap_or_default();
            let what = match p.bits {
                Some(b) => format!("{} ({b}-bit key)", p.cipher),
                None => p.cipher.clone(),
            };
            let q = shell_quote(&p.cipher);
            let ty = shell_quote(&format!("luks{}", p.version));
            let msg = shell_quote(&format!(
                "the rescue can't use the LUKS cipher {what} the source's container has: its kernel lacks it for dm-crypt, or its cryptsetup can't make a keyslot with it; nothing was written to a disk; restore from a rescue that has it"
            ));
            let closing = shell_quote(&format!(
                "the cipher probe's mapping {n} (LUKS cipher {what}, which works here) wouldn't close: close it (cryptsetup close {n}) and run the stage again; nothing was written to a disk"
            ));
            let script = format!(
                "f={f}; n={n}; trap 'cryptsetup close $n 2>/dev/null; rm -f $f' EXIT; cryptsetup close $n 2>/dev/null; mkdir -p -m 700 {RUN_DIR} && rm -f $f && dd if=/dev/zero of=$f bs=1M count=17 status=none && truncate -s 32M $f || exit 1; printf bko-holt-probe | cryptsetup luksFormat --batch-mode --type={ty} --cipher={q}{ks}{ss} --pbkdf=pbkdf2 --pbkdf-force-iterations=1000 --key-file=- $f && printf bko-holt-probe | cryptsetup open --key-file=- $f $n || {{ echo {msg} >&2; exit 1; }}; cryptsetup close $n || {{ echo {closing} >&2; exit 1; }}"
            );
            Cmd::new(&["sh", "-c", &script]).why(format!(
                "LUKS cipher {what}: the rescue makes, opens and closes a throwaway container with it before any disk is written"
            ))
        })
        .collect()
}

impl Builder<'_> {
    fn partition(&mut self) -> Vec<Cmd> {
        let restored = |n: &str| {
            self.disks_under(n)
                .iter()
                .any(|d| self.names.mapping.target_of(d).is_some())
        };
        let (probes, notes) = non_aes_ciphers(self.layout, &restored);
        self.notes.extend(notes);
        let mut out = cipher_probes(&probes);
        out.extend(release_cmds(&self.names.mapping.release));
        if let Some(fam) = self.fam {
            out.extend(self.other_partition(fam));
            return out;
        }
        for (src, tgt) in self.names.mapping.pairs.clone() {
            let Some(d) = self.layout.disk(&src) else {
                continue;
            };
            let dev = format!("/dev/{tgt}");
            // wipefs first: it opens the disk O_EXCL, so a disk with a
            // partition still mounted or held fails here, before dd (which
            // takes no such lock) writes anything.
            out.push(Cmd::new(&["wipefs", "--all", &dev]).why(format!(
                "{src} -> {dev}: clear the old table and signatures"
            )));
            out.extend(zero_disk(&dev));
            if d.table.is_none() {
                out.push(Cmd::note(format!(
                    "{src} has no partition table: its content goes on {dev} itself"
                )));
                continue;
            }
            if let Some(sector) = self
                .layout
                .device(&src)
                .and_then(crate::wholedisk::code_sector)
            {
                out.push(write_bytes(&dev, 0, &sector).why(format!(
                    "{src} has an MBR with no partition: its boot code and disk signature, as the source's"
                )));
                continue;
            }
            out.extend(zero_parts(d, &dev));
            out.push(
                Cmd::new(&["udevadm", "settle"])
                    .why(format!("udev done with {dev} before sfdisk takes it")),
            );
            // Where the table's end moves: the target's size, as found (the
            // dump's own where the scan gave none).
            let new_end = self.names.mapping.new_end(&src, d.size_bytes);
            match sfdisk_script(d, &tgt, new_end) {
                Ok(script) => out.push(
                    Cmd::new(&[
                        "sfdisk",
                        "--wipe",
                        "always",
                        "--wipe-partitions",
                        "always",
                        &dev,
                    ])
                    .input(script),
                ),
                Err(e) => self.problems.push(format!("{src}: {e}")),
            }
            // The names the script left out; before the protective MBR's
            // bytes below (writing a GPT, sfdisk writes its protective MBR).
            out.extend(sfdisk_late_names(d, &tgt));
            // A protective MBR marked active (Anaconda does so on BIOS, for
            // firmware that boots only an active partition); sfdisk's isn't.
            let qdev = shell_quote(&dev);
            let pmbr_active = self
                .layout
                .device(&src)
                .and_then(|v| {
                    v.at(&[
                        "partition_table",
                        "protective_mbr",
                        "entries",
                        "0",
                        "bootable",
                    ])
                })
                .and_then(Value::as_bool)
                == Some(true);
            // A hybrid MBR (or an 0xEE entry in another slot): the source's
            // four entries over sfdisk's (load/biosboot.rs), its active flags
            // with them.
            if let Some(c) = self.hybrid_mbr(&src, &dev) {
                out.push(c);
            } else if pmbr_active {
                out.push(Cmd::new(&["sh", "-c", &format!("printf '\\200' | dd of={qdev} bs=1 seek=446 count=1 conv=notrunc status=none")]).why("the protective MBR's entry active, as the source's"));
            }
            // A protective MBR with a disk signature (KIWI's images, MicroOS's:
            // bytes 440-443); sfdisk writes a GPT's as zero.
            if let Some(sig) = pmbr_signature(self.layout.device(&src)) {
                let oct: String = sig
                    .to_le_bytes()
                    .iter()
                    .map(|b| format!("\\{b:03o}"))
                    .collect();
                out.push(Cmd::new(&["sh", "-c", &format!("printf '{oct}' | dd of={qdev} bs=1 seek=440 count=4 conv=notrunc status=none")]).why(format!("the protective MBR's disk signature, {sig:08x}, as the source's")));
            }
            if d.parts.iter().any(|p| p.extended) {
                self.notes.push(format!("{src}: the extended partition and its EBRs are made by sfdisk; logical partitions keep their starts"));
            }
        }
        if !out.is_empty() {
            out.push(Cmd::new(&["udevadm", "settle"]));
        }
        out
    }
}

// ---- assemble -----------------------------------------------------------

enum Item {
    Md(Value),
    Luks(Value),
    Vg(Value),
    Pool(Value),
}

/// An item to assemble, the source devices it sits on, and the source
/// devices it makes with the node each gets here.
type Planned = (Item, Vec<String>, Vec<(String, String)>);

/// mdadm's name for a layout number sysfs gives.
pub fn md_layout_name(level: &str, n: u64) -> Option<String> {
    match level {
        "raid5" | "raid6" | "raid4" => Some(
            match n {
                0 => "left-asymmetric",
                1 => "right-asymmetric",
                2 => "left-symmetric",
                3 => "right-symmetric",
                4 => "parity-first",
                5 => "parity-last",
                _ => return None,
            }
            .to_string(),
        ),
        "raid10" => {
            let near = n & 0xff;
            let far = (n >> 8) & 0xff;
            let offset = n & 0x10000 != 0;
            Some(if offset {
                format!("o{far}")
            } else if far > 1 {
                format!("f{far}")
            } else {
                format!("n{near}")
            })
        }
        _ => None,
    }
}

/// The devices a pool's vdev tree names, and its vdev words: the first
/// run for `zpool create`, each later one for a `zpool add` after it.  A
/// single disk that follows a mirror or raidz (`zpool add -f` onto such a
/// pool) starts a new run: zpool reads a bare path after `mirror a b` as a
/// third member of that mirror (audit cmds-2), so the source's vdevs, in
/// its order, need the add.
fn vdev_words(
    names: &Names<'_>,
    tree: &Value,
    class: &str,
    runs: &mut Vec<Vec<String>>,
    leaves: &mut Vec<String>,
    problems: &mut Vec<String>,
    aside: &mut Vec<Aside>,
) {
    let Some(kids) = tree.as_object() else { return };
    if runs.is_empty() {
        runs.push(Vec::new());
    }
    let mut first = true;
    let mut after_group = false;
    for (name, v) in kids {
        let ty = v.get("vdev_type").and_then(Value::as_str).unwrap_or("disk");
        if first && !class.is_empty() {
            runs.last_mut().unwrap().push(class.to_string());
        }
        first = false;
        if after_group && matches!(ty, "disk" | "file" | "replacing" | "spare") {
            runs.push(if class.is_empty() {
                Vec::new()
            } else {
                vec![class.to_string()]
            });
            after_group = false;
        }
        let words = runs.last_mut().unwrap();
        match ty {
            "disk" | "file" => leaf(names, v, name, words, leaves, problems),
            "replacing" | "spare" => one_of(names, v, name, ty, words, leaves, problems, aside),
            "mirror" | "raidz" => {
                after_group = true;
                let word = name.split('-').next().unwrap_or(ty);
                words.push(if word == "raidz" {
                    "raidz1".to_string()
                } else {
                    word.to_string()
                });
                for (cn, c) in v
                    .get("vdevs")
                    .and_then(Value::as_object)
                    .into_iter()
                    .flatten()
                {
                    match c.get("vdev_type").and_then(Value::as_str) {
                        Some(cty @ ("replacing" | "spare")) => {
                            one_of(names, c, cn, cty, words, leaves, problems, aside);
                        }
                        _ => leaf(names, c, cn, words, leaves, problems),
                    }
                }
            }
            other => problems.push(format!(
                "ZFS vdev {name} is {other}; version 1 makes disk, mirror and raidz vdevs only"
            )),
        }
    }
}

/// A replacing-N or spare-N vdev, of a pool dumped during `zpool replace`
/// or with a hot spare in use (audit lead-2): `zpool create` takes neither
/// word, so it is made as the one device the pool has once that is over.
pub(crate) struct Aside {
    /// The vdev's name (replacing-0) and kind (replacing, spare).
    pub vdev: String,
    pub kind: String,
    /// The source device made in its place, and the others (source names).
    pub kept: Option<String>,
    pub left: Vec<String>,
    /// Of a spare in use whose original device was gone when the dump was
    /// made (audit lead-2's usual case): that device's path.  The spare is
    /// made in its place, and taken out of the pool's spares.
    pub gone: Option<String>,
}

/// Whether vdev V (`zpool status -j`) was gone when the dump was made: its
/// `not_present`, or a path the layout doesn't know on a vdev that wasn't
/// open.  Its path is the one it had; another device may have that name now.
fn vdev_gone(names: &Names<'_>, v: &Value, name: &str) -> bool {
    let flag = v.get("not_present").is_some_and(|x| {
        x.as_u64().is_some_and(|n| n != 0)
            || x.as_bool() == Some(true)
            || x.as_str().is_some_and(|t| t != "0" && !t.is_empty())
    });
    let path = v.get("path").and_then(Value::as_str).unwrap_or(name);
    // `zpool status`'s text names a missing device by its GUID
    // (`parse_zpool_status_text`), with no state.
    let guid_only = path.len() >= 10 && path.bytes().all(|b| b.is_ascii_digit());
    flag || (names.src_of_path(path).is_none()
        && (guid_only
            || matches!(
                v.get("state").and_then(Value::as_str),
                Some("CANT_OPEN" | "UNAVAIL" | "REMOVED" | "FAULTED")
            )))
}

/// The device of replacing or spare vdev V (named NAME, of kind TY) that
/// is made (`Aside`): of a replace, the new device (the last that the
/// layout knows), as the pool is once its resilver is done; of a spare in
/// use, the device it stands in for (the first), the spare staying the
/// pool's spare (its `spares` list has it).  When the device a spare
/// stands in for was gone (`vdev_gone`), the spare is made in its place,
/// as `zpool detach` of the gone device leaves the pool.  A gone device is
/// never made, nor set aside: its old name may be another device's now.
#[allow(clippy::too_many_arguments)]
fn one_of(
    names: &Names<'_>,
    v: &Value,
    name: &str,
    ty: &str,
    words: &mut Vec<String>,
    leaves: &mut Vec<String>,
    problems: &mut Vec<String>,
    aside: &mut Vec<Aside>,
) {
    let kids: Vec<(&String, &Value)> = v
        .get("vdevs")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(n, c)| (n, c))
        .collect();
    let src = |(n, c): &(&String, &Value)| {
        names.src_of_path(c.get("path").and_then(Value::as_str).unwrap_or(n))
    };
    let gone = |(n, c): &(&String, &Value)| vdev_gone(names, c, n);
    let usable = |k: &(&String, &Value)| !gone(k) && src(k).is_some();
    let mut instead = None;
    let pick = if ty == "replacing" {
        kids.iter()
            .rposition(usable)
            .unwrap_or(kids.len().saturating_sub(1))
    } else {
        match kids.first() {
            Some(k0) if gone(k0) => match kids.iter().skip(1).position(usable) {
                Some(i) => {
                    instead = Some(
                        k0.1.get("path")
                            .and_then(Value::as_str)
                            .unwrap_or(k0.0)
                            .to_string(),
                    );
                    i + 1
                }
                None => 0,
            },
            _ => 0,
        }
    };
    let Some((kn, k)) = kids.get(pick) else {
        problems.push(format!("ZFS vdev {name} has no devices in the dump"));
        return;
    };
    leaf(names, k, kn, words, leaves, problems);
    let kept = src(&kids[pick]);
    let mut left: Vec<String> = Vec::new();
    for (i, k) in kids.iter().enumerate() {
        if i == pick || gone(k) {
            continue;
        }
        if let Some(d) = src(k).filter(|d| Some(d) != kept.as_ref() && !left.contains(d)) {
            left.push(d);
        }
    }
    aside.push(Aside {
        vdev: name.to_string(),
        kind: ty.to_string(),
        kept,
        left,
        gone: instead,
    });
}

fn leaf(
    names: &Names<'_>,
    v: &Value,
    name: &str,
    words: &mut Vec<String>,
    leaves: &mut Vec<String>,
    problems: &mut Vec<String>,
) {
    let path = v.get("path").and_then(Value::as_str).unwrap_or(name);
    match names.src_of_path(path) {
        Some(src) => {
            leaves.push(src.clone());
            words.push(names.node(&src));
        }
        None => problems.push(format!("{VDEV}{path}{UNKNOWN}")),
    }
}

/// `leaf`'s problem with a vdev, around its path.
const VDEV: &str = "ZFS vdev ";
const UNKNOWN: &str = " isn't a device the layout knows";

/// `Builder::pool`'s problems with the classes of vdev of pool NAME (P) that
/// version 1 doesn't make.
fn unmade_classes(name: &str, p: &Value) -> Vec<String> {
    ["special", "dedup"]
        .iter()
        .filter(|k| p.at(&["vdevs", k]).is_some_and(|v| !v.is_null()))
        .map(|k| format!("ZFS pool {name} has {k} vdevs; version 1 doesn't make them"))
        .collect()
}

/// What `Builder::pool` refuses the plan for of the imported pool P's vdevs,
/// whatever the targets: asked of what it asks.
pub(crate) fn vdev_refusals(layout: &Layout, p: &Value) -> Vec<String> {
    let mapping = Mapping::default();
    let names = Names {
        layout,
        mapping: &mapping,
        made: BTreeMap::new(),
        nowhere: RefCell::default(),
    };
    let mut probs = vec![];
    let root = p.at(&["vdevs", "vdevs"]).and_then(Value::as_object);
    let root = root.and_then(|o| o.first()).and_then(|(_, r)| r.get("vdevs"));
    let more = ["logs", "l2cache", "spares", "special", "dedup"].map(|k| p.at(&["vdevs", k]));
    for t in root.into_iter().chain(more.into_iter().flatten()) {
        vdev_words(&names, t, "", &mut vec![], &mut vec![], &mut probs, &mut vec![]);
    }
    probs.extend(unmade_classes(&s(p, "name").unwrap_or_default(), p));
    probs
}

/// The paths of those that LAYOUT has no device for.  The dump says so, of
/// those on a disk it left out too (`crate::other::freebsd`).
pub(crate) fn unknown_vdevs(layout: &Layout, p: &Value) -> Vec<String> {
    vdev_refusals(layout, p)
        .iter()
        .filter_map(|t| t.strip_prefix(VDEV)?.strip_suffix(UNKNOWN))
        .map(str::to_string)
        .collect()
}

/// Pool properties `zpool create -o` can't or mustn't take.
/// (bootsize: illumos' zpool create -B, whose ESP the partition stage
/// writes as the source's instead.)
const POOL_PROPS_SKIP: [&str; 10] = [
    "cachefile",
    "altroot",
    "readonly",
    "bootfs",
    "guid",
    "load_guid",
    "name",
    "version",
    "health",
    "bootsize",
];

/// Whether the source records a `devid` or `phys_path` (a non-empty string)
/// for a vdev of pool P: in its labels' vdev tree (LABELS, the dump's
/// `pools_from_labels` entry) or in `zpool status -j`'s (P's `vdevs`).
/// A pool whose vdevs have none (a partition with no serial, say) is made
/// as before; one whose have is imported again (`Builder::pool_rescan`).
pub(crate) fn records_dev_strs(labels: Option<&Value>, p: &Value) -> bool {
    fn any(v: &Value) -> bool {
        match v {
            Value::Obj(kv) => kv.iter().any(|(k, x)| {
                (matches!(k.as_str(), "devid" | "phys_path")
                    && x.as_str().is_some_and(|s| !s.is_empty()))
                    || any(x)
            }),
            Value::Arr(a) => a.iter().any(any),
            _ => false,
        }
    }
    labels.and_then(|l| l.get("top_level_vdevs")).is_some_and(any)
        || p.get("vdevs").is_some_and(any)
}

/// A legacy pool's version (28, say): its `version` property when that's a
/// number other than 5000.  A feature-flags pool's is 5000, or `-` as
/// `zpool get -p` gives it.
fn legacy_pool_version(p: &Value) -> Option<u64> {
    let v = p
        .at(&["local_properties", "version"])
        .or_else(|| p.at(&["properties", "version"]))?;
    let n = v
        .as_u64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))?;
    (n != 5000).then_some(n)
}
/// A pool GUID as the dump has it (a string, or a number in older dumps),
/// as decimal text; None when it is missing, or no number (`-`): it goes
/// into zpool's argv.
pub(crate) fn guid_text(g: Option<&Value>) -> Option<String> {
    let g = g?;
    g.as_str()
        .map(str::to_string)
        .or_else(|| g.as_u64().map(|n| n.to_string()))
        .filter(|t| crate::sys::is_pool_id(t))
}

/// An imported pool's own GUID (`zpool get`'s guid), where the dump has it.
pub(crate) fn imported_guid(p: &Value) -> Option<String> {
    guid_text(p.at(&["properties", "guid"]))
}

/// Whether label record L (`pools_from_labels`) is a hot spare's or a cache
/// device's: OpenZFS's `vdev_aux_label_generate` gives them no pool name
/// or GUID, only their own, and the state spare (3) or l2cache (4).  They
/// are a pool's `spares` and `l2cache` vdevs, not a pool (audit zfs-6).
pub(crate) fn aux_label(l: &Value) -> bool {
    s(l, "name").is_none_or(|n| n.is_empty())
        && guid_text(l.get("pool_guid")).is_none()
        && matches!(l.get("state").and_then(Value::as_u64), Some(3 | 4))
}

/// What label record L (`storage.zfs.pools_from_labels`) is beside POOLS,
/// the imported ones (`label_pool`).
pub(crate) enum LabelPool<'a> {
    /// No pool of its own: a hot spare's or a cache device's (`aux_label`).
    Aux,
    /// One of POOLS.
    Imported,
    /// Another pool than this one of POOLS, which has its name; or than one
    /// that --leave-out-disk took (`left_out_namesake`, `Layout::drop_pools`).
    Namesake(&'a Value),
    /// None of POOLS: the dump has none of its settings or datasets, so
    /// load refuses it.
    NotImported,
}

/// By GUID where both have one: a stale exported pool of the same name (an
/// earlier install's rpool) isn't the imported one (audit zfs-3).
pub(crate) fn label_pool<'a>(l: &'a Value, pools: &'a [Value]) -> LabelPool<'a> {
    if aux_label(l) {
        return LabelPool::Aux;
    }
    let n = s(l, "name").unwrap_or_default();
    let named = |q: &Value| s(q, "name").as_deref() == Some(n.as_str());
    let g = guid_text(l.get("pool_guid"));
    let is = |q: &Value| match (&g, imported_guid(q)) {
        (Some(g), Some(qg)) => *g == qg,
        _ => named(q),
    };
    if pools.iter().any(is) {
        return LabelPool::Imported;
    }
    let namesake = pools.iter().find(|q| named(q)).or_else(|| l.get("left_out_namesake"));
    namesake.map_or(LabelPool::NotImported, LabelPool::Namesake)
}

/// The label records of the dump's ZFS section ZFS that `Builder::items`
/// refuses the dump for, as pools that weren't imported; DM, its dm devices.
/// The dump asks too, to say so (`report::idle_pool_warnings`).
pub(crate) fn unimported_pools<'a>(zfs: &'a Value, dm: &[Value]) -> Vec<&'a Value> {
    let pools = zfs.arr_at(&["tools", "imported_pools"]);
    zfs.arr_at(&["pools_from_labels"])
        .iter()
        .filter(|l| !super::rawvol::pool_in_raw_volumes(dm, l))
        .filter(|l| matches!(label_pool(l, pools), LabelPool::NotImported))
        .collect()
}

/// The devices of the imported pool P (`tools.imported_pools`): all its
/// vdevs', logs, caches and spares too, as LAYOUT names them, and the paths of
/// those it has none for.  Not one that was gone when the dump was made
/// (`vdev_gone`).
pub(crate) fn pool_devices(layout: &Layout, p: &Value) -> (Vec<String>, Vec<String>) {
    fn kids(v: &Value) -> impl Iterator<Item = (&str, &Value)> {
        let o = v.as_object().into_iter().flatten();
        o.map(|(n, x)| (n.as_str(), x))
    }
    let mapping = Mapping::default();
    let names = Names {
        layout,
        mapping: &mapping,
        made: BTreeMap::new(),
        nowhere: RefCell::default(),
    };
    let (mut known, mut unknown) = (Vec::new(), Vec::new());
    let classes = p.get("vdevs").into_iter().flat_map(kids);
    let mut todo: Vec<(&str, &Value)> = classes.flat_map(|(_, c)| kids(c)).collect();
    while let Some((name, v)) = todo.pop() {
        if let Some(below) = v.get("vdevs") {
            todo.extend(kids(below));
            continue;
        }
        let ty = v.get("vdev_type").and_then(Value::as_str).unwrap_or("disk");
        if !matches!(ty, "disk" | "file") || vdev_gone(&names, v, name) {
            continue;
        }
        let path = v.get("path").and_then(Value::as_str).unwrap_or(name);
        match names.src_of_path(path) {
            Some(d) => known.push(d),
            None => unknown.push(path.to_string()),
        }
    }
    // (In the tree's order.)
    known.reverse();
    unknown.reverse();
    (known, unknown)
}

/// Why load refuses a dump with the labels of pool NAME, which wasn't imported
/// when it was made.
fn not_imported(name: &str) -> String {
    format!(
        "ZFS pool {name} has labels on disk but wasn't imported when the dump was made, so its properties and datasets weren't recorded"
    )
}

/// A device with a pool's labels that has something else on it now
/// (`label_taken`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Taken {
    pub dev: String,
    /// Which labels, and what is on it.
    pub why: String,
    pub todo: String,
}

impl Taken {
    /// Load's problem, which no option answers.
    pub fn refusal(&self) -> String {
        format!("{}: {}, then dump and back up again", self.why, self.todo)
    }
}

/// The first device of label record L (`pools_from_labels`) that has something
/// else on it now, where load would make nothing there, or `--accept-empty`
/// would give that up with the pool: load and bko-backup refuse it, and take
/// nobody's yes.  Not the devices that the imported pools have now, nor, of
/// labels other than an unimported pool's, one that load makes as what it is
/// (a container, a disk with partitions).  (A spare's or an imported pool's
/// label on a device that the dump hasn't is nothing to refuse: no yes is
/// asked for there.)
pub fn label_taken(layout: &Layout, l: &Value) -> Option<Taken> {
    use crate::report::{Now, pool_device_taken};
    let pools = layout.v.arr_at(&["storage", "zfs", "tools", "imported_pools"]);
    if super::rawvol::pool_in_raw_volumes(layout.v.arr_at(&["storage", "dm_devices"]), l) {
        return None;
    }
    let kind = label_pool(l, pools);
    let on = l.arr_at(&["member_devices"]).iter();
    let on: Vec<String> = on.filter_map(Value::as_str).map(str::to_string).collect();
    let mut skip = Vec::new();
    if !matches!(kind, LabelPool::NotImported) {
        for q in pools {
            let (known, unknown) = pool_devices(layout, q);
            if !unknown.is_empty() && !matches!(kind, LabelPool::Namesake(_)) {
                return None;
            }
            skip.extend(known);
        }
        let parts = |d: &str| layout.device(d).map_or(&[][..], |d| d.arr_at(&["partitions"]));
        let whole = skip.iter().flat_map(|d| parts(d));
        let whole: Vec<String> = whole.filter_map(|p| s(p, "name")).collect();
        skip.extend(whole);
        let made = |d: &&String| {
            let zfs = layout.content(d).is_some_and(|c| c.get_str("type") == Some("zfs_member"));
            let there = layout.device(d).is_some() || !matches!(kind, LabelPool::Namesake(_));
            there && (!zfs || !parts(d).is_empty())
        };
        skip.extend(on.iter().filter(made).cloned());
    }
    let (dev, now) = pool_device_taken(&layout.v, &on, &skip)?;
    let holds = match &now {
        Now::InUse(used) => format!("is in use ({used})"),
        Now::Has(other) => format!("has the signature of {other} too"),
        Now::Gone => "isn't among the dump's devices".to_string(),
    };
    let n = s(l, "name").unwrap_or_default();
    let why = match &kind {
        LabelPool::NotImported => format!("{}; {dev}, which has its labels, {holds}", not_imported(&n)),
        LabelPool::Namesake(_) => format!(
            "{dev} has the labels of a ZFS pool {n} that wasn't imported when the dump was made (the imported {n} is another), and {holds}"
        ),
        LabelPool::Imported => format!(
            "{dev} has the labels of ZFS pool {n}, which was imported without it when the dump was made, and {holds}"
        ),
        LabelPool::Aux => format!(
            "{dev} has the label of a ZFS pool's spare or cache device, but is none of an imported pool, and {holds}"
        ),
    };
    let anew = format!(
        "save what {dev} holds, clear those labels (`zpool labelclear -f /dev/{dev}`) and make {dev} anew"
    );
    let pool = matches!(kind, LabelPool::NotImported | LabelPool::Namesake(_));
    let todo = match now {
        Now::Gone => format!("find out what {dev} is"),
        Now::Has(t) if t == "linux_raid_member" => format!("start the array that {dev} is a member of"),
        Now::InUse(_) if pool => format!("don't import that pool, which would destroy what {dev} holds now: {anew}"),
        Now::Has(_) if pool => format!(
            "make sure which of the two {dev} holds; if it is that pool, import it; if not, don't, which would destroy what {dev} holds: {anew}"
        ),
        _ => anew,
    };
    Some(Taken { dev, why, todo })
}

/// The volumes of the pool POOL that are devices in LAYOUT: (zdN, dataset).
pub(crate) fn zvols_of(layout: &Layout, pool: &str) -> Vec<(String, String)> {
    let mut out = vec![];
    for d in layout.arr(&["storage", "disks"]) {
        let Some(name) = s(d, "name") else { continue };
        for l in d
            .get("links")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if let Some(ds) = zvol_of(l).filter(|ds| ds.split('/').next() == Some(pool)) {
                out.push((name.clone(), ds));
            }
        }
    }
    out
}

/// Dataset properties `zfs create -o` can't take.
const DS_PROPS_SKIP: [&str; 7] = [
    "pbkdf2salt",
    "objsetid",
    "guid",
    "createtxg",
    "keystatus",
    "encryptionroot",
    "mounted",
];

/// An LVM metadata value in its text format.
fn lvm_text(v: &Value, indent: usize, out: &mut String) {
    let pad = "\t".repeat(indent);
    if let Value::Obj(kv) = v {
        for (k, x) in kv {
            match x {
                Value::Obj(_) => {
                    *out += &format!("{pad}{k} {{\n");
                    lvm_text(x, indent + 1, out);
                    *out += &format!("{pad}}}\n");
                }
                Value::Null => {}
                _ => *out += &format!("{pad}{k} = {}\n", lvm_scalar(x)),
            }
        }
    }
}

fn lvm_scalar(v: &Value) -> String {
    match v {
        Value::Str(s) => format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\"")),
        Value::Arr(a) => format!(
            "[{}]",
            a.iter().map(lvm_scalar).collect::<Vec<_>>().join(", ")
        ),
        Value::UInt(n) => n.to_string(),
        Value::Int(n) => n.to_string(),
        Value::Bool(b) => u8::from(*b).to_string(),
        Value::Float(f) => f.to_string(),
        _ => "\"\"".into(),
    }
}

/// A thin pool of a volume group's, as load makes it again with lvcreate
/// once vgcfgrestore has restored the rest of the group
/// (docs/design/vanillaos.md, "Thin pools in `load`").
#[derive(Debug, Clone, PartialEq)]
pub struct ThinPool {
    pub name: String,
    /// The pool's data and metadata LVs (`POOL_tdata`, `POOL_tmeta`), in bytes.
    pub data_bytes: u64,
    pub meta_bytes: u64,
    /// The data LV's stripes (count, stripe size in bytes) when it is
    /// striped across more than one PV.
    pub data_stripes: Option<(u64, u64)>,
    /// The segment's `chunk_size` and discards, where the dump has them;
    /// `zero_new_blocks`, which lvm2 writes only when it is on; the pool LV's
    /// `ERROR_WHEN_FULL` flag.
    pub chunk_bytes: Option<u64>,
    pub discards: Option<String>,
    pub zero: bool,
    pub error_when_full: bool,
    pub attrs: LvAttrs,
    /// Its thin LVs: those without an origin in the source's `device_id`
    /// order, then the snapshots, each after its origin.
    pub thins: Vec<ThinLv>,
    /// How much of its data and metadata the source had in use (the dump's
    /// `data_used_bytes` and `metadata_used_bytes`, from the pool's
    /// `dmsetup status`), where the dump has them.
    pub data_used: Option<u64>,
    pub meta_used: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ThinLv {
    pub name: String,
    /// Its virtual size.
    pub bytes: u64,
    pub device_id: u64,
    pub attrs: LvAttrs,
    /// The thin LV it is a snapshot of, in the same pool (docs/design/qubes.md,
    /// Gate 2): made by `lvcreate -s` in the restore stage, once its origin's
    /// content is there (load/rawvol.rs).
    pub origin: Option<String>,
}

/// What of an LV's own lvcreate doesn't set from its sizes: its tags, its
/// `ACTIVATION_SKIP` flag and read-only permission (no WRITE in its status).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LvAttrs {
    pub tags: Vec<String>,
    pub activation_skip: bool,
    pub read_only: bool,
}

impl LvAttrs {
    fn of(lv: &Value) -> Self {
        let list = |k: &str| {
            lv.get(k)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
        };
        let has = |f: &str| {
            list("status")
                .iter()
                .chain(list("flags").iter())
                .any(|x| x.as_str() == Some(f))
        };
        Self {
            tags: list("tags")
                .iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect(),
            activation_skip: has("ACTIVATION_SKIP"),
            read_only: lv.get("status").is_some() && !has("WRITE"),
        }
    }
}

/// A volume group's thin provisioning: its pools, whether lvcreate makes a
/// pool metadata spare (as the source had an `lvolN_pmspare`), why not when
/// the source's was too small to make again, and every LV `vg_metadata`
/// leaves out (the pools, their data and metadata LVs, their thin LVs and
/// the spare).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Thin {
    pub pools: Vec<ThinPool>,
    pub spare: bool,
    pub spare_note: Option<String>,
    pub dropped: Vec<String>,
    /// The pools and thin LVs with no autoactivation (their
    /// `NOAUTOACTIVATE` flag: `--setautoactivation n`, Proxmox's guests').
    pub no_autoactivation: BTreeSet<String>,
}

impl Thin {
    /// The pool or thin LV LV's autoactivation.
    fn autoactivation(&mut self, lv: &Value) {
        let off = [lv.get("status"), lv.get("flags")]
            .into_iter()
            .flatten()
            .filter_map(Value::as_array)
            .flatten()
            .any(|x| x.as_str() == Some("NOAUTOACTIVATE"));
        if let Some(n) = s(lv, "name").filter(|_| off) {
            self.no_autoactivation.insert(n);
        }
    }
}

/// `lvchange --setautoactivation n` of FULL (`VG/LV`), which has no
/// autoactivation on the source.  Only such an LV gets one, and after it is
/// made: lvcreate refuses the option with thin pools, thin LVs and snapshots
/// (LVM 2.03.31 as Debian has it; Proxmox patches that), and a thin snapshot
/// doesn't take the flag from its origin.  vgcfgrestore keeps the group's own
/// flag and its other LVs'.  The flag stops autoactivation (`-aay`) alone:
/// load's own `--activate y` activates such an LV like any other.
pub(crate) fn no_autoactivation<'a>(devices: &'a str, full: &'a str) -> Vec<&'a str> {
    lvm_argv("lvchange", devices, &["--setautoactivation", "n", full])
}

fn lv_segments(lv: &Value) -> Vec<Value> {
    lv.get("segments")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// The volume group's thin pools and thin LVs.  Refused: a thin LV with an
/// external origin, a thin snapshot whose origin isn't a thin LV of the same
/// pool in the dump, a pool whose data
/// or metadata LV isn't linear or striped (RAID, cache), a striped metadata
/// LV, data stripes that differ between segments, a pool LV on a PV that
/// isn't allocatable, a pool or thin LV that isn't one segment, and a thin
/// LV whose pool isn't in the group.  And a group whose sizes can't be
/// counted (sizes.rs `vg_impossible`).
pub fn thin_of(vg: &Value) -> Result<Thin, String> {
    let name = s(vg, "name").unwrap_or_default();
    // No sum or product of the group's sizes below is past a u64 then.
    if let Some(why) = super::sizes::vg_impossible(vg) {
        return Err(why);
    }
    let ext = num(vg, "extent_size_bytes").unwrap_or(0);
    let lvs = vg
        .get("logical_volumes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let pvs = vg
        .get("physical_volumes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let by_name = |n: &str| lvs.iter().find(|l| s(l, "name").as_deref() == Some(n));
    let ty_of = |seg: &Value| {
        seg.get("type")
            .and_then(Value::as_str)
            .unwrap_or("?")
            .to_string()
    };
    // The PVs a striped segment sits on that lvcreate can't allocate on.
    let unallocatable = |seg: &Value| -> Vec<String> {
        let on = seg
            .get("stripes")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        on.iter()
            .step_by(2)
            .filter_map(|x| x.as_str())
            .filter(|pv| {
                !pvs.iter().any(|p| {
                    s(p, "name").as_deref() == Some(pv)
                        && p.get("status")
                            .and_then(Value::as_array)
                            .is_some_and(|a| a.iter().any(|x| x.as_str() == Some("ALLOCATABLE")))
                })
            })
            .map(str::to_string)
            .collect()
    };
    let mut t = Thin::default();
    for lv in &lvs {
        let ln = s(lv, "name").unwrap_or_default();
        let segs = lv_segments(lv);
        if !segs.iter().any(|g| ty_of(g) == "thin-pool") {
            continue;
        }
        if segs.len() != 1 {
            return Err(format!(
                "thin pool {name}/{ln} has {} segments; version 1 makes a pool of one",
                segs.len()
            ));
        }
        let seg = &segs[0];
        // A sub-LV's size, and its stripes (count, stripe size) when more
        // than one.
        let mut size = |key: &str, what: &str| -> Result<(u64, Option<(u64, u64)>), String> {
            let sub = s(seg, key)
                .ok_or_else(|| format!("thin pool {name}/{ln} doesn't name its {what} LV"))?;
            let l = by_name(&sub).ok_or_else(|| {
                format!("thin pool {name}/{ln}'s {what} LV {sub} isn't in the group")
            })?;
            let mut extents = 0;
            let mut stripes: Vec<(u64, u64)> = vec![];
            for g in lv_segments(l) {
                let ty = ty_of(&g);
                if ty != "striped" {
                    return Err(format!(
                        "thin pool {name}/{ln}'s {what} LV {sub} has a {ty} segment; version 1 makes thin pools on linear and striped LVs only (not RAID or cache)"
                    ));
                }
                if let Some(pv) = unallocatable(&g).first() {
                    return Err(format!(
                        "thin pool {name}/{ln}'s {what} LV {sub} is on {pv}, which isn't allocatable (pvchange -x n): lvcreate can't make it there again"
                    ));
                }
                extents += num(&g, "extent_count").unwrap_or(0);
                stripes.push((
                    num(&g, "stripe_count").unwrap_or(1).max(1),
                    num(&g, "stripe_size").unwrap_or(0) * 512,
                ));
            }
            stripes.dedup();
            let striped = match stripes.as_slice() {
                [] | [(1, _)] => None,
                [one] => Some(*one),
                _ => {
                    return Err(format!(
                        "thin pool {name}/{ln}'s {what} LV {sub} has segments of different stripes; version 1 makes a pool's data LV with one stripe count and size"
                    ));
                }
            };
            t.dropped.push(sub);
            Ok((extents * ext, striped))
        };
        let (data_bytes, data_stripes) = size("pool", "data")?;
        let (meta_bytes, meta_stripes) = size("metadata", "metadata")?;
        if let Some((n, _)) = meta_stripes {
            return Err(format!(
                "thin pool {name}/{ln}'s metadata LV is striped across {n} PVs; version 1 makes a pool's metadata LV linear only"
            ));
        }
        t.dropped.push(ln.clone());
        t.pools.push(ThinPool {
            name: ln,
            data_bytes,
            meta_bytes,
            data_stripes,
            chunk_bytes: num(seg, "chunk_size").map(|c| c * 512),
            discards: s(seg, "discards"),
            zero: num(seg, "zero_new_blocks").is_some_and(|z| z != 0),
            error_when_full: [lv.get("status"), lv.get("flags")]
                .into_iter()
                .flatten()
                .filter_map(Value::as_array)
                .flatten()
                .any(|x| x.as_str() == Some("ERROR_WHEN_FULL")),
            attrs: LvAttrs::of(lv),
            thins: vec![],
            data_used: num(lv, "data_used_bytes"),
            meta_used: num(lv, "metadata_used_bytes"),
        });
        t.autoactivation(lv);
    }
    for lv in &lvs {
        let ln = s(lv, "name").unwrap_or_default();
        let segs = lv_segments(lv);
        if !segs.iter().any(|g| ty_of(g) == "thin") {
            continue;
        }
        if segs.len() != 1 {
            return Err(format!(
                "thin LV {name}/{ln} has {} segments; version 1 makes a thin LV of one",
                segs.len()
            ));
        }
        let seg = &segs[0];
        if let Some(o) = s(seg, "external_origin") {
            return Err(format!(
                "thin LV {name}/{ln} has the external origin {o}; version 1 doesn't make thin LVs with one"
            ));
        }
        let pool = s(seg, "thin_pool").unwrap_or_default();
        let Some(p) = t.pools.iter_mut().find(|p| p.name == pool) else {
            return Err(format!(
                "thin LV {name}/{ln}'s pool {pool} isn't a thin pool in the group"
            ));
        };
        p.thins.push(ThinLv {
            name: ln.clone(),
            bytes: num(seg, "extent_count").unwrap_or(0) * ext,
            device_id: num(seg, "device_id").unwrap_or(0),
            attrs: LvAttrs::of(lv),
            origin: s(seg, "origin"),
        });
        t.autoactivation(lv);
        t.dropped.push(ln);
    }
    for p in &mut t.pools {
        p.thins = thin_forest(&name, &p.name, std::mem::take(&mut p.thins))?;
    }
    // The spare: lvcreate makes its own for a pool (with
    // --poolmetadataspare y), sized for the largest pool's metadata.  One
    // the source had smaller than that (the metadata grown since) gave
    // back fewer extents than the new one takes: it is made only where the
    // group's free extents cover the difference.
    if !t.pools.is_empty() {
        let mut spare_bytes = 0;
        for lv in &lvs {
            let ln = s(lv, "name").unwrap_or_default();
            let visible = lv
                .get("status")
                .and_then(Value::as_array)
                .is_some_and(|a| a.iter().any(|x| x.as_str() == Some("VISIBLE")));
            if ln.ends_with("_pmspare") && !visible {
                for g in lv_segments(lv) {
                    if let Some(pv) = unallocatable(&g).first() {
                        return Err(format!(
                            "the pool metadata spare {name}/{ln} is on {pv}, which isn't allocatable (pvchange -x n): lvcreate can't make it there again"
                        ));
                    }
                    spare_bytes += num(&g, "extent_count").unwrap_or(0) * ext;
                }
                t.spare = true;
                t.dropped.push(ln);
            }
        }
        let meta = t.pools.iter().map(|p| p.meta_bytes).max().unwrap_or(0);
        if t.spare && spare_bytes < meta {
            let total: u64 = pvs.iter().filter_map(|p| num(p, "pe_count")).sum::<u64>() * ext;
            let used: u64 = lvs
                .iter()
                .flat_map(lv_segments)
                .filter(|g| ty_of(g) == "striped")
                .filter_map(|g| num(&g, "extent_count"))
                .sum::<u64>()
                * ext;
            let free = total.saturating_sub(used);
            if free < meta - spare_bytes {
                t.spare = false;
                t.spare_note = Some(format!(
                    "volume group {name}: its pool metadata spare ({}) is smaller than the largest pool's metadata ({}), and the group's {} free can't make up the {} a new one takes: the pools are made without a spare (--poolmetadataspare n); `lvconvert --repair` needs one, which `lvconvert --poolmetadataspare y` makes once there is room",
                    crate::report::human(spare_bytes),
                    crate::report::human(meta),
                    crate::report::human(free),
                    crate::report::human(meta - spare_bytes),
                ));
            }
        }
    }
    Ok(t)
}

/// A pool's thin LVs in the order load makes them: a forest from their
/// origin links, the roots (no origin) in `device_id` order, then each
/// snapshot after its origin, breadth first (a chain of revisions oldest
/// first), siblings in `device_id` order.  A snapshot whose origin isn't a
/// thin LV of this pool, or a loop of origins, is refused.
pub fn thin_forest(vg: &str, pool: &str, mut thins: Vec<ThinLv>) -> Result<Vec<ThinLv>, String> {
    thins.sort_by_key(|l| l.device_id);
    for l in &thins {
        if let Some(o) = &l.origin {
            if !thins.iter().any(|x| &x.name == o) {
                return Err(format!(
                    "thin LV {vg}/{} is a thin snapshot of {o}, which isn't a thin LV of pool {pool} in the dump: bko-holt load can't make it without its origin",
                    l.name
                ));
            }
        }
    }
    let mut out: Vec<ThinLv> = Vec::new();
    let mut left = thins;
    loop {
        let before = out.len();
        let ready: Vec<usize> = (0..left.len())
            .filter(|&i| {
                left[i]
                    .origin
                    .as_ref()
                    .is_none_or(|o| out.iter().any(|x| &x.name == o))
            })
            .collect();
        for i in ready.into_iter().rev() {
            out.push(left.remove(i));
        }
        // (Each round's newly ready ones, in device_id order.)
        out[before..].sort_by_key(|l| l.device_id);
        if left.is_empty() {
            return Ok(out);
        }
        if out.len() == before {
            return Err(format!(
                "thin LVs {} in {vg}/{pool} are snapshots of each other in a loop",
                left.iter()
                    .map(|l| l.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
}

/// A size for an LVM command, exact: MiB where it is a whole number of
/// them, else KiB, else 512-byte sectors.
pub(crate) fn lvm_size(bytes: u64) -> String {
    if bytes % (1 << 20) == 0 {
        format!("{}m", bytes >> 20)
    } else if bytes % 1024 == 0 {
        format!("{}k", bytes >> 10)
    } else {
        format!("{}s", bytes / 512)
    }
}

/// The tags of a group or an LV in the dump (`tags`, there only where it
/// has some), as the metadata text has them: None where it has none.
fn tags_of(v: &Value) -> Option<Value> {
    v.get("tags")
        .filter(|t| t.as_array().is_some_and(|a| !a.is_empty()))
        .cloned()
}

/// The volume group as `vgcfgrestore` reads it, from the dump's view of it:
/// without its thin pools and thin LVs (`thin_of`'s `dropped`), which
/// lvcreate makes after it.  The group's and its LVs' tags are in it, so
/// vgcfgrestore puts them back.  Err when the group's, a PV's or an LV's name
/// isn't one LVM would make (`sys::safe_lvm_name`): the group's names a
/// file under `RUN_DIR/lvm`, and all of them are LVM's argv (ext-audit 001).
/// Err too when an ID in it isn't one LVM reads (`sys::safe_lvm_id`):
/// pvcreate and vgcfgrestore would refuse it, after the wipe.
/// At the dump's seqno; load writes `vg_metadata_at` (`restore_seqno`).
pub fn vg_metadata(vg: &Value) -> Result<String, String> {
    vg_metadata_at(vg, num(vg, "seqno").unwrap_or(1))
}

/// The seqno of the metadata file vgcfgrestore reads, so that the group
/// comes out at the source's own SOURCE after vgcfgrestore and the WRITES
/// metadata changes that follow it: each commits once more (vgcfgrestore
/// writes the file's seqno + 1, an lvchange of a flag + 1; LVM 2.03.31).
/// Not one more: the restored root's /etc/lvm/backup/VG is the source's, at
/// SOURCE, and the first LVM command on the restored system that sees the
/// group at another seqno (its boot's `vgchange -aay --autoactivation
/// event`, even a `vgs`) archives that file and the group into
/// /etc/lvm/archive, which it makes, and writes the backup anew (LVM's
/// check_current_backup; BackShot1, Xubuntu 26.04 on x13).  0 at the least.
pub(crate) fn restore_seqno(source: Option<u64>, writes: u64) -> u64 {
    source.unwrap_or(1).saturating_sub(1 + writes)
}

/// Close's check that volume group NAME (its PVs DEVICES) ends at the
/// source's seqno WANT, the last of its metadata commits done: a warning
/// (on the terminal too: `warns`) where it doesn't, or where vgs fails,
/// never a failure.  The commits `restore_seqno` counts are lvm2 2.03.31's;
/// the rescue system's LVM may commit otherwise, and a resumed load's open
/// and close run the lvchanges again, which it doesn't count.
pub(crate) fn seqno_check(name: &str, devices: &str, want: u64) -> Cmd {
    let vgs = lvm_argv("vgs", devices, &["--noheadings", "-o", "vg_seqno", name])
        .iter()
        .map(|w| shell_quote(w))
        .collect::<Vec<_>>()
        .join(" ");
    let failed = shell_quote(&format!(
        "warning: volume group {name}: vgs failed, so its seqno isn't checked against the source's {want}"
    ));
    let differs = shell_quote(&format!(
        "warning: volume group {name} is at seqno %s, not the source's {want} (a resumed load's open and close add to it, or this LVM commits otherwise than bko-holt counts): the restored /etc/lvm/backup/{name} is at {want}, so the restored system's first LVM command writes that file anew and archives it in /etc/lvm/archive\\n"
    ));
    Cmd::new(&[
        "sh",
        "-c",
        &format!(
            "n=$({vgs}) || {{ echo {failed} >&2; exit 0; }}; n=$(echo $n); [ \"$n\" = {want} ] || printf {differs} \"$n\" >&2; true"
        ),
    ])
    .warns()
    .may_lack(&["vgs"])
    .why(format!(
        "volume group {name}: at the source's seqno {want}, as its restored /etc/lvm/backup has it"
    ))
}

/// `vg_metadata` with SEQNO for the group's seqno.
pub(crate) fn vg_metadata_at(vg: &Value, seqno: u64) -> Result<String, String> {
    use crate::json::Obj;
    let lvm_name = |what: &str, n: String| {
        if crate::sys::safe_lvm_name(&n) {
            Ok(n)
        } else {
            Err(format!(
                "{what} {n:?} isn't a name LVM makes (1 to 127 of A-Z a-z 0-9 + _ . -, not . or .., no leading -)"
            ))
        }
    };
    let lvm_id = |what: &str, v: &Value| match s(v, "id") {
        Some(id) if !crate::sys::safe_lvm_id(&id) => Err(format!(
            "{what} ID {id:?} isn't one LVM takes (32 of A-Z a-z 0-9 ! #, hyphens not counted): pvcreate or vgcfgrestore would refuse it, after the disk is wiped; check the source and dump it again"
        )),
        _ => Ok(v.get("id").cloned().unwrap_or(Value::Null)),
    };
    let name = lvm_name(
        "the name",
        s(vg, "name").ok_or("a volume group without a name")?,
    )?;
    let ext = num(vg, "extent_size_bytes").ok_or("no extent size")? / 512;
    let thin = thin_of(vg)?;
    let mut pvs = Obj::new();
    for pv in vg
        .get("physical_volumes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let pn = lvm_name("PV", s(pv, "name").ok_or("a PV without a name")?)?;
        // vgcfgrestore takes a PV without a size, never one without this.
        if num(pv, "pe_start_bytes").is_none() {
            return Err(format!(
                "the dump doesn't give where {pn}'s extents start (pe_start_bytes)"
            ));
        }
        pvs.put(
            &pn,
            Obj::new()
                .set("id", lvm_id(&format!("PV {pn}'s"), pv)?)
                .set(
                    "device",
                    pv.get("device_hint").cloned().unwrap_or(Value::Null),
                )
                .set(
                    "status",
                    pv.get("status").cloned().unwrap_or(Value::Arr(vec![])),
                )
                .set("flags", Value::Arr(vec![]))
                .set("dev_size", num(pv, "dev_size_bytes").map(|b| b / 512))
                .set("pe_start", num(pv, "pe_start_bytes").map(|b| b / 512))
                .set("pe_count", num(pv, "pe_count"))
                .build(),
        );
    }
    let mut lvs = Obj::new();
    for lv in vg
        .get("logical_volumes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let ln = lvm_name("LV", s(lv, "name").ok_or("an LV without a name")?)?;
        if thin.dropped.contains(&ln) {
            continue;
        }
        let segs = lv
            .get("segments")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for seg in &segs {
            let ty = seg.get("type").and_then(Value::as_str).unwrap_or("?");
            if ty != "striped" {
                return Err(format!(
                    "LV {name}/{ln} has a {ty} segment; version 1 makes linear and striped LVs only"
                ));
            }
        }
        let mut status: Vec<Value> = lv
            .get("status")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|x| x.as_str() != Some("ACTIVATION_SKIP"))
            .collect();
        if lv.get("status").is_some() && !status.iter().any(|x| x.as_str() == Some("WRITE")) {
            let idx = status
                .iter()
                .position(|x| x.as_str() == Some("READ"))
                .map_or(0, |i| i + 1);
            status.insert(idx, Value::Str("WRITE".into()));
        }
        let flags: Vec<Value> = lv
            .get("flags")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|x| x.as_str() != Some("ACTIVATION_SKIP"))
            .collect();
        let mut o = Obj::new()
            .set("id", lvm_id(&format!("LV {ln}'s"), lv)?)
            .set("status", Value::Arr(status))
            .set("flags", Value::Arr(flags))
            .set_some("tags", tags_of(lv))
            .set(
                "creation_host",
                lv.get("creation_host").cloned().unwrap_or(Value::Null),
            )
            .set(
                "creation_time",
                lv.get("creation_time").cloned().unwrap_or(Value::Null),
            )
            .set("segment_count", segs.len() as u64);
        for (i, seg) in segs.into_iter().enumerate() {
            o.put(&format!("segment{}", i + 1), seg);
        }
        lvs.put(&ln, o.build());
    }
    let body = Obj::new()
        .set("id", lvm_id("its", vg)?)
        .set("seqno", seqno)
        .set("format", s(vg, "format").unwrap_or("lvm2".into()))
        .set(
            "status",
            vg.get("status").cloned().unwrap_or(Value::Arr(vec![])),
        )
        .set(
            "flags",
            vg.get("flags").cloned().unwrap_or(Value::Arr(vec![])),
        )
        .set_some("tags", tags_of(vg))
        .set("extent_size", ext)
        .set("max_lv", num(vg, "max_lv").unwrap_or(0))
        .set("max_pv", num(vg, "max_pv").unwrap_or(0))
        .set("metadata_copies", num(vg, "metadata_copies").unwrap_or(0))
        .set("physical_volumes", pvs)
        .set("logical_volumes", lvs);
    let doc = Obj::new()
        .set(&name, body)
        .set("contents", "Text Format Volume Group")
        .set("version", 1u64)
        .set("description", "made by bko-holt load from a bko-holt dump")
        .set(
            "creation_host",
            vg.get("creation_host").cloned().unwrap_or(Value::Null),
        )
        .set(
            "creation_time",
            vg.get("creation_time").cloned().unwrap_or(Value::Null),
        )
        .build();
    let mut out = String::new();
    lvm_text(&doc, 0, &mut out);
    Ok(out)
}

impl Builder<'_> {
    /// A plan problem, unless it's listed already (two stages that check
    /// the same thing).
    pub(crate) fn problem_once(&mut self, p: String) {
        if !self.problems.contains(&p) {
            self.problems.push(p);
        }
    }

    /// A coded plan problem (codes.rs): its text among the others, its
    /// code beside them.
    pub(crate) fn coded(&mut self, p: Problem) {
        self.problems.push(p.text.clone());
        self.codes.push(p);
    }

    /// `problem_once`, coded.
    pub(crate) fn problem_once_coded(&mut self, p: Problem) {
        if !self.problems.contains(&p.text) {
            self.coded(p);
        }
    }

    /// The key group of the LUKS container `OPEN_AS` (holt-json.md, the
    /// plan's keys): the source asked once at boot for every container
    /// whose crypttab line has `keyscript=decrypt_keyctl` and the same key
    /// name, so they're one group, named by the first of them met; any
    /// other container is a group of its own.
    pub(crate) fn key_group(&self, open_as: &str, uuid: Option<&str>) -> String {
        let Some(mine) = self
            .layout
            .crypttab_entry(open_as, uuid)
            .and_then(Self::keyctl_key)
        else {
            return open_as.to_string();
        };
        for k in self.key_asks.iter().filter(|k| k.kind == "luks") {
            let Some(name) = k.names.first() else {
                continue;
            };
            if self
                .layout
                .crypttab_entry(name, None)
                .and_then(Self::keyctl_key)
                .as_deref()
                == Some(mine.as_str())
            {
                return k.group.clone();
            }
        }
        open_as.to_string()
    }

    /// What load does with the key file mkinitcpio's encrypt hook opens
    /// the LUKS device NAME (opened as OPEN_AS) with by itself
    /// (`Layout::encrypt_hook_key`), when crypttab gives it none: None when
    /// it isn't the hook's container (or crypttab names a key file: that
    /// one is crypttab's, `restored_key_files`), else `Add` the file's
    /// keyslot or a `Note` saying why not.  The format and the boot stage
    /// ask the same, so they agree.
    ///
    /// The hook's container: a `cryptdevice=` value whose device part
    /// names the container's LUKS device (by `UUID=`, `PARTUUID=`,
    /// `LABEL=` or a /dev path the dump records for it; the mapper name
    /// after it isn't trusted: a stale or foreign entry could carry it),
    /// and the container under / (the hook opens the one root= is on).
    /// The stock hook honours one `cryptdevice=`: should the boot entries
    /// name two containers under /, neither gets a keyslot (a note says
    /// so); entries naming no container, or one not under /, are stale or
    /// another's and are left out.  Its keyslot only when the source's
    /// header had two keyslots or more that no token holds (LUKS1's active
    /// ones): the passphrase's and the key file's, as pearOS's Calamares
    /// makes them; with one, the key file had none of its own there.
    ///
    /// dracut's the same way (`boot.initramfs.dracut_key`, `MocaccinoOS`'s
    /// Calamares: crypttab's key field `none`, /crypto_keyfile.bin in
    /// `install_items` and in the LUKS1 root's second keyslot), but for
    /// which containers and on what evidence: each container under / an
    /// `rd.luks.uuid=` names (dracut opens them all, so no one-container
    /// rule), and only one the key file opened when the dump tried it
    /// (`dracut_key.opens`), never by a keyslot count; a dump that didn't
    /// try (older, or without root) gives a note and no keyslot, and one
    /// that tried, where the file didn't open it or the answer isn't known
    /// (null), `Refused`.
    pub(crate) fn encrypt_hook_key(&self, name: &str, open_as: &str) -> Option<HookKey> {
        // dracut's key file: only on the systems approved for it (`dracut_key_restored`).
        if !self.dracut_key_restored() {
            return None;
        }
        let dm = self
            .layout
            .arr(&["storage", "dm_devices"])
            .iter()
            .find(|d| d.get("name").and_then(Value::as_str) == Some(name));
        let dm_name = dm
            .and_then(|d| d.at(&["dm", "dm_name"]))
            .and_then(Value::as_str)
            .unwrap_or(open_as);
        let uuid = self.luks_uuid_of(name);
        let tab = self
            .layout
            .crypttab_entry(dm_name, uuid.as_deref())
            .or_else(|| self.layout.crypttab_entry(open_as, uuid.as_deref()));
        // The dump's `dracut_key.opens` leaves out the container this
        // finds a key for, by the same rule (`layout::crypttab_line`).
        if tab.is_some_and(crate::load::layout::crypttab_gives_key) {
            return None;
        }
        let (file, present, values, dracut) = self.layout.encrypt_hook_key()?;
        let root = self
            .layout
            .arr(&["storage", "mounts"])
            .iter()
            .find(|m| m.get("target").and_then(Value::as_str) == Some("/"))
            .and_then(|m| s(m, "device"));
        let mut named: Vec<(String, String)> = values
            .iter()
            .filter_map(|c| self.cryptdevice_target(c).map(|n| (n, c.clone())))
            .filter(|(n, _)| root.clone().is_some_and(|r| self.reaches(r, n)))
            .collect();
        if !named.iter().any(|(n, _)| n == name) {
            return None;
        }
        named.sort();
        named.dedup_by(|a, b| a.0 == b.0);
        // dracut opens every rd.luks.uuid= container, and the dump says of
        // each whether the key file opens it: no one-container rule there.
        if named.len() > 1 && !dracut {
            let mut list: Vec<String> = named.iter().map(|(_, c)| format!("cryptdevice={c}")).collect();
            list.sort();
            return Some(HookKey::Note(format!("{open_as}: the boot entries name more than one container under / ({}), and mkinitcpio's encrypt hook opens one: no keyslot of its key file {file} (FILES=) is added", list.join(", "))));
        }
        if !present {
            if dracut {
                return Some(HookKey::Note(format!("{open_as}: dracut's install_items names {file}, but there was no such file when the dump was made: no keyslot of it is added")));
            }
            return Some(HookKey::Note(format!("{open_as}: mkinitcpio's FILES= names {file} for its encrypt hook, but there was no such file when the dump was made: no keyslot of it is added, and the restored initramfs asks for the passphrase, as the source's did")));
        }
        if !restorable_key_file(&file) {
            if dracut {
                return Some(HookKey::Note(format!("{open_as}: dracut's install_items carries {file:?}, which isn't a file the restore brings back: no keyslot of it is added")));
            }
            return Some(HookKey::Note(format!("{open_as}: mkinitcpio's encrypt hook opens it with {file:?} (FILES=), which isn't a file the restore brings back: no keyslot of it is added, and the restored initramfs asks for the passphrase")));
        }
        if dracut {
            // Evidence, not a keyslot count: the dump tried the key file
            // on the source's container (`dracut_key.opens`).
            let uuid = named.iter().find(|(n, _)| n == name).map(|(_, c)| c.trim_start_matches("UUID=").to_string())?;
            return Some(match self.layout.dracut_key_opens(&uuid) {
                Some(Some(true)) => HookKey::Add(file),
                Some(Some(false)) => {
                    let note = format!("{open_as}: dracut's install_items carries {file}, but it didn't open the source's container when the dump tried it (cryptsetup open --test-passphrase), so the key file had no keyslot there: no keyslot of it is added");
                    HookKey::Refused(file, note)
                }
                Some(None) => {
                    let note = format!("{open_as}: dracut's install_items carries {file}, and the dump tried whether it opens the source's container (cryptsetup open --test-passphrase), but the answer isn't known (the dump's warnings say why): no keyslot of it is added, as the source may have had none");
                    HookKey::Refused(file, note)
                }
                // Tried elsewhere, not here: the dump didn't find the
                // container's device (it leaves out only that, and one
                // crypttab gives a key, which returned above).
                None if self.layout.v.at(&["boot", "initramfs", "dracut_key", "opens"]).is_some() => HookKey::Note(format!("{open_as}: dracut's install_items carries {file}, but the dump didn't try whether it opens the source's container (it didn't find the container's device): no keyslot of it is added, as the source may have had none")),
                None => HookKey::Note(format!("{open_as}: dracut's install_items carries {file}, but the dump didn't try whether it opens the source's container (a dump made before it did, or without root or cryptsetup): no keyslot of it is added, as the source may have had none")),
            });
        }
        match self.source_open_keyslots(name) {
            Some(n) if n >= 2 => Some(HookKey::Add(file)),
            n => Some(HookKey::Note(format!(
                "{open_as}: mkinitcpio's FILES= carries {file} for its encrypt hook, but the source's LUKS header had {} keyslot{} no token holds, so the key file had none of its own there: no keyslot of it is added, and the restored initramfs asks for the passphrase, as the source's did",
                n.map_or_else(|| "no record of the".to_string(), |n| n.to_string()),
                if n == Some(1) { "" } else { "s" },
            ))),
        }
    }

    /// Whether a hook key file (`encrypt_hook_key`) is dracut's
    /// `install_items`' (`MocaccinoOS`), not mkinitcpio's FILES=: the plan's
    /// words for it.
    pub(crate) fn hook_by_dracut(&self) -> bool {
        self.layout.str_at(&["boot", "initramfs", "generator"]) == Some("dracut")
    }

    /// The LUKS UUID of the container dm device NAME: its header's, else
    /// the dm's.
    fn luks_uuid_of(&self, name: &str) -> Option<String> {
        self.layout
            .slaves(name)
            .first()
            .and_then(|u| self.layout.content(u))
            .and_then(|c| s(c, "uuid"))
            .or_else(|| {
                self.layout
                    .arr(&["storage", "dm_devices"])
                    .iter()
                    .find(|d| d.get("name").and_then(Value::as_str) == Some(name))
                    .and_then(|d| d.at(&["dm", "luks_uuid"]))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
    }

    /// Whether `encrypt_hook_key` may give dracut's `install_items` key
    /// file (`boot.initramfs.dracut_key`) its keyslot back: on openmamba
    /// (docs/design/openmamba.md, "What bko-holt has") and `MocaccinoOS`
    /// (os/mocaccino's, docs/design/mocaccino.md), the systems whose
    /// restore output the user approved it for, whose Calamares puts
    /// `/crypto_keyfile.bin` into the LUKS1 root's second keyslot and
    /// calamares-luks.conf's `install_items`.  Any other dracut system gets
    /// no keyslot of it and no note, as before the field: its plan is
    /// unchanged.  mkinitcpio's key file (pearOS) isn't gated here.
    fn dracut_key_restored(&self) -> bool {
        self.layout.str_at(&["boot", "initramfs", "generator"]) != Some("dracut")
            || self.layout.str_at(&["os", "id"]).is_some_and(|id| crate::keyboard::DRACUT_KEY_SYSTEMS.contains(&id))
    }

    /// The plan's note for the root's container on a system
    /// `dracut_key_restored` approves (openmamba, `MocaccinoOS`) whose
    /// dracut dump has no `boot.initramfs.dracut_key` (made by a build
    /// before the field, or whose dump found no key file in
    /// `install_items`): `encrypt_hook_key` then has nothing to go by, and
    /// load makes the new passphrase's keyslot alone.  For the container
    /// NAME (opened as `open_as`, its LUKS UUID `uuid`) when crypttab gives it
    /// no key file (the caller's test), it's under / (`reaches`: the
    /// installer's luksbootkeyfile keys the root's container only), and
    /// the source's header had two keyslots or more no token holds
    /// (`source_open_keyslots`): the other may have been the installer's
    /// `/crypto_keyfile.bin`.  None elsewhere, and wherever the dump has the
    /// field (`encrypt_hook_key` adds the keyslot or says why not).
    fn dracut_key_unrecorded_note(&self, name: &str, open_as: &str, uuid: Option<&str>) -> Option<String> {
        if !self.hook_by_dracut()
            || !self.dracut_key_restored()
            || self.layout.v.at(&["boot", "initramfs", "dracut_key"]).is_some()
        {
            return None;
        }
        let root = self
            .layout
            .arr(&["storage", "mounts"])
            .iter()
            .find(|m| m.get("target").and_then(Value::as_str) == Some("/"))
            .and_then(|m| s(m, "device"))?;
        if !self.reaches(root, name) {
            return None;
        }
        let n = self.source_open_keyslots(name).filter(|n| *n >= 2)?;
        let dev = uuid.map_or_else(|| "DEVICE".to_string(), |u| format!("/dev/disk/by-uuid/{u}"));
        Some(format!(
            "{open_as}: the source's LUKS header had {n} keyslots, and the dump recorded no key file for them (no boot.initramfs.dracut_key: a dump from an older bko-holt, or none found in dracut's install_items), so load makes only the new passphrase's: a key file the source opened it with, such as the installer's /crypto_keyfile.bin, opens nothing until its keyslot is added again (on the restored system: cryptsetup luksAddKey {dev} /crypto_keyfile.bin)"
        ))
    }

    /// The keyslots of the source's LUKS header under the container NAME
    /// that a passphrase or key file opens: LUKS1's active ones, LUKS2's
    /// that no token holds (systemd-tpm2's, -fido2's, -recovery's are
    /// another key).  None when the dump doesn't say.
    pub(crate) fn source_open_keyslots(&self, name: &str) -> Option<u64> {
        let c = self.layout.slaves(name).first().and_then(|u| self.layout.content(u))?;
        if s(c, "version").as_deref() == Some("1") {
            return num(c, "keyslots_active");
        }
        let held: BTreeSet<String> = c
            .get("tokens")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|t| t.get("keyslots").and_then(Value::as_array))
            .flatten()
            .filter_map(|k| k.as_str().map(str::to_string).or_else(|| k.as_u64().map(|n| n.to_string())))
            .collect();
        let slots = c.get("keyslots").and_then(Value::as_array)?;
        Some(
            slots
                .iter()
                .filter_map(|k| s(k, "id"))
                .filter(|id| !held.contains(id))
                .count() as u64,
        )
    }

    /// The crypt dm device (its source kernel name) whose LUKS device a
    /// `cryptdevice=DEVICE:NAME[:OPTIONS]` value's DEVICE names: `UUID=`
    /// or /dev/disk/by-uuid/ its LUKS UUID, `PARTUUID=` its partition's
    /// GPT UUID, `LABEL=` its LUKS2 label, or a /dev path the dump records
    /// for the device (its path or one of its links).  NAME isn't looked
    /// at.
    fn cryptdevice_target(&self, value: &str) -> Option<String> {
        let dev = value.split(':').next().unwrap_or("");
        if dev.is_empty() {
            return None;
        }
        let eq = |a: &str, b: &str| a.eq_ignore_ascii_case(b);
        self.layout
            .arr(&["storage", "dm_devices"])
            .iter()
            .filter(|d| d.at(&["dm", "target"]).and_then(Value::as_str) == Some("crypt"))
            .filter_map(|d| s(d, "name"))
            .find(|n| {
                let Some(u) = self.layout.slaves(n).first().cloned() else {
                    return false;
                };
                let d = self.layout.device(&u);
                let c = self.layout.content(&u);
                let links: Vec<&str> = d
                    .and_then(|d| d.get("links"))
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                if let Some(x) = dev.strip_prefix("UUID=").or_else(|| dev.strip_prefix("/dev/disk/by-uuid/")) {
                    c.and_then(|c| s(c, "uuid")).is_some_and(|v| eq(&v, x))
                } else if let Some(x) = dev.strip_prefix("PARTUUID=") {
                    d.and_then(|d| s(d, "uuid")).is_some_and(|v| eq(&v, x))
                        || links.iter().any(|l| l.strip_prefix("/dev/disk/by-partuuid/").is_some_and(|v| eq(v, x)))
                } else if let Some(x) = dev.strip_prefix("LABEL=") {
                    c.and_then(|c| s(c, "label")).is_some_and(|v| v == x)
                        || links.contains(&format!("/dev/disk/by-label/{x}").as_str())
                } else if dev.starts_with("/dev/") {
                    d.and_then(|d| s(d, "path")).is_some_and(|p| p == dev) || links.contains(&dev)
                } else {
                    false
                }
            })
    }

    /// crypttab line E's key field when it has `keyscript=decrypt_keyctl`
    /// (the name the key is kept under at boot), else None.
    fn keyctl_key(e: &Value) -> Option<String> {
        let opts: Vec<&str> = match e.get("options") {
            Some(Value::Arr(a)) => a.iter().filter_map(Value::as_str).collect(),
            Some(Value::Str(o)) => o.split(',').collect(),
            _ => Vec::new(),
        };
        opts.iter()
            .any(|o| o.trim() == "keyscript=decrypt_keyctl")
            .then(|| s(e, "key_file").unwrap_or_default())
    }

    /// A coded note.
    pub(crate) fn coded_note(&mut self, n: Note) {
        self.notes.push(n.text.clone());
        self.note_codes.push(n);
    }

    /// The name the container of DM (a `dm_devices` entry) is opened under:
    /// crypttab's, else its own when the dump was made.
    fn luks_open_as(&self, dm: &Value) -> String {
        let dm_name = dm
            .at(&["dm", "dm_name"])
            .and_then(Value::as_str)
            .map_or_else(|| s(dm, "name").unwrap_or_default(), str::to_string);
        self.layout
            .crypttab_entry(
                &dm_name,
                dm.at(&["dm", "luks_uuid"]).and_then(Value::as_str),
            )
            .and_then(|e| s(e, "name"))
            .unwrap_or(dm_name)
    }

    fn items(&mut self) -> Vec<Planned> {
        let mut items = Vec::new();
        for md in self.layout.arr(&["storage", "md_arrays"]) {
            let name = s(md, "name").unwrap_or_default();
            let inputs = self.layout.slaves(&name);
            let devname = md
                .at(&["md", "devname"])
                .and_then(Value::as_str)
                .map(str::to_string);
            let short = devname
                .or_else(|| {
                    md.at(&["md", "name"])
                        .and_then(Value::as_str)
                        .map(|n| n.rsplit(':').next().unwrap_or(n).to_string())
                })
                .unwrap_or_else(|| name.clone());
            // `/dev/md/NAME` and mdadm's argv: one path word, never an
            // option (ext-audit 002, 005).  Nothing in the plan names it.
            if !crate::sys::safe_dev_name(&short) {
                self.problems.push(format!(
                    "md array {name}: {short:?} can't be its name under /dev/md (empty, . or .., a / or control character, a leading -, or over 127 bytes)"
                ));
                continue;
            }
            items.push((
                Item::Md(md.clone()),
                inputs,
                vec![(name, format!("/dev/md/{short}"))],
            ));
        }
        for dm in self.layout.arr(&["storage", "dm_devices"]) {
            if dm.at(&["dm", "target"]).and_then(Value::as_str) != Some("crypt") {
                continue;
            }
            let name = s(dm, "name").unwrap_or_default();
            // Made at every boot by crypttab with a random key: nothing to
            // make here (format passes over what's on it).
            if let Some((open_as, key, opt, by)) = self.layout.random_key_crypt(&name) {
                let under = self.layout.slaves(&name).join(", ");
                self.notes.push(format!(
                    "{name} ({open_as}): plain dm-crypt that {by} makes at every boot with a random key from {key} ({opt}): nothing is made on {under} but the partition (its ends zeroed, as every new partition's); the restored system's {by} makes it at its first boot"
                ));
                continue;
            }
            let open_as = self.luks_open_as(dm);
            let node_name = crate::sys::dm_escaped(&open_as);
            // `/dev/mapper/NAME` and cryptsetup's argv: one path word, never
            // an option (ext-audit 002, 005).  Nothing in the plan names it.
            if !crate::sys::safe_dev_name(&open_as) {
                self.problems.push(format!(
                    "LUKS device {name}: {open_as:?} can't be its name under /dev/mapper (empty, . or .., a / or control character, a leading -, or over 127 bytes)"
                ));
                continue;
            }
            items.push((
                Item::Luks(dm.clone()),
                self.layout.slaves(&name),
                vec![(name, format!("/dev/mapper/{node_name}"))],
            ));
        }
        for vg in self.layout.arr(&["storage", "lvm", "volume_groups"]) {
            // One in a raw volume comes back with that volume's bytes.
            if self.in_raw_volumes(vg) {
                continue;
            }
            let vgname = s(vg, "name").unwrap_or_default();
            let inputs: Vec<String> = vg
                .get("physical_volumes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|p| s(p, "device"))
                .collect();
            // An LV's node is `/dev/mapper/{dm_name}`: one word under
            // /dev/mapper that LVM's own VG-LV split gives back as this VG,
            // so the layout can't name a host node such as `../sda` or
            // another VG's LV for format and mount (ext-audit 002).
            let mut outputs: Vec<(String, String)> = Vec::new();
            let mut bad = false;
            for d in self.layout.arr(&["storage", "dm_devices"]) {
                if d.at(&["dm", "vg"]).and_then(Value::as_str) != Some(vgname.as_str()) {
                    continue;
                }
                let (Some(name), Some(dm_name)) = (
                    s(d, "name"),
                    d.at(&["dm", "dm_name"]).and_then(Value::as_str),
                ) else {
                    continue;
                };
                let ours =
                    crate::blockdev::split_lvm_dm_name(dm_name).is_some_and(|(v, _)| v == vgname);
                if !crate::sys::safe_dev_name(dm_name) || !ours {
                    self.problems.push(format!(
                        "logical volume {name}: {dm_name:?} can't be its name under /dev/mapper (not a name LVM gives an LV of volume group {vgname:?}: empty, . or .., a / or control character, a leading -, or over 127 bytes)"
                    ));
                    bad = true;
                    continue;
                }
                outputs.push((name, format!("/dev/mapper/{dm_name}")));
            }
            if bad {
                continue;
            }
            items.push((Item::Vg(vg.clone()), inputs, outputs));
        }
        let pools = self
            .layout
            .v
            .at(&["storage", "zfs", "tools", "imported_pools"])
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for p in self.layout.arr(&["storage", "zfs", "pools_from_labels"]) {
            let n = s(p, "name").unwrap_or_default();
            if self.pool_in_raw_volumes(p) {
                continue;
            }
            if let Some(t) = label_taken(self.layout, p) {
                self.problems.push(t.refusal());
                continue;
            }
            // (`unimported_pools` tells the dump which these refuse.)
            let pool = label_pool(p, &pools);
            if matches!(pool, LabelPool::Aux) {
                self.aux_note(p, &pools);
                continue;
            }
            if !matches!(pool, LabelPool::Imported) {
                let t = not_imported(&n);
                let LabelPool::Namesake(q) = pool else {
                    self.pool_not_imported(p, &n, &t);
                    continue;
                };
                let g = guid_text(p.get("pool_guid"));
                // Another pool of an imported pool's name (an earlier
                // install's rpool): the imported one is made from its own
                // labels (`pool_labels`, by GUID), and this one isn't made,
                // as before the GUIDs were compared; said loudly.  Its
                // devices are left as the partition stage makes them, and
                // status's close check doesn't look for its label there
                // (`Built::zfs_set_aside`).
                let on: Vec<String> = p
                    .get("member_devices")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect();
                for d in &on {
                    let stale = self.layout.content(d).is_some_and(|c| {
                        s(c, "type").as_deref() == Some("zfs_member")
                            && guid_text(c.get("uuid")).is_some_and(|u| Some(&u) == g.as_ref())
                    });
                    if stale && !self.zfs_set_aside.contains(d) {
                        self.zfs_set_aside.push(d.clone());
                    }
                    if stale && !self.zfs_stale.iter().any(|z| z.dev == *d) {
                        self.zfs_stale.push(super::unbacked::StalePool {
                            dev: d.clone(),
                            pool: n.clone(),
                            guid: g.clone().unwrap_or_default(),
                            live_guid: imported_guid(q).unwrap_or_default(),
                        });
                    }
                }
                self.notes.push(format!(
                    "WARNING: {t}: it isn't the imported {n} (GUID {}) but another pool of that name (GUID {}, on {}), an earlier install's, say: nothing restores it, and nothing is made on {}; if it holds data, dump again on the system that the backup is of, which says how to have it in the next backup (under another name); else clear its labels (`zpool labelclear`), or dump again with --exclude-disk naming its disks",
                    imported_guid(q).unwrap_or_default(),
                    g.clone().unwrap_or_default(),
                    if on.is_empty() { "a disk".to_string() } else { on.join(", ") },
                    if on.is_empty() { "its disks".to_string() } else { on.join(", ") }
                ));
            }
        }
        for p in pools {
            let mut words = vec![];
            let mut leaves = vec![];
            let mut probs = vec![];
            vdev_words(
                &self.names,
                p.at(&["vdevs", "vdevs"])
                    .and_then(|v| v.as_object())
                    .and_then(|o| o.first())
                    .and_then(|(_, root)| root.get("vdevs"))
                    .unwrap_or(&Value::Null),
                "",
                &mut words,
                &mut leaves,
                &mut probs,
                &mut vec![],
            );
            let outs = zvols_of(self.layout, &s(&p, "name").unwrap_or_default())
                .into_iter()
                .map(|(src, ds)| (src, zvol_link(&self.zname(&ds))))
                .collect();
            items.push((Item::Pool(p), leaves, outs));
        }
        items
    }

    fn assemble(&mut self) -> Vec<Cmd> {
        let items = self.items();
        // Order: an item is ready once every device it sits on exists.
        let mut have: Vec<String> = Vec::new();
        for (src, _) in &self.names.mapping.pairs {
            if let Some(d) = self.layout.disk(src) {
                have.push(d.name.clone());
                have.extend(d.parts.iter().map(|p| p.name.clone()));
            }
        }
        let mut left: Vec<_> = items.into_iter().collect();
        // GELI providers first: what sits on them is made on their .eli nodes.
        let mut out = self.geli_assemble(&mut have);
        // So too OpenBSD's softraid volumes, on their DUIDs.
        out.extend(self.softraid_assemble());
        while let Some(i) = self.next_ready(&left, &have) {
            let (item, ins, outs) = left.remove(i);
            let mut on = OnMark::at(out.len());
            ins.iter().for_each(|x| on.add(self.disks_under(x)));
            for (src, node) in &outs {
                self.names.made.insert(src.clone(), node.clone());
                self.under.insert(src.clone(), on.disks.clone());
                have.push(src.clone());
            }
            let (closers, pools) = (self.closers.len(), self.pools.len());
            let mut wipe = Vec::new();
            match item {
                Item::Md(v) => self.md(&v, &outs, &mut out),
                Item::Luks(v) => self.luks(&v, &mut out),
                Item::Vg(v) => {
                    wipe.extend(ins.iter().map(|x| unlabel(&self.names.node(x))));
                    self.vg(&v, &mut out);
                }
                Item::Pool(v) => self.pool(&v, &mut out),
            }
            // (The first closer of each is what closes it.)
            if let Some(close) = self.closers.get(closers).cloned() {
                let nodes = outs.into_iter().map(|(_, node)| node);
                self.undo.push(Undo {
                    nodes: nodes.chain(self.pools[pools..].iter().cloned()).collect(),
                    close,
                    wipe,
                });
            }
            on.done(&mut out);
        }
        for (item, ins, _) in left {
            let what = match item {
                Item::Md(v) | Item::Luks(v) | Item::Vg(v) | Item::Pool(v) => {
                    s(&v, "name").unwrap_or_default()
                }
            };
            let missing: Vec<String> = ins.into_iter().filter(|x| !have.contains(x)).collect();
            if let Some(p) = missing.iter().find_map(|m| self.on_integrity(&what, m)) {
                self.problems.push(p);
                continue;
            }
            self.problems.push(format!(
                "{what} sits on {}, which nothing in this layout makes (an unmapped disk?)",
                missing.join(", ")
            ));
            missing.iter().for_each(|m| self.unread_vg_problem(m));
        }
        // Before any command of the stage: all the containers it clears.
        if !self.kept.is_empty() {
            let mut c = super::keptwipe::guard(
                &self.kept,
                "/sys",
                &super::keptwipe::emptied_marker(),
            );
            for d in self.kept.iter().flat_map(|k| &k.disks) {
                if !c.on.contains(d) {
                    c.on.push(d.clone());
                }
            }
            out.insert(0, c);
        }
        out
    }

    /// The next item assemble makes: the first whose devices all exist.
    /// But a ZFS pool whose own dataset `zpool create` mounts waits for
    /// each pool still to be made whose mountpoint lies above that
    /// dataset's (audit b4, zfs-pool-name-order): the mount leaves its
    /// directory in the target after the unmount, and `zpool create`
    /// refuses a mountpoint that "exists and is not empty", canmount=off
    /// or not (Debian's rpool at /, made after a data pool `dpool`).  When
    /// every ready item waits so (the other pool sits on this one), the
    /// first goes, as before.
    fn next_ready(&self, left: &[Planned], have: &[String]) -> Option<usize> {
        let ready: Vec<usize> = (0..left.len())
            .filter(|&i| left[i].1.iter().all(|x| have.contains(x)))
            .collect();
        let pool_dir = |item: &Item, mounted: bool| -> Option<String> {
            let Item::Pool(v) = item else { return None };
            let ds = self.dataset(&s(v, "name")?)?;
            let mp = s(&ds, "mountpoint").filter(|m| m.starts_with('/'))?;
            if mounted && s(&ds, "canmount").as_deref() == Some("off") {
                return None;
            }
            Some(mp.trim_end_matches('/').to_string())
        };
        let waits = |i: usize| {
            let Some(mine) = pool_dir(&left[i].0, true) else {
                return false;
            };
            left.iter().enumerate().any(|(j, (other, _, _))| {
                j != i
                    && pool_dir(other, false).is_some_and(|above| {
                        mine != above && mine.starts_with(&format!("{above}/"))
                    })
            })
        };
        ready
            .iter()
            .copied()
            .find(|&i| !waits(i))
            .or_else(|| ready.first().copied())
    }

    /// An md array's own partitions (a table on md0, md0p1 ...): nothing
    /// here makes them (`probe-2`), so the array comes back without them.
    /// One that the boot waits for (an fstab line without nofail or
    /// noauto), a crypttab line or a stack on it needs is a problem: its
    /// files would land on the filesystem above and the boot would stop.
    /// One that only nofail or noauto fstab lines, a mount or the backup
    /// name is a WARNING note: the restored system boots as it did before
    /// this was checked, with those files in the filesystem above.  The
    /// dump reads no systemd .mount units, so one of those is not told
    /// apart from a mount by hand: its restored unit waits for the device
    /// at boot (90 s), and one local-fs.target requires stops the boot, as
    /// on origin/main; the WARNING says so (audit b5
    /// mount-unit-warning-wording).  One that only swap or nothing uses is
    /// a note.
    fn md_partitions(&mut self, v: &Value, name: &str) {
        let parts: Vec<(String, String)> = v
            .get("partitions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|p| {
                let n = s(p, "name")?;
                let ty = p
                    .at(&["content", "type"])
                    .and_then(Value::as_str)
                    .unwrap_or("nothing recognised")
                    .to_string();
                Some((n, ty))
            })
            .collect();
        if parts.is_empty() {
            return;
        }
        let l = self.layout;
        let named = |list: &str, key: &str, dev: &str, skip_swap: bool| {
            l.arr(&["storage", list]).iter().any(|e| {
                e.get(key).and_then(Value::as_str) == Some(dev)
                    && !(skip_swap && s(e, "type").as_deref() == Some("swap"))
            })
        };
        let mut used = Vec::new();
        let mut soft = Vec::new();
        let mut rest = Vec::new();
        for (p, ty) in &parts {
            let at: Vec<String> = l
                .arr(&["storage", "fstab"])
                .iter()
                .filter(|e| s(e, "resolves_to").as_deref() == Some(p.as_str()))
                .filter_map(|e| s(e, "file"))
                .filter(|f| f.starts_with('/'))
                .collect();
            let what = if at.is_empty() {
                format!("{p} ({ty})")
            } else {
                format!("{p} ({ty}, {})", at.join(", "))
            };
            if l.md_partition_use(p).is_some() {
                used.push(what);
            } else if named("fstab", "resolves_to", p, true)
                || named("mounts", "device", p, false)
                || named("backup_sources", "device", p, false)
            {
                // Only nofail or noauto fstab lines, a mount or the backup:
                // the restored system boots without it, as before this was
                // checked (audit b3, probe-2-nofail).
                soft.push(what);
            } else {
                rest.push(what);
            }
        }
        if !used.is_empty() {
            self.problems.push(format!(
                "md array {name} has a partition table, and its partitions {} are in use: bko-holt load makes no partitions inside an md array, so they would not come back, their files restored into the filesystem above and their fstab lines failing at boot; put the filesystems on the array itself (or on partitions under it), then dump and back up again",
                used.join(", ")
            ));
        }
        if !soft.is_empty() {
            self.notes.push(format!(
                "WARNING: md array {name} has a partition table, and its partitions {} are in use: bko-holt load makes no partitions inside an md array, so they won't come back; the array is made without them, what the backup has under their mount points is restored into the filesystem above, and no fstab line the boot waits for names them (theirs, if any, are nofail or noauto); but whatever else mounts them at boot, such as a systemd .mount unit, finds no device: the boot waits for it (90 s by default), and stops in emergency mode if local-fs.target requires that unit, so disable it on the restored system; to keep them, put the filesystems on the array itself (or on partitions under it), then dump and back up again",
                soft.join(", ")
            ));
        }
        if !rest.is_empty() {
            self.notes.push(format!(
                "md array {name} has a partition table: bko-holt load makes no partitions inside an md array, so {} won't come back (nothing mounts a filesystem from them, and the backup doesn't have them)",
                rest.join(", ")
            ));
        }
    }

    fn md(&mut self, v: &Value, outs: &[(String, String)], out: &mut Vec<Cmd>) {
        let name = s(v, "name").unwrap_or_default();
        self.md_partitions(v, &name);
        let md = v.get("md").cloned().unwrap_or(Value::Null);
        let node = outs.first().map(|o| o.1.clone()).unwrap_or_default();
        let level = s(&md, "level").unwrap_or_default();
        let n = num(&md, "raid_disks").unwrap_or(0);
        if n > u64::from(crate::probe::md::MAX_DISKS) {
            self.problems.push(format!(
                "md array {name}: the layout gives it {n} devices (raid_disks), more than the {} an md array can have: the layout file is damaged or was changed",
                crate::probe::md::MAX_DISKS
            ));
            return;
        }
        let n = n as usize;
        let mut slots: Vec<String> = vec!["missing".into(); n];
        // Members outside the array's slots (sysfs slot `none` or
        // `journal`): hot spares, counted with --spare-devices, and the
        // RAID4/5/6 write journal, given with --write-journal; mdadm
        // refuses more devices than --raid-devices without them.  A member
        // the kernel had marked faulty and taken out of its slot is left
        // out, with a note: it held nothing of the array's.
        let mut spares: Vec<String> = Vec::new();
        let mut journals: Vec<String> = Vec::new();
        let mut first_member = None;
        let mut first_active = None;
        // (source device, node here) of each member, for open.
        let mut members: Vec<(String, String)> = Vec::new();
        for m in md
            .get("members")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let dev = s(m, "device").unwrap_or_default();
            let node = self.names.node(&dev);
            let slot = s(m, "slot").unwrap_or_default();
            let state = s(m, "state").unwrap_or_default();
            let has = |w: &str| state.split(',').any(|x| x.trim() == w);
            match slot.parse::<usize>().ok() {
                Some(i) if i < n => {
                    first_active.get_or_insert(dev.clone());
                    slots[i] = node.clone();
                }
                _ if slot == "journal" || has("journal") => journals.push(node.clone()),
                _ if has("faulty") => {
                    if !self.md_left_out.contains(&dev) {
                        self.md_left_out.push(dev.clone());
                    }
                    self.notes.push(format!(
                        "md array {name}: its member {dev} was marked faulty and out of the array (slot {}): it is left out, as the source's array ran without it; {node} gets only its partition",
                        if slot.is_empty() { "not recorded" } else { slot.as_str() }
                    ));
                    continue;
                }
                _ => spares.push(node.clone()), // a hot spare
            }
            first_member.get_or_insert(dev.clone());
            members.push((dev, node));
        }
        if journals.len() > 1 {
            self.problems.push(format!(
                "md array {name}: the dump gives it {} write journals ({}); md takes one",
                journals.len(),
                journals.join(", ")
            ));
        }
        // The superblock's figures (version, data offset, bitmap) from a
        // member in a slot: a spare's or journal's may differ.
        let sb = first_active
            .or(first_member)
            .and_then(|m| self.layout.content(&m).cloned())
            .unwrap_or(Value::Null);
        let meta = s(&md, "metadata_version")
            .or_else(|| s(&sb, "version"))
            .unwrap_or("1.2".into());
        // Firmware RAID (audit probe-4): Intel Matrix Storage (IMSM) or
        // SNIA DDF, the metadata the machine's firmware (its "RAID" mode)
        // keeps: md records it as `external:` (`external:imsm`, a
        // container; `external:/md127/0`, a volume in it).  `mdadm
        // --create --metadata=external:...` refuses that, after the
        // partition stage has wiped the targets.
        if meta.starts_with("external:") {
            self.coded(Problem::new(ProblemCode::Unsupported, format!("md array {name}: firmware RAID (metadata {meta}: Intel Matrix Storage/IMSM or DDF, which the machine's firmware sets up), not a native md array: bko-holt load can't make it, so it can't restore this layout")).with("what", "md_external_metadata"));
        }
        let mut a = vec![
            "mdadm".to_string(),
            "--create".into(),
            node.clone(),
            "--run".into(),
            "--assume-clean".into(),
            format!("--metadata={meta}"),
            format!("--level={level}"),
        ];
        // An array of one device (a mirror shrunk to one disk, or made to
        // be grown later): mdadm creates it only with --force, given
        // before the number ("'1' is an unusual number of drives").
        if n == 1 {
            a.push("--force".into());
        }
        a.push(format!("--raid-devices={n}"));
        if !spares.is_empty() {
            a.push(format!("--spare-devices={}", spares.len()));
        }
        if let Some(j) = journals.first() {
            a.push(format!("--write-journal={j}"));
        }
        if let Some(c) = num(&md, "chunk_size").filter(|&c| c > 0 && level != "raid1") {
            a.push(format!("--chunk={}K", c / 1024));
        }
        if let Some(l) = num(&md, "layout").and_then(|l| md_layout_name(&level, l)) {
            a.push(format!("--layout={l}"));
        }
        if let Some(u) = s(&md, "uuid") {
            a.push(format!("--uuid={u}"));
        }
        if let Some(full) = s(&md, "name") {
            match full.split_once(':') {
                Some((host, short)) => {
                    a.push(format!("--homehost={host}"));
                    a.push(format!("--name={short}"));
                }
                None => a.push(format!("--name={full}")),
            }
        }
        // Metadata 1.0 keeps the data at the start of the member (offset 0),
        // which mdadm's --data-offset refuses: only 1.1 and 1.2 take one.
        if meta.starts_with('1') {
            if let Some(off) = num(&sb, "data_offset_bytes").filter(|&o| o > 0) {
                a.push(format!("--data-offset={}K", off / 1024));
            }
        }
        let bitmap = sb
            .get("write_intent_bitmap")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        a.push(format!(
            "--bitmap={}",
            if bitmap { "internal" } else { "none" }
        ));
        a.extend(slots);
        a.extend(spares);
        out.push(Cmd {
            argv: a,
            why: Some(format!("md array {name} ({level})")),
            ..Cmd::default()
        });
        self.closers.push(settled_unless_gone(
            &["test", "-e", &node],
            &format!("{node}: not there, nothing to stop"),
            &["mdadm", "--stop", &node],
        ));
        self.open_md(&name, &node, s(&md, "uuid").as_deref(), &level, &members);
    }

    /// The LUKS2 container on UNDER (DEV here; content C) load makes anew,
    /// whose header metadata the dump couldn't read (ERR,
    /// `luksunread::unread`): a problem (the user's decision, 2026-12-22),
    /// or with --accept-luks-defaults a note of what isn't kept.  That needs
    /// where its data starts and its sector size, returned: without them
    /// what was in it can't be shown to fit, so the flag is no help and the
    /// problem stays.
    /// Nor is it any for a container its system opens with sealed keys
    /// (`luksunread::sealed_system`).  OPEN is the opened device's name and
    /// the name it is opened as.
    fn luks_defaults(&mut self, under: &str, dev: &str, open: (&str, &str), c: &Value, err: &str) -> Option<(u64, u64)> {
        let n = self.luks_called(under);
        self.luks_unread.push((n.clone(), under.to_string()));
        let given = &self.opts.accept_luks_defaults;
        let given = given.contains(&n) || given.iter().any(|g| g == under);
        // The layout has them already (`luksunread::completed`), and a fit
        // moved the sizes with them; else they are worked out here.
        let geometry = match c.at(&["segments", "0"]).and_then(|s| Some((num(s, "offset")?, num(s, "sector_size")?))) {
            Some(g) => Ok(g),
            None => super::luksunread::geometry(&self.layout.v, under),
        };
        let kept_unread = c.get_str(super::luksunread::KEPT_UNREAD);
        let kept = kept_unread
            .map(|e| format!("; the dump kept its header, but that can't be read either ({e}), so the old contents its volume key would bring back can't be cleared: it isn't written back"))
            .unwrap_or_default();
        // Keeping it again would keep it as it is.
        let advice = if kept_unread.is_some() {
            "put a good backup of that header back on the source (cryptsetup luksHeaderRestore), or make the container anew there, then dump and back up again: kept as it is now, it can't be read then either".to_string()
        } else {
            format!("check that header on the source (cryptsetup luksDump), then dump (with --keep-luks-header {n} its own header is written back) and back up again")
        };
        let cannot = match (super::luksunread::sealed_system(&self.layout.v, under), &geometry) {
            (Some(os), _) => Some(format!("one made anew on {dev} would have a new volume key, which neither the TPM-sealed keys nor the recovery key of {os} open, so --accept-luks-defaults can't make it")),
            (None, Err(why)) => Some(format!("nor can its data offset and sector size be worked out ({why}), so what was in it can't be shown to fit in one made anew on {dev}, and --accept-luks-defaults can't make it")),
            (None, Ok(_)) => None,
        };
        if let Some(cannot) = cannot {
            self.coded(
                Problem::new(
                    ProblemCode::LuksUnread,
                    format!("{n}: the dump couldn't read its LUKS2 header's metadata ({err}), so what it was made with isn't known: its {LUKS2_UNREAD_LOST}{kept}; {cannot}; {advice}"),
                )
                .with("dev", n.as_str())
                .with("json_error", err)
                .with("accept", false),
            );
            return geometry.ok();
        }
        let (off, ss) = geometry.ok()?;
        if given {
            let size = num(c, "header_size")
                .filter(|&h| !super::luksunread::header_size_ok(h))
                .map(|h| format!(", nor its header's size (recorded as {h}, which cryptsetup makes none of)"))
                .unwrap_or_default();
            let grub = if self.grub_reads_boot_through(open.0) {
                "; its passphrase's keyslot is PBKDF2, not cryptsetup's default argon2id: GRUB reads /boot from it, and GRUB before 2.14 opens no other"
            } else {
                ""
            };
            // systemd's crypttab options that unlock with a token.
            let tab: Vec<String> = self
                .layout
                .crypttab_entry(open.1, s(c, "uuid").as_deref())
                .and_then(|e| e.get("options").and_then(Value::as_array))
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|o| ["tpm2-device=", "fido2-device=", "pkcs11-uri="].iter().any(|k| o.starts_with(k)))
                .map(str::to_string)
                .collect();
            let tab = if tab.is_empty() {
                String::new()
            } else {
                format!("; crypttab's {} finds no token on it until then", tab.join(", "))
            };
            self.coded_note(
                Note::new(
                    NoteCode::LuksDefaults,
                    format!("--accept-luks-defaults: {n} ({dev}): the dump couldn't read its LUKS2 header's metadata ({err}), so it is made with cryptsetup's defaults: the source's {LUKS2_UNREAD_LOST} aren't kept{size}{kept}; its data offset ({off} bytes) and sector size ({ss}) are worked out from the opened container's{grub}; it has a new volume key and opens only with the keys this restore gives it: its old passphrases and recovery key don't open it, and a TPM2, FIDO2, PKCS#11 or clevis enrolment it had is gone (enrol it again on the restored system, with systemd-cryptenroll or clevis){tab}"),
                )
                .with("dev", n.as_str()),
            );
            return Some((off, ss));
        }
        self.coded(
            Problem::new(
                ProblemCode::LuksUnread,
                format!("{n}: the dump couldn't read its LUKS2 header's metadata ({err}), so what it was made with isn't known: its {LUKS2_UNREAD_LOST}{kept}; load would make it anew on {dev} with cryptsetup's defaults instead (its UUID, label and subsystem are known, and kept; its data offset and sector size are worked out from the opened container's); {advice}, or give --accept-luks-defaults {n} to restore with cryptsetup's defaults"),
            )
            .with("dev", n.as_str())
            .with("json_error", err)
            .with("accept", true),
        );
        Some((off, ss))
    }

    /// What the kept LUKS2 header of UNDER (content C) requires of the
    /// cryptsetup that restores it (config.requirements): luksHeaderRestore
    /// refuses one it can't meet, after the wipe.  `offline-reencrypt` and
    /// `opal` every version refuses (`LUKS2_hdr_restore`: tried on 2.7.5,
    /// read in 2.8.4 and later): a problem.  `online-reencrypt-v2` they
    /// restore (a real one's tried on 2.7.5).  Another depends on the
    /// version (2.7.5 refuses `inline-hw-tags`, 2.8.4 takes it; one of a
    /// later cryptsetup's): a note.
    fn kept_requirements(&mut self, under: &str, c: &Value) {
        let n = self.luks_called(under);
        let all: Vec<String> = c
            .at(&["config_requirements", "mandatory"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|r| r.as_str().map_or_else(|| r.compact(), str::to_string))
            .filter(|r| r != "online-reencrypt-v2")
            .collect();
        let (never, perhaps): (Vec<String>, Vec<String>) = all
            .into_iter()
            .partition(|r| matches!(r.as_str(), "offline-reencrypt" | "opal"));
        if !never.is_empty() {
            let r = never.join(", ");
            let mut steps = String::new();
            if never.iter().any(|r| r == "offline-reencrypt") {
                steps.push_str(": finish the reencryption on the source (cryptsetup reencrypt), then dump and back up again");
            }
            if never.iter().any(|r| r == "opal") {
                // Without the kept header `luks` makes a software-encrypted
                // container of it, but for a hw-opal-crypt one whose key
                // luksFormat refuses (`opal_key_too_big`).
                let made = match c.at(&["segments", "0"]).and_then(|s| s.get_str("type")) {
                    Some("hw-opal") => true,
                    Some("hw-opal-crypt") => opal_key_too_big(c, &luks_passphrase_keyslot(c)).is_none(),
                    _ => false,
                };
                steps.push_str(if made && super::luksunread::sealed_system(&self.layout.v, under).is_none() {
                    "; opal is the drive's own encryption, which load doesn't set up: dump again without --keep-luks-header for it, and load makes a software-encrypted container instead, with a new volume key"
                } else {
                    "; opal is the drive's own encryption, which load doesn't set up, with the kept header or without: on the source, copy its files elsewhere, make the container anew with software encryption alone (cryptsetup luksFormat without --hw-opal) and put them back, then dump and back up again"
                });
            }
            self.coded(
                Problem::new(
                    ProblemCode::KeptHeaderRequirement,
                    format!("{n}: its kept LUKS2 header has the requirement {r}, and cryptsetup luksHeaderRestore refuses such a header (it would after the disk is wiped), so it can't be written back{steps}"),
                )
                .with("dev", n.as_str())
                .with("requirements", never),
            );
        } else if !perhaps.is_empty() {
            self.coded_note(
                Note::new(
                    NoteCode::KeptHeaderRequirement,
                    format!("{n}: its kept LUKS2 header has the requirement {}, which not every cryptsetup restores (luksHeaderRestore refuses what it doesn't know, after the disk is wiped; 2.7.5 refuses inline-hw-tags): be sure the one here is no older than the source's (cryptsetup --version)", perhaps.join(", ")),
                )
                .with("dev", n.as_str())
                .with("requirements", perhaps),
            );
        }
    }

    /// What messages call the container on UNDER: an LV's `VG/LV`.
    fn luks_called(&self, under: &str) -> String {
        self.layout
            .arr(&["storage", "dm_devices"])
            .iter()
            .find(|d| s(d, "name").as_deref() == Some(under))
            .map_or_else(
                || under.to_string(),
                |d| super::unrecognised::called(d, under),
            )
    }

    /// A problem for each --accept-luks-defaults that answers nothing: no
    /// container of `luks_unread`, by either name.
    fn luks_defaults_unknown(&mut self) {
        for g in &self.opts.accept_luks_defaults {
            if self.luks_unread.iter().any(|(n, u)| n == g || u == g) {
                continue;
            }
            let names: Vec<&str> = self.luks_unread.iter().map(|(n, _)| n.as_str()).collect();
            let those = if names.is_empty() {
                "this layout has none".to_string()
            } else {
                format!("those are {}", names.join(", "))
            };
            self.problems.push(format!(
                "--accept-luks-defaults {g}: not a LUKS2 container load makes anew whose header metadata the dump couldn't read; {those}"
            ));
        }
    }

    /// The refusal of WHAT when ON, which it sits on, is a dm-integrity
    /// device.
    fn on_integrity(&self, what: &str, on: &str) -> Option<String> {
        let d = super::layout::device_in(&self.layout.v, on).filter(|d| crate::lukscopy::dm_integrity(d))?;
        let name = d.str_at(&["dm", "dm_name"]).map_or(String::new(), |n| format!(" ({n})"));
        Some(format!(
            "{what} sits on {on}{name}, a dm-integrity device (cryptsetup luksFormat --integrity makes one under a LUKS2 container, integritysetup one by itself), which bko-holt load doesn't make: on the source, copy the files elsewhere, make {what} anew without integrity and put them back, then dump and back up again"
        ))
    }

    fn luks(&mut self, v: &Value, out: &mut Vec<Cmd>) {
        let name = s(v, "name").unwrap_or_default();
        let Some(under) = self.layout.slaves(&name).first().cloned() else {
            self.problems.push(format!(
                "LUKS device {name}: what it sits on isn't recorded"
            ));
            return;
        };
        let dev = self.names.node(&under);
        let open_as = self.luks_open_as(v);
        let c = self.layout.content(&under).cloned().unwrap_or(Value::Null);
        if c.get("type").and_then(Value::as_str) != Some("crypto_LUKS") {
            if let Some(p) = self.on_integrity(&name, &under) {
                self.problems.push(p);
                return;
            }
            self.problems.push(format!("{name}: {under} doesn't hold a LUKS header in the dump (plain dm-crypt isn't supported)"));
            return;
        }
        // Said here, not by cryptsetup after the wipe.
        if !crate::sys::safe_luks_name(&open_as) {
            self.problems.push(format!(
                "LUKS device {name}: {open_as:?} can't be its name under /dev/mapper: cryptsetup refuses a name that is too long with its special characters written as \\xNN, or has only some of them written so"
            ));
            return;
        }
        // The dump kept this header (crate::luksheader): written back, not
        // made anew.
        if let Some(h) = crate::luksheader::kept(&self.layout.v, &under).cloned() {
            // Its file couldn't be read for what the dump lacks, though it
            // is the one the dump kept: refused, or with
            // --accept-luks-defaults made anew, `luks_headers` without it
            // (luksunread.rs, `completed`).
            if c.get(super::luksunread::KEPT_UNREAD).is_some() {
                let e = super::luksunread::unread(&c).unwrap_or_default();
                self.luks_defaults(&under, &dev, (&name, &open_as), &c, &e);
                return;
            }
            self.luks_keep_header(&name, &under, &dev, &open_as, &c, &h, out);
            return;
        }
        let version = s(&c, "version").unwrap_or("2".into());
        // The dump couldn't read what the container was made with: refused,
        // or made with cryptsetup's defaults (--accept-luks-defaults).
        let unread = super::luksunread::unread(&c);
        let geometry = unread
            .as_ref()
            .and_then(|e| self.luks_defaults(&under, &dev, (&name, &open_as), &c, e));
        // LUKS2's persistent flags (the header's config.flags: Anaconda's
        // allow-discards), written once by `open --persistent` below, as
        // the installer's `refresh/open --persistent` did (alma1: one more
        // header write, so the source's sequence_id too).  A flag
        // bko-holt can't set is refused, before anything is written.
        // LUKS1 has none.
        let persistent = if version == "1" {
            vec![]
        } else {
            match luks2_persistent_options(&c) {
                Ok(o) => o,
                Err(e) => {
                    self.problems.push(format!("LUKS2 on {dev}: its header's {e}"));
                    return;
                }
            }
        };
        let mut a = vec![
            "cryptsetup".to_string(),
            "luksFormat".into(),
            "--batch-mode".into(),
            format!("--type=luks{version}"),
        ];
        // LUKS1's volume key digest iterations, as the source's: luksFormat
        // sets its own (1000 when the keyslot's count is forced, below), so
        // load gives it a volume key of its own and then sets the count and
        // the digest to match (`bko-holt luks1-digest`, load/luks1digest.rs),
        // for SHA-256 headers.  (path, key bytes, iterations.)  A count
        // past `luks1digest::ITERATIONS_MAX` is refused here, not left to
        // take hours in the assemble stage after luksFormat (ext-audit 013).
        let mut vk: Option<(String, u64, u64)> = None;
        if version == "1" {
            let mk = num(&c, "mk_iterations").filter(|&m| m >= 1000);
            let bytes = num(&c, "key_bits")
                .filter(|&k| k > 0 && k % 8 == 0 && k <= 4096)
                .map(|k| k / 8);
            let sha256 = s(&c, "hash").as_deref() == Some("sha256");
            let max = super::luks1digest::ITERATIONS_MAX;
            match (mk, bytes, temp_key_name(&open_as)) {
                (Some(m), _, _) if sha256 && m > u64::from(max) => self.problems.push(format!(
                    "LUKS1 on {dev}: the dump gives its volume key digest {m} PBKDF2 iterations, more than the {max} bko-holt makes one with (cryptsetup's own are about 100000 to 1000000): a damaged or crafted dump"
                )),
                (Some(m), Some(n), Some(t)) if sha256 => {
                    let path = format!("{RUN_DIR}/keys/{t}.volume-key");
                    out.push(Cmd::new(&["mkdir", "-p", "-m", "700", &format!("{RUN_DIR}/keys")]));
                    out.push(Cmd::new(&["dd", "if=/dev/urandom", &format!("of={path}"), &format!("bs={n}"), "count=1", "status=none"]).why(format!(
                        "LUKS1 on {dev}: a volume key for luksFormat, so that its digest can be made with the source's {m} iterations; removed once it is"
                    )));
                    a.push(format!("--volume-key-file={path}"));
                    vk = Some((path, n, m));
                }
                (Some(m), _, _) => self.notes.push(format!(
                    "LUKS1 on {dev}: its volume key digest gets cryptsetup's iterations, not the source's {m} (bko-holt sets them for a sha256 header only; this one's hash is {})",
                    s(&c, "hash").unwrap_or("not recorded".into())
                )),
                _ => {}
            }
        }
        // OpenRC's dmcrypt opens it with a key file whose slot the dump
        // found: never the passphrase's cost.
        let dmcrypt_key = self.dmcrypt_key(&name, &open_as, s(&c, "uuid").as_deref());
        if version == "1" {
            if let Some(ci) = s(&c, "cipher") {
                a.push(format!("--cipher={ci}"));
            }
            if let Some(k) = num(&c, "key_bits") {
                a.push(format!("--key-size={k}"));
            }
            if let Some(h) = s(&c, "hash") {
                a.push(format!("--hash={h}"));
            }
            if let Some(o) = num(&c, "data_offset_bytes") {
                a.push(format!("--offset={}", o / 512));
            }
            // The passphrase's keyslot costs what the source's first did
            // (no benchmark), as LUKS2's below: GRUB's cryptomount (Guix,
            // whose installer makes LUKS1) takes as long to open it as it
            // did there.  Where the dump found the first to be dmcrypt's
            // key file's, the passphrase's own, as far as it could tell.
            let own = dmcrypt_key.and_then(|(_, other)| other);
            if let Some(t) = own.or_else(|| num(&c, "keyslot_iterations")).filter(|&t| t > 0) {
                a.push(format!("--pbkdf-force-iterations={t}"));
            }
        } else {
            let seg = c.at(&["segments", "0"]).cloned().unwrap_or(Value::Null);
            // The PBKDF the new passphrase's keyslot takes: the first source
            // keyslot no token names (deepin: below).  A token's
            // (systemd-cryptenroll's TPM2, FIDO2 or recovery key: Aeon's
            // two) has its minimal PBKDF
            // (PBKDF2, 1000 iterations), meant for a high-entropy key, which
            // on a typed passphrase would cost an attacker nothing; with no
            // other, cryptsetup's own (benchmarked) instead.  deepin's
            // usec-full-crypt token marks its typed passphrase's slot, so
            // that slot's is copied, before any other's (the user's
            // decision, 2026-12-14).
            // A keyslot the dump found a key file opening
            // (`content.key_files`) isn't the passphrase's: left out of
            // the choice while another is left (load/lukskeys.rs).
            // When GRUB reads /boot through it, GRUB's cryptomount asks for
            // the passphrase first, and GRUB before 2.14 opens PBKDF2
            // keyslots only: the keyslot is PBKDF2 always, at the cost
            // `luks_grub_passphrase_keyslot` copies (crypto-3, the user's
            // decision, 2026-12-21), or benchmarked here where the dump
            // leaves that in doubt, and a note says why.
            let grub = self.grub_reads_boot_through(&name);
            let file_slot = if grub { self.crypttab_key_file_slot(&open_as, &c) } else { None };
            let view = self.passphrase_cost_view(&name, &c, file_slot, dmcrypt_key.map(|(n, _)| n));
            let argon2 = if grub { self.grub_opens_argon2() } else { None };
            let (ks, doubt) = if grub {
                match luks_grub_passphrase_keyslot(&c, &view, argon2.as_deref()) {
                    Ok(k) => (k, None),
                    Err(d) => (Value::Null, Some(d)),
                }
            } else {
                (luks_passphrase_keyslot(&view), None)
            };
            // Whose recorded key size is the volume key's.  With nothing
            // copied, a keyslot that may be the passphrase's still, which
            // opens the container: the dump's first may be an unbound one
            // (cryptsetup's --unbound), its key of another size.
            let sized = doubt.as_ref().map_or(&ks, |d| &d.first);
            if let Some((bits, max, cipher)) = opal_key_too_big(&c, sized) {
                let n = self.luks_called(&under);
                self.coded(
                    Problem::new(
                        ProblemCode::OpalKeySize,
                        format!("{n}: its LUKS2 container is encrypted by {cipher} and by the drive itself (OPAL: a hw-opal-crypt segment), and its recorded key, {bits} bits, is both keys together, more than the {max} that cipher takes: cryptsetup luksFormat would refuse to make it anew on {dev} (it would after the disk is wiped), and luksHeaderRestore a header the dump kept: on the source, copy its files elsewhere, make the container anew with software encryption alone (cryptsetup luksFormat without --hw-opal) and put them back, then dump and back up again"),
                    )
                    .with("dev", n.as_str())
                    .with("key_bits", bits),
                );
                return;
            }
            if let Some(why) = inline_integrity_refused(&c, sized) {
                let n = self.luks_called(&under);
                self.coded(
                    Problem::new(
                        ProblemCode::LuksInlineIntegrity,
                        format!("{n}: its LUKS2 container has inline integrity (the requirement inline-hw-tags: a tag for each sector in the drive's own metadata), which load doesn't set up, and {why}: cryptsetup luksFormat would refuse to make it anew on {dev} without integrity (it would after the disk is wiped): on the source, copy its files elsewhere, make the container anew without integrity (cryptsetup luksFormat without --integrity) and put them back, then dump and back up again"),
                    )
                    .with("dev", n.as_str()),
                );
                return;
            }
            // One luksFormat takes, its key all the cipher's: made, but
            // without the integrity.
            if inline_integrity(&c) {
                let n = self.luks_called(&under);
                let by = s(&seg, "integrity").map_or(String::new(), |i| format!("{i}, "));
                self.coded_note(
                    Note::new(
                        NoteCode::LuksIntegrityDropped,
                        format!("{n}: the source's LUKS2 container has inline integrity ({by}the requirement inline-hw-tags: a tag for each sector in the drive's own metadata) and comes back without it: load doesn't set integrity up (it makes the container without luksFormat's --integrity). It is still encrypted, but data changed on the disk, by a fault or by someone, is no longer noticed when it is read"),
                    )
                    .with("dev", n.as_str()),
                );
            }
            // (With no keyslot, no more than the hash, of the new keyslot and
            // the volume key's digest alike: the source's digest's, unless
            // its PBKDF2 keyslots say another.)
            let cost = match doubt.as_ref().and_then(|d| d.hash.as_ref()) {
                Some(h) => vec![format!("--hash={h}")],
                None => luks2_keyslot_cost(&c, &ks),
            };
            // Unread, the keyslots aren't known: the unread branch below adds
            // the PBKDF2 alone, with no note here.
            if let Some(d) = doubt.as_ref().filter(|_| unread.is_none()) {
                a.push("--pbkdf=pbkdf2".into());
                let why = d.why.join("; and ");
                let hash = cost.iter().find_map(|o| o.strip_prefix("--hash=")).map_or(String::new(), |h| format!(" with {h}"));
                self.coded_note(Note::new(NoteCode::LuksPbkdf, format!("LUKS2 on {dev}: GRUB reads /boot through it (GRUB_ENABLE_CRYPTODISK=y), and {why}: the new passphrase's keyslot gets PBKDF2{hash}, which GRUB opens, with cryptsetup's iterations benchmarked here, not the source's (GRUB may take longer to open it than the source's did, and on a machine slower than the source there may be fewer of them than the source had)")).with("dev", dev.as_str()));
            } else if let Some((n, may)) = argon2.as_deref().and_then(|g| {
                // (The commands stay: only a note.)
                let n = num(&ks, "kdf_iterations").filter(|&n| n < WEAK_PASSPHRASE_ITERATIONS)?;
                let kept = keyslots_of(&grub_passphrase_keyslots(&c, &view).1, "argon2");
                (!kept.is_empty()).then(|| (n, format!("{} (argon2), {KEY_FILES}, may be the one it opened: the source's GRUB ({g}) may open argon2 ones too (2.14 and later do), and the key file may hold the typed passphrase itself", keyslots_called(&kept))))
            }) {
                let k = keyslots_called(std::slice::from_ref(&ks));
                self.coded_note(Note::new(NoteCode::LuksPbkdf, format!("LUKS2 on {dev}: GRUB reads /boot through it (GRUB_ENABLE_CRYPTODISK=y), and the new passphrase's keyslot gets the cost of the source's {k}, {n} iterations of PBKDF2, which is little for a typed passphrase (cryptsetup's own benchmark gives far more than {WEAK_PASSPHRASE_ITERATIONS}) and may not be what the source's had: {may}. If {k} wasn't the passphrase's, have cryptsetup benchmark the new one's iterations once the system is restored (cryptsetup luksConvertKey --pbkdf=pbkdf2, with the passphrase)")).with("dev", dev.as_str()));
            } else if ks.is_null()
                && c.get("keyslots")
                    .and_then(Value::as_array)
                    .is_some_and(|k| !k.is_empty())
            {
                self.coded_note(Note::new(NoteCode::LuksPbkdf, format!("LUKS2 on {dev}: every keyslot of the source is a token's (systemd-tpm2, systemd-recovery and the like: high-entropy keys with systemd-cryptenroll's minimal PBKDF), so the new passphrase's keyslot gets cryptsetup's default PBKDF, benchmarked here, not their cost")).with("dev", dev.as_str()));
            }
            if let Some(e) = s(&seg, "encryption") {
                a.push(format!("--cipher={e}"));
            }
            if let Some(k) = luks2_key_bits(&c, sized) {
                a.push(format!("--key-size={k}"));
            }
            if let Some(ss) = num(&seg, "sector_size").or(geometry.map(|g| g.1)) {
                a.push(format!("--sector-size={ss}"));
            }
            if let Some(o) = num(&seg, "offset").or(geometry.map(|g| g.0)) {
                a.push(format!("--offset={}", o / 512));
            }
            a.extend(cost);
            // Unread, the source's PBKDF isn't known: GRUB before 2.14 opens
            // a LUKS2 container by a PBKDF2 keyslot only, never by
            // cryptsetup's default, argon2id.
            if unread.is_some() && self.grub_reads_boot_through(&name) {
                a.push("--pbkdf=pbkdf2".into());
            }
            // (With no metadata read, a size cryptsetup makes no header of
            // would only fail luksFormat, after the wipe.)
            if let Some(h) =
                num(&c, "header_size").filter(|&h| unread.is_none() || super::luksunread::header_size_ok(h))
            {
                a.push(format!("--luks2-metadata-size={h}"));
            }
            if let Some(k) = num(&c, "keyslots_size") {
                a.push(format!("--luks2-keyslots-size={k}"));
            }
            if let Some(x) = s(&c, "subsystem") {
                a.push(format!("--subsystem={x}"));
            }
            if let Some(l) = s(&c, "label") {
                a.push(format!("--label={l}"));
            }
        }
        if let Some(u) = s(&c, "uuid") {
            // Raw text from the source's header: cryptsetup checks a UUID
            // when it writes one, not when it opens the container.
            if crate::stick::is_uuid(&u) {
                a.push(format!("--uuid={u}"));
            } else {
                let n = self.luks_called(&under);
                let source = if version == "1" {
                    "give the container a valid one (cryptsetup luksUUID --uuid), name that in crypttab and the boot configuration and remake the initramfs, then dump and back up again".to_string()
                } else {
                    format!("dump with --keep-luks-header {n} (its own header is then written back as it is) and back up again")
                };
                self.coded(
                    Problem::new(
                        ProblemCode::LayoutInconsistent,
                        format!("{n}: the dump gives its LUKS container the UUID {u:?}, which isn't one (8-4-4-4-12 hex digits): cryptsetup luksFormat would refuse it on {dev}, after the disk is wiped: on the source, {source}; without the source, load a copy of the layout with a valid UUID in its place: the restored crypttab and boot files still name the old one then, and need mending by hand"),
                    )
                    .with("dev", n.as_str()),
                );
            }
        }
        // The key: --key-file, else a temporary random one when the source
        // unlocked it with a key file of its own (replaced in boot), else a
        // prompt for a new passphrase.  Either way the boot stage adds the
        // restored key file, when it's in the restored tree
        // (restored_key_files).  When GRUB reads /boot through it
        // (`cryptodisk`, below), the temporary key and a prompt for a new
        // passphrase too, which stays beside the key file.
        let tab_key = self
            .layout
            .crypttab_entry(&open_as, s(&c, "uuid").as_deref())
            .and_then(|e| s(e, "key_file"))
            .filter(|k| !matches!(k.as_str(), "none" | "-" | ""));
        // A key file behind a link the restored boot can't read (into
        // /dev, /proc, /sys or /run, dangling, a loop, not a regular file;
        // crate::keylink): no keyslot of it can be made, as one on another
        // device.
        let tab_link = tab_key.as_deref().and_then(|k| {
            self.layout
                .crypttab_entry(&open_as, s(&c, "uuid").as_deref())
                .and_then(|e| key_file_link_refusal(e, k))
        });
        let tab_restorable = |k: &str| restorable_key_file(k) && tab_link.is_none();
        // The question this container is (holt-json.md, the plan's keys):
        // what unlocks it, given a --key-file or not.
        // A passphrase the source asked for once at boot for a group
        // (keyscript=decrypt_keyctl: the key field is the key's name, not a
        // file) is a passphrase still, given by --key-file.
        let group = self.key_group(&open_as, s(&c, "uuid").as_deref());
        let keyctl = group != open_as
            || self
                .layout
                .crypttab_entry(&open_as, s(&c, "uuid").as_deref())
                .is_some_and(|e| Self::keyctl_key(e).is_some());
        // GRUB reads /boot through it (GRUB_ENABLE_CRYPTODISK=y: Manjaro's
        // Calamares, openSUSE) and asks for a passphrase before any
        // initramfs, while crypttab's key file is inside: the source had a
        // passphrase's keyslot beside the key file's, and the restore needs
        // one too, or GRUB's prompt is one nothing answers.  The temporary
        // key still makes it, and a new passphrase (--key-file's, else asked
        // for in assemble) gets a keyslot of its own.
        let cryptodisk = tab_key.as_deref().is_some_and(|k| {
            !keyctl
                && tab_restorable(k)
                && temp_key_name(&open_as).is_some()
                && self.grub_reads_boot_through(&name)
        });
        // mkinitcpio's encrypt hook opens it with a key file of its own,
        // which crypttab doesn't name (pearOS's Calamares: crypttab's key
        // field `none`, /crypto_keyfile.bin in FILES): the source had that
        // keyslot beside the passphrase's.  Made as a crypttab key file
        // GRUB reads /boot past is (`cryptodisk`): the temporary key, and
        // a new passphrase (--key-file's, else asked for in assemble); the
        // boot stage adds the restored key file (restored_key_files).  The
        // key is a passphrase still (plan.json's `unlock`), as crypttab
        // says.
        // Likewise a key file the source's dump found opening it though
        // crypttab doesn't name it (`content.key_files`: Calamares's
        // luksbootkeyfile, Linux Lite's /crypto_keyfile.bin in slot 1;
        // load/lukskeys.rs), put back in the source's slot.
        let untabbed = if tab_key.is_none() && !keyctl && temp_key_name(&open_as).is_some() {
            let u = match self.untabbed_key(&name, &open_as) {
                Some(Untabbed::Add(u)) => Some(u),
                Some(Untabbed::Note(n)) => {
                    self.notes.push(n);
                    None
                }
                None => None,
            };
            let notes = self.recorded_key_notes(&name, &open_as, u.as_ref().map(|u| u.path.as_str()));
            self.notes.extend(notes);
            u
        } else {
            // The dump found a key file opening it, which load can't give
            // its slot back here: said, not skipped silently.
            if tab_key.is_none() && self.has_recorded_key_files(&name) {
                self.notes.push(format!(
                    "{open_as}: the dump found a key file opening it (content.key_files), but {}: no keyslot of it is added",
                    if keyctl {
                        "its passphrase is a key group's (crypttab's keyscript)"
                    } else {
                        "its name is one bko-holt can't keep a temporary key under"
                    }
                ));
            }
            None
        };
        let hook_key = untabbed.as_ref().map(|u| u.path.clone());
        // A dracut dump with no record of its key file, on the systems
        // that would get its keyslot back (`dracut_key_unrecorded_note`).
        if tab_key.is_none() && !keyctl && hook_key.is_none() {
            let uuid = s(&c, "uuid");
            if let Some(n) = self.dracut_key_unrecorded_note(&name, &open_as, uuid.as_deref()) {
                self.notes.push(n);
            }
        }
        let unlock = match &tab_key {
            None => "passphrase",
            Some(_) if keyctl => "passphrase",
            Some(k) if !tab_restorable(k) || temp_key_name(&open_as).is_none() => {
                "key_file_elsewhere"
            }
            Some(_) if cryptodisk => "passphrase",
            Some(_) => "temporary",
        };
        let given = self.opts.key_file(&open_as).is_some();
        // Made with the temporary key, which the boot stage swaps for the
        // restored key file: that is the one keyslot it gets.  The
        // source's header had more (the install's passphrase beside the
        // key file, the usual way): said, with the way to keep one
        // (crypto-2).
        if unlock == "temporary" && !given {
            if let Some(n) = self.source_open_keyslots(&name).filter(|&n| n >= 2) {
                let whose = if self.layout.dmcrypt_entry(&open_as, s(&c, "uuid").as_deref()).is_some() {
                    "/etc/conf.d/dmcrypt's"
                } else {
                    "crypttab's"
                };
                self.notes.push(format!(
                    "{open_as}: the source's LUKS header had {n} keyslots a passphrase or key file opens, but only {whose} key file {} gets one again (the boot stage adds it, then removes the temporary key {dev} is made with): any other way in, such as a passphrase typed when the key file isn't at hand, doesn't come back; to keep a passphrase beside the key file, give it with --key-file {open_as}=FILE",
                    tab_key.as_deref().unwrap_or_default()
                ));
            }
        }
        self.key_asks.push(KeyAsk {
            kind: "luks",
            group: group.clone(),
            names: vec![open_as.clone()],
            devices: vec![under.clone()],
            provides: vec![name.clone()],
            unlock,
            given,
            min_bytes: 1,
            max_bytes: 512,
        });
        // Under --json nothing prompts: a new passphrase nobody gives is a
        // problem instead (holt-json.md, "What differs under --json" 3).
        // A keyctl name in crypttab's key field asks for --key-file already
        // (key_file_unrestorable).
        if self.opts.json && tab_key.is_none() && !given {
            self.coded(
                Problem::new(
                    ProblemCode::KeyNeeded,
                    format!("{open_as}: give its new passphrase with --key-file {open_as}=FILE"),
                )
                .with("name", &open_as)
                .with("group", &group)
                .with("kind", "luks"),
            );
        }
        if self.opts.json && cryptodisk && !given {
            let k = tab_key.clone().unwrap_or_default();
            self.coded(
                Problem::new(
                    ProblemCode::KeyNeeded,
                    format!("{open_as}: GRUB reads /boot from it (GRUB_ENABLE_CRYPTODISK=y) and asks for a passphrase before crypttab's key file {k} can be read: give its new passphrase with --key-file {open_as}=FILE"),
                )
                .with("name", &open_as)
                .with("group", &group)
                .with("kind", "luks"),
            );
        }
        if let (Some(why), true) = (&tab_link, given) {
            self.notes.push(format!(
                "{open_as}: crypttab's key file {why}: the restore can't add a keyslot of it, so none is added; {open_as} opens with --key-file's key"
            ));
        }
        let key = match (self.opts.key_file(&open_as), &tab_key) {
            (Some(f), _) => Some(f.to_string()),
            (None, Some(k)) if restorable_key_file(k) && tab_link.is_some() => {
                self.problem_once_coded(needs_key_file_link(&open_as, k, tab_link.as_deref().unwrap_or_default()));
                None
            }
            // A key the restore doesn't bring back (on another device, or
            // not a path in the restored tree): the temporary key would be
            // the container's only one, lost when the rescue system stops.
            (None, Some(k)) if !restorable_key_file(k) => {
                self.problem_once_coded(needs_key_file(&open_as, k));
                None
            }
            (None, Some(_)) if temp_key_name(&open_as).is_none() => {
                self.problem_once_coded(Problem::new(ProblemCode::KeyNameUnusable, format!("{open_as}: a LUKS name bko-holt can't keep a temporary key under: give --key-file {open_as}=FILE")).with("name", &open_as));
                None
            }
            (None, Some(k)) => {
                let tmp = format!(
                    "{RUN_DIR}/keys/{}",
                    temp_key_name(&open_as).unwrap_or_default()
                );
                out.push(Cmd::new(&[
                    "mkdir",
                    "-p",
                    "-m",
                    "700",
                    &format!("{RUN_DIR}/keys"),
                ]));
                out.push(Cmd::new(&["dd", "if=/dev/urandom", &format!("of={tmp}"), "bs=64", "count=1", "status=none"]).why(format!(
                    "{open_as} unlocks with the key file {k} on the restored system; until that's restored, a temporary key"
                )));
                Some(tmp)
            }
            (None, None) => untabbed.as_ref().map(|u| {
                let k = &u.path;
                let tmp = format!(
                    "{RUN_DIR}/keys/{}",
                    temp_key_name(&open_as).unwrap_or_default()
                );
                out.push(Cmd::new(&[
                    "mkdir",
                    "-p",
                    "-m",
                    "700",
                    &format!("{RUN_DIR}/keys"),
                ]));
                let why = if u.hook && self.hook_by_dracut() {
                    format!("{open_as}: the source had a keyslot of the key file {k}, which dracut's install_items carries into the initramfs; until that's restored, a temporary key, and a new passphrase beside it")
                } else if u.hook {
                    format!("{open_as}: mkinitcpio's encrypt hook unlocks it with the key file {k} (FILES=) on the restored system; until that's restored, a temporary key, and a new passphrase beside it")
                } else {
                    format!("{open_as}: the key file {k} ({}) gets its key slot back once it's restored; until then a temporary key, and a new passphrase beside it", u.origin())
                };
                out.push(Cmd::new(&["dd", "if=/dev/urandom", &format!("of={tmp}"), "bs=64", "count=1", "status=none"]).why(why));
                tmp
            }),
        };
        // The recorded key file's slot is the source's: luksFormat's key
        // and the new passphrase keep out of it (load/lukskeys.rs,
        // `slots_around`).
        // A recorded one whose slot the dump's cryptsetup didn't say: the
        // temporary key out of the way still, so the passphrase and the
        // key file take the lowest slots, as they did there.
        let recorded_slot = untabbed.as_ref().filter(|u| u.recorded).and_then(|u| u.slot);
        // So too crypttab's key file, where the dump found its slot.
        let around = match (&untabbed, &tab_key) {
            (Some(u), _) => u.recorded.then_some(u.slot),
            (None, Some(k)) if tab_restorable(k) => self.tabbed_key(&name, k, None, given).and_then(|(n, _)| n).map(Some),
            _ => None,
        };
        let (mut format_slot, mut ask_slot) = match around {
            Some(slot) if key.is_some() => super::lukskeys::slots_around(
                slot,
                crate::lukskeys::slots_of(&version),
                given,
            ),
            _ => (None, None),
        };
        let mut why = if key.is_none() {
            format!("LUKS{version} on {dev}: asks for the new passphrase")
        } else {
            format!("LUKS{version} on {dev}")
        };
        // crypttab's key-slot=N (crypto-5): cryptsetup tries keyslot N
        // alone at boot, so crypttab's key is made in it.  The restored key
        // file's is added in boot (restored_key_files, luksAddKey's
        // --key-slot, which names the new key's keyslot when there is no
        // --new-key-slot: cryptsetup before 2.5 has none):
        // luksFormat's key (the temporary one, or --key-file's) and a new
        // passphrase take other keyslots, so N is free for it.  Else the
        // passphrase crypttab asks for is luksFormat's (typed, or
        // --key-file's), or with mkinitcpio's encrypt hook the new one
        // asked for beside the temporary key.  A key file the dump found
        // in a keyslot crypttab doesn't name (`recorded_slot`) keeps it:
        // the other keys keep out of it, and should crypttab's key-slot=
        // name that same keyslot (which the source's key file held, so the
        // passphrase never opened it there), the dump's keyslots stand and
        // a note says so.
        let tab_entry = self
            .layout
            .crypttab_entry(&open_as, s(&c, "uuid").as_deref())
            .cloned();
        match tab_entry.as_ref().map(|e| crypttab_key_slot(e, &version)) {
            Some(Ok(Some(n))) if recorded_slot == Some(n) => self.notes.push(format!(
                "{open_as}: crypttab's key-slot={n} names the keyslot the dump found {} opening: the key file goes back in it, and the other keys take the keyslots they'd take without key-slot=",
                untabbed.as_ref().map(|u| u.path.as_str()).unwrap_or_default()
            )),
            Some(Ok(Some(n))) => {
                let file_added = tab_key.as_deref().is_some_and(tab_restorable)
                    && (given || temp_key_name(&open_as).is_some());
                let mut others = other_keyslots(n).filter(|&i| Some(i) != recorded_slot);
                if file_added {
                    format_slot = others.next();
                    ask_slot = others.next();
                    why = format!(
                        "{why}; keyslot {n} is left for the restored key file {}, as crypttab's key-slot={n} asks",
                        tab_key.as_deref().unwrap_or_default()
                    );
                } else if hook_key.is_some() && !given {
                    format_slot = others.next();
                    ask_slot = Some(n);
                } else {
                    format_slot = Some(n);
                    why = format!("{why}, in keyslot {n}, as crypttab's key-slot={n} asks");
                }
            }
            Some(Err(v)) => self.notes.push(format!(
                "{open_as}: crypttab's key-slot={v} isn't a keyslot a LUKS{version} header has: left as it is, and keys take the keyslots cryptsetup gives them"
            )),
            _ => {}
        }
        // The new passphrase's keyslot, at the cost luksFormat gave the
        // temporary key's (the source's first keyslot's): cryptsetup asks
        // for it on the terminal, twice.  The temporary key opens the
        // container until boot replaces it with the restored key file.
        let ask = ((cryptodisk || hook_key.is_some()) && !given)
            .then(|| key.clone())
            .flatten()
            .map(|tmp| {
                let mut add = vec![
                    "cryptsetup".to_string(),
                    "luksAddKey".into(),
                    format!("--key-file={tmp}"),
                ];
                add.extend(ask_slot.map(|p| format!("--key-slot={p}")));
                add.extend(
                    a.iter()
                        .filter(|x| {
                            x.starts_with("--pbkdf")
                                || (version != "1" && x.starts_with("--hash="))
                        })
                        .cloned(),
                );
                add.push(dev.clone());
                let why = match &untabbed {
                    Some(u) if u.hook && self.hook_by_dracut() => format!(
                        "{open_as}: crypttab gives it no key file, and dracut's install_items carries {}, whose keyslot the source had: asks for the new passphrase, a keyslot beside the key file's, as the source had",
                        u.path
                    ),
                    Some(u) if u.hook => format!(
                        "{open_as}: crypttab gives it no key file, and mkinitcpio's encrypt hook opens it with {} (FILES=): asks for the new passphrase, a keyslot beside the key file's, as the source had",
                        u.path
                    ),
                    Some(u) => format!(
                        "{open_as}: crypttab gives it no key file, and {} ({}) has a key slot of its own: asks for the new passphrase, a keyslot beside the key file's, as the source had",
                        u.path,
                        u.origin()
                    ),
                    None => format!(
                        "{open_as}: GRUB reads /boot from it (GRUB_ENABLE_CRYPTODISK=y) and asks for a passphrase before crypttab's key file {} can be read: asks for the new passphrase, a keyslot beside the key file's, as the source had",
                        tab_key.as_deref().unwrap_or_default()
                    ),
                };
                Cmd {
                    argv: add,
                    why: Some(why),
                    ..Cmd::default()
                }
            });
        if let Some(n) = format_slot {
            a.push(format!("--key-slot={n}"));
        }
        if let Some(k) = &key {
            a.push(format!("--key-file={k}"));
        }
        a.push(dev.clone());
        out.push(Cmd {
            argv: a,
            why: Some(why),
            ..Cmd::default()
        });
        if let Some((path, _, m)) = &vk {
            let exe = std::env::current_exe()
                .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
            out.push(Cmd::new(&[exe.as_str(), "luks1-digest", dev.as_str(), path.as_str(), m.to_string().as_str()]).why(format!("LUKS1 on {dev}: the volume key digest with the source's {m} iterations (luksFormat's own count is 1000)")));
            out.push(Cmd::new(&["rm", "-f", path]));
        }
        out.extend(ask);
        let mut o = vec!["cryptsetup".to_string(), "open".into()];
        if let Some(k) = &key {
            o.push(format!("--key-file={k}"));
        }
        // The source's persistent flags, into the new header (one write)
        // and onto this mapping too (allow-discards: the restore's own
        // writes may discard through it).
        let why = (!persistent.is_empty()).then(|| {
            format!(
                "LUKS2 on {dev}: opened as {open_as}, and its header given the source's persistent flags ({}), as the source's header had them",
                c.get("config_flags")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        });
        let flagged = !persistent.is_empty();
        o.extend(persistent);
        o.push(dev.clone());
        o.push(open_as.clone());
        out.push(Cmd {
            argv: o,
            why,
            ..Cmd::default()
        });
        // cryptsetup's open exits 0 when it can't write the flags ("Device
        // activated but cannot make flags persistent.") and writes only
        // those the kernel reports active: the header is read back, its
        // config.flags held to exactly the source's (readback.rs,
        // `luks2_flags`).  Only after a flagged open: a flagless or LUKS1
        // source's steps are as they were.
        if flagged {
            let want = super::readback::luks2_flags_want(
                c.get("config_flags").unwrap_or(&Value::Null),
            );
            out.push(Cmd::read_back(&dev, &want).why(format!(
                "LUKS2 on {dev}: cryptsetup open exits 0 even when it can't make the flags persistent"
            )));
        }
        self.closers.push(settled_unless_gone(
            &["cryptsetup", "status", &open_as],
            &format!("{open_as}: not open, nothing to close"),
            &["cryptsetup", "close", &open_as],
        ));
        self.open_luks(&under, &dev, &open_as, key.as_deref());
    }

    /// Whether GRUB reads /boot through the device-mapper device NAME: the
    /// loader is GRUB, the dump's /etc/default/grub has
    /// `GRUB_ENABLE_CRYPTODISK=y`, and the file system of /boot (of /, with
    /// no /boot of its own) sits on NAME, at any depth (LVM on LUKS, every
    /// device of a multi-device btrfs).  A stale /etc/default/grub under
    /// another loader (systemd-boot, rEFInd, Limine) doesn't count, nor a
    /// /boot mount whose device isn't recorded (not judged by /'s instead).
    fn grub_reads_boot_through(&self, name: &str) -> bool {
        if self.layout.str_at(&["boot", "loader", "name"]) != Some("grub")
            || self
                .layout
                .str_at(&["boot", "grub", "default_grub", "GRUB_ENABLE_CRYPTODISK"])
                != Some("y")
        {
            return false;
        }
        let mounts = self.layout.arr(&["storage", "mounts"]);
        let mount = |t: &str| {
            mounts
                .iter()
                .find(|m| m.get("target").and_then(Value::as_str) == Some(t))
        };
        let Some(dev) = mount("/boot").or_else(|| mount("/")).and_then(|m| s(m, "device")) else {
            return false;
        };
        self.reaches(dev, name)
    }

    /// The keyslot crypttab's `key-slot=` names for its key file of the
    /// LUKS2 container opened as OPEN_AS (its LUKS content C).  None where
    /// crypttab gives no key file (keyctl's key name is a passphrase's):
    /// the keyslot isn't the typed passphrase's for that, as systemd tries
    /// /etc/cryptsetup-keys.d/NAME.key in it by itself, and Debian a
    /// keyscript's key.
    fn crypttab_key_file_slot(&self, open_as: &str, c: &Value) -> Option<u64> {
        let e = self.layout.crypttab_entry(open_as, s(c, "uuid").as_deref())?;
        let file = Self::keyctl_key(e).is_none()
            && s(e, "key_file").is_some_and(|k| !matches!(k.as_str(), "none" | "-" | ""));
        if file { crypttab_key_slot(e, "2").ok().flatten() } else { None }
    }

    /// The source's GRUB's version, in a note's words, when it may open
    /// argon2 keyslots (crypto-3); None when it opens none.  GRUB does from
    /// 2.14 on (2.13 was only its development version).  Its packages'
    /// versions say, and LoaderInfo, the running GRUB's, may say a later one.
    /// LoaderInfo alone doesn't rule it out: a 2.12 with argon2 patched in
    /// (the AUR's grub-improved-luks2-git, a package the dump doesn't
    /// record) is a 2.12 there too.  Known limit: such a build under a
    /// package name the dump records, or not in the system at all
    /// (Libreboot's, in flash), can't be told from the release.
    fn grub_opens_argon2(&self) -> Option<String> {
        let packaged: Vec<&str> = GRUB_PACKAGES
            .iter()
            .filter_map(|p| self.layout.str_at(&["boot", "packages", p]))
            .collect();
        if packaged.is_empty() {
            return Some("its version isn't in the dump".into());
        }
        let ran = self
            .layout
            .str_at(&["boot", "efi", "loader_interface", "loader_info"])
            .and_then(|i| i.strip_prefix("GRUB "));
        packaged
            .into_iter()
            .chain(ran)
            .find(|v| super::reformat::package_version(v).is_none_or(|n| n >= (2, 13)))
            .map(str::to_string)
    }

    /// `OpenMandriva` Lx ROME (docs/design/openmandriva.md): no shim, GRUB 2
    /// as grub2-install wrote it, dracut over libarchive's bsdcpio.
    pub(crate) fn is_openmandriva(&self) -> bool {
        self.layout.str_at(&["os", "id"]) == Some("openmandriva")
    }

    /// The UUIDs of the LUKS containers GRUB reads /boot through (as
    /// `grub_reads_boot_through`: `GRUB_ENABLE_CRYPTODISK=y`, the file
    /// system of /boot, else of /, at any depth), in the order found.
    fn boot_luks_uuids(&self) -> Vec<String> {
        let mut uuids = Vec::new();
        if self.layout.str_at(&["boot", "loader", "name"]) != Some("grub")
            || self
                .layout
                .str_at(&["boot", "grub", "default_grub", "GRUB_ENABLE_CRYPTODISK"])
                != Some("y")
        {
            return uuids;
        }
        let mounts = self.layout.arr(&["storage", "mounts"]);
        let mount = |t: &str| {
            mounts
                .iter()
                .find(|m| m.get("target").and_then(Value::as_str) == Some(t))
        };
        let Some(dev) = mount("/boot").or_else(|| mount("/")).and_then(|m| s(m, "device")) else {
            return uuids;
        };
        let mut todo = vec![dev];
        let mut seen = BTreeSet::new();
        while let Some(d) = todo.pop() {
            if !seen.insert(d.clone()) {
                continue;
            }
            if let Some(c) = self.layout.content(&d) {
                if s(c, "type").as_deref() == Some("crypto_LUKS") {
                    if let Some(u) = s(c, "uuid").filter(|u| !uuids.contains(u)) {
                        uuids.push(u);
                    }
                }
            }
            todo.extend(self.layout.slaves(&d));
        }
        uuids
    }

    /// `OpenMandriva` (docs/design/openmandriva.md, "Boot"): with /boot inside
    /// a LUKS container GRUB reads (`boot_luks_uuids`), the grubx64.efi
    /// grub2-install has just written, LOADER (the rescue system's path;
    /// SHOWN, its path on the ESP),
    /// must open it: grub2-install embeds `cryptomount -u` with the
    /// container's UUID (without its dashes, as grub-probe gives it; with
    /// them, as older GRUBs did), which load made again with the source's.
    /// The boot stage stops here when it doesn't, rather than leave a
    /// machine that stops in grub rescue.  None without such a container.
    fn cryptomount_check(&self, loader: &str, shown: &str) -> Option<Cmd> {
        let uuids = self.boot_luks_uuids();
        if uuids.is_empty() {
            return None;
        }
        let q = shell_quote(loader);
        let script: Vec<String> = uuids
            .iter()
            .filter(|u| u.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))
            .map(|u| {
                let msg = format!("{loader}: no `cryptomount -u {u}` in it: GRUB couldn't open /boot's LUKS container");
                format!(
                    "grep -aqiE 'cryptomount -u ({}|{u})' {q} || {{ printf '%s\\n' {} >&2; exit 1; }}",
                    u.replace('-', ""),
                    shell_quote(&msg)
                )
            })
            .collect();
        if script.is_empty() {
            return None;
        }
        Some(Cmd::new(&["sh", "-c", &script.join("; ")]).why(format!(
            "OpenMandriva: /boot is inside LUKS {}: the new {} must open it (its embedded cryptomount -u)",
            uuids.join(", "),
            shown
        )))
    }

    /// Whether the source device DEV sits on the device-mapper device NAME,
    /// at any depth (or is it): LVM on LUKS, every device of a
    /// multi-device btrfs.
    fn reaches(&self, dev: String, name: &str) -> bool {
        let mut todo = vec![dev];
        let mut seen = BTreeSet::new();
        while let Some(d) = todo.pop() {
            if d == name {
                return true;
            }
            if seen.insert(d.clone()) {
                todo.extend(self.layout.slaves(&d));
                // A btrfs over several devices: GRUB reads them all (the
                // mount records one).
                if let Some(fs) = self.btrfs_fs_on(&d) {
                    todo.extend(
                        fs.get("devices")
                            .and_then(Value::as_array)
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                            .map(str::to_string),
                    );
                }
            }
        }
        false
    }

    /// `keep_header` (docs/design/ubuntu-core.md, Decision 2): the LUKS2
    /// header the dump kept, written back with luksHeaderRestore and opened
    /// with --key-file (by the container's name, its LUKS label or the
    /// device): the source's volume key, keyslots and tokens, so whatever
    /// opened it there (a TPM-sealed key, a recovery key) opens it here.  No
    /// luksFormat, no luksAddKey, no token change.  NAME is the opened
    /// container's source device.
    #[allow(clippy::too_many_arguments)]
    fn luks_keep_header(
        &mut self,
        name: &str,
        under: &str,
        dev: &str,
        open_as: &str,
        c: &Value,
        h: &Value,
        out: &mut Vec<Cmd>,
    ) {
        let label = s(c, "label");
        if s(c, "version").as_deref() != Some("2") {
            self.problems.push(format!("{under}: the dump kept its LUKS header, which is LUKS{}: load keeps LUKS2 headers only", s(c, "version").unwrap_or("?".into())));
            return;
        }
        if self.opts.new_uuids {
            self.problems.push(format!("{under}: --new-uuids, and the dump kept its LUKS2 header, which carries the source's UUID"));
        }
        let file = crate::luksheader::path_at_load(
            self.opts.luks_header_dir.as_deref(),
            &self.opts.layout,
            &s(h, "file").unwrap_or_default(),
        );
        let bad_file = crate::luksheader::check_file(&file, h);
        if let Some(e) = &bad_file {
            self.problems.push(format!("{under}: the LUKS2 header the dump kept: {e} (dump wrote it to {}; give its directory with --luks-header-dir, where `bko-holt luks-headers` fetches it from the backup)", s(h, "written_to").unwrap_or_default()));
        }
        // The data segment must fit the partition it's restored to.
        // A segment of a fixed size must fit whole; a `dynamic` one (Ubuntu
        // Core's) takes what follows its offset, so only that is checked.
        let seg = c.at(&["segments", "0"]).cloned().unwrap_or(Value::Null);
        let offset = num(&seg, "offset").unwrap_or(0);
        if let Some(have) = self.layout.device(under).and_then(|v| num(v, "size_bytes")) {
            match num(&seg, "size") {
                Some(size) if have < offset.saturating_add(size) => {
                    self.problems.push(format!("{under}: its kept LUKS2 header's data segment needs {} bytes, and the partition here has {have}", offset.saturating_add(size)));
                }
                None if have <= offset => {
                    self.problems.push(format!("{under}: its kept LUKS2 header's data segment starts at {offset} bytes, past the partition here ({have} bytes)"));
                }
                _ => {}
            }
        }
        self.kept_requirements(under, c);
        // Metadata the dump couldn't read is read from that file
        // (luksunread.rs): without it, its problem alone is said.
        let wipe = if bad_file.is_some() && super::luksunread::unread(c).is_some() {
            self.luks_unread.push((self.luks_called(under), under.to_string()));
            vec![]
        } else {
            self.kept_wipe(name, under, dev, c)
        };
        let key = self
            .opts
            .key_file(open_as)
            .or_else(|| label.as_deref().and_then(|l| self.opts.key_file(l)))
            .or_else(|| self.opts.key_file(under))
            .map(str::to_string);
        // The question it is: a key it already has (holt-json.md, the plan's
        // keys: old_passphrase, no new one).  --key-file takes any of its
        // three names; the messages name its label first.
        let first = label.clone().unwrap_or_else(|| open_as.to_string());
        let mut names = vec![first.clone()];
        for n in [open_as, under] {
            if !names.iter().any(|x| x == n) {
                names.push(n.to_string());
            }
        }
        let node_name = crate::sys::dm_escaped(open_as);
        let provides = self
            .layout
            .arr(&["storage", "dm_devices"])
            .iter()
            .filter(|d| {
                let n = d.at(&["dm", "dm_name"]).and_then(Value::as_str);
                n == Some(open_as) || n == Some(&node_name)
            })
            .filter_map(|d| s(d, "name"))
            .collect();
        self.key_asks.push(KeyAsk {
            kind: "luks_kept_header",
            group: first,
            names,
            devices: vec![under.to_string()],
            provides,
            unlock: "old_passphrase",
            given: key.is_some(),
            min_bytes: 1,
            max_bytes: 512,
        });
        let Some(key) = key else {
            let name = label.clone().unwrap_or_else(|| open_as.to_string());
            let how = if super::gnomeos::of(&self.layout.v).is_some() {
                "GNOME OS: its recovery key as text, the dashed groups exactly with no newline, as `printf %s KEY > FILE` writes them"
            } else if super::deepin::of(&self.layout.v).is_some() {
                super::deepin::KEY_HOW
            } else {
                "Ubuntu Core: its recovery key, made into FILE by `bko-holt recovery-key-file FILE`"
            };
            let text = format!(
                "{under}: its LUKS2 header is kept, so it opens only with a key it already has: give --key-file {name}=FILE ({how})"
            );
            self.coded(Problem::new(ProblemCode::KeptHeaderKeyNeeded, text).with("name", &name));
            return;
        };
        if !wipe.is_empty() {
            self.kept.push(super::keptwipe::KeptWipe {
                under: under.to_string(),
                dev: dev.to_string(),
                disks: self.disks_under(under),
            });
        }
        out.extend(wipe);
        let restore = Cmd::new(&["cryptsetup", "luksHeaderRestore", "--batch-mode", dev, "--header-backup-file", &file]).why(format!(
            "LUKS2 on {dev}: the source's header{}, kept byte for byte (its volume key, keyslots and tokens); no luksFormat, no luksAddKey",
            label.map(|l| format!(" ({l})")).unwrap_or_default()
        ));
        // J20's hash takes the header by the SHA-256 the dump kept, which
        // its file was checked against above, not by the file's path: that
        // is where this rescue system keeps it (--luks-header-dir: a
        // bko-rescue session's directory, a test's temp tree; or beside the
        // layout), and the same plan has the same hash wherever that is.
        let kept_sha = format!("sha256:{}", s(h, "sha256").unwrap_or_default());
        out.push(Cmd {
            planned_argv: Some(
                ["cryptsetup", "luksHeaderRestore", "--batch-mode", dev, "--header-backup-file", kept_sha.as_str()]
                    .map(str::to_string)
                    .to_vec(),
            ),
            ..restore
        });
        out.push(Cmd::new(&[
            "cryptsetup",
            "open",
            &format!("--key-file={key}"),
            dev,
            open_as,
        ]));
        self.closers.push(settled_unless_gone(
            &["cryptsetup", "status", open_as],
            &format!("{open_as}: not open, nothing to close"),
            &["cryptsetup", "close", open_as],
        ));
        self.open_luks(under, dev, open_as, Some(&key));
    }

    /// What a kept header would bring back with it, zeroed on DEV before
    /// the header is written there.  The header has the source's volume key,
    /// so on the source's own disk (or one restored to before) the old
    /// ciphertext, which the partition stage left beyond the partition's
    /// ends, decrypts to the old contents: pvcreate refuses a physical volume
    /// that is in a group ("without -ff", deepin's first real cycle), LVM,
    /// md or udev may take the old layers up as soon as the container is
    /// open, and an LV load leaves empty (NTFS, a closed LUKS container)
    /// would have its old filesystem.  A container luksFormat makes has a
    /// new volume key, and none of this.  So, on the raw device, where
    /// nothing sees the old signatures even for a moment: both ends of each
    /// data segment, and of each LV of the group on the container, which
    /// vgcfgrestore puts back at the same extents.
    ///
    /// Only the assemble stage has this, and it would clear a finished
    /// restore just as well: `--through` runs assemble again once close has
    /// taken the containers' nodes away, the partition stage skipped by its
    /// record (or by the table alone, without --erase).  So such a run is
    /// refused before it writes anything, unless this session's partition
    /// stage has just emptied the disk, and the stage's first command looks
    /// at every container once more (load/keptwipe.rs).  wipefs goes first,
    /// for its `O_EXCL` open: a container still open stops there, with
    /// nothing of it written.  And the header goes on last, so no offset here
    /// can harm it.
    fn kept_wipe(&mut self, name: &str, under: &str, dev: &str, c: &Value) -> Vec<Cmd> {
        let segs = c.get("segments").and_then(Value::as_array);
        let segs: Vec<(Option<u64>, Option<u64>, bool)> = segs
            .into_iter()
            .flatten()
            .map(|g| {
                (
                    num(g, "offset").filter(|o| o % 512 == 0),
                    num(g, "size"),
                    g.get("integrity").is_some_and(|i| !i.is_null()),
                )
            })
            .collect();
        if segs.is_empty() || segs.iter().any(|(o, _, _)| o.is_none()) {
            self.problems.push(format!("{under}: the dump doesn't say where its kept LUKS2 header's data segment starts, so what the source's volume key would bring back there can't be cleared"));
            return vec![];
        }
        if segs.iter().any(|(_, _, integrity)| *integrity) {
            self.problems.push(format!("{under}: its kept LUKS2 header has dm-integrity under the data segment, whose superblock and tags aren't in the header: load can't make them again"));
            return vec![];
        }
        let mut out = vec![Cmd::new(&["wipefs", "--all", dev]).why(format!(
            "{dev}: what the source's volume key would bring back of its old contents, cleared before its header is there (wipefs first: it refuses a container still open)"
        ))];
        for (offset, size, _) in &segs {
            out.push(zero_segment(dev, offset.unwrap_or(0), *size).why(format!(
                "{under}: its data segment's first {} MiB and last {} MiB",
                KEPT_HEAD >> 20,
                ZERO_TAIL >> 20
            )));
        }
        // With one segment, a byte of the container is that byte of the
        // segment; with more (a reencryption under way) the LVs aren't
        // worked out.
        let [(Some(offset), size, _)] = segs[..] else {
            return out;
        };
        let have = self.layout.device(under).and_then(|v| num(v, "size_bytes"));
        let end = size.map_or(have, |s| offset.checked_add(s));
        let mut lvs: Vec<(String, u64, u64)> = Vec::new();
        for vg in self.layout.arr(&["storage", "lvm", "volume_groups"]) {
            let pvs = vg.get("physical_volumes").and_then(Value::as_array);
            for pv in pvs.into_iter().flatten() {
                if s(pv, "device").as_deref() == Some(name) {
                    let vn = s(vg, "name").unwrap_or_default();
                    lvs.extend(
                        lv_ends(vg, pv, KEPT_HEAD)
                            .into_iter()
                            .map(|(l, o, n)| (format!("{vn}/{l}"), o, n)),
                    );
                }
            }
        }
        let mut last = String::new();
        for (lv, o, len) in lvs {
            let Some(at) = offset.checked_add(o).filter(|a| {
                a % 512 == 0
                    && len % 512 == 0
                    && a.checked_add(len)
                        .is_some_and(|e| end.is_some_and(|end| e <= end))
            }) else {
                continue;
            };
            let mut z = zero_at(dev, at, len);
            if lv != last {
                z = z.why(format!("{lv}: where it starts and ends in the container"));
                last = lv;
            }
            out.push(z);
        }
        out
    }

    fn vg(&mut self, vg: &Value, out: &mut Vec<Cmd>) {
        let name = s(vg, "name").unwrap_or_default();
        if self.lost_pv_problems(&name) {
            return;
        }
        let text = match vg_metadata(vg) {
            Ok(t) => t,
            Err(e) => {
                self.problems.push(format!("volume group {name:?}: {e}"));
                return;
            }
        };
        let file = format!("{RUN_DIR}/lvm/{name}.vg");
        out.push(Cmd::new(&[
            "mkdir",
            "-p",
            "-m",
            "700",
            &format!("{RUN_DIR}/lvm"),
        ]));
        // (Its seqno is set below, once the plan's later writes are known.)
        let text_at = out.len();
        out.push(Cmd::write_file(&file, text).why(format!(
            "volume group {name}: its metadata, for pvcreate and vgcfgrestore"
        )));
        // LVM sees the group's own PVs only (--devices, and no devices file):
        // a group of the same name elsewhere on this system, or a PV of
        // another's with one of this group's UUIDs, is never what these
        // commands act on (target.rs refuses the first, for the boot stage's
        // sake).
        let pvs: Vec<(String, String)> = vg
            .get("physical_volumes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|pv| {
                let src = s(pv, "device").unwrap_or_default();
                (
                    self.names.node(&src),
                    s(pv, "id").unwrap_or_default(),
                )
            })
            .collect();
        let devices = pvs
            .iter()
            .map(|(d, _)| d.as_str())
            .collect::<Vec<_>>()
            .join(",");
        for (dev, id) in &pvs {
            out.push(Cmd::new(&lvm_argv(
                "pvcreate",
                &devices,
                &["--uuid", id, "--restorefile", &file, dev],
            )));
        }
        out.push(Cmd::new(&lvm_argv(
            "vgcfgrestore",
            &devices,
            &["--file", &file, &name],
        )));
        out.push(Cmd::new(&lvm_argv(
            "vgchange",
            &devices,
            &["--activate", "y", &name],
        )));
        // Thin pools and their thin LVs, which vgcfgrestore left out: made
        // empty by lvcreate, at the dump's sizes and names, before the
        // format stage formats the thin LVs.
        out.extend(self.accepted_wipes(vg));
        let thin = self.thin(vg).unwrap_or_default();
        self.notes.extend(thin.spare_note.clone());
        // Flags set once the stages that write are done (close runs its
        // closers last first, so these before the group's vgchange -an): a
        // read-only LV can't be formatted or restored into, and lvcreate
        // doesn't activate an LV it makes with ACTIVATION_SKIP.
        let mut later: Vec<Cmd> = vec![];
        let attrs = |lv: &str, at: &LvAttrs, a: &mut Vec<String>, later: &mut Vec<Cmd>| {
            for tag in &at.tags {
                a.extend(["--addtag".into(), tag.clone()]);
            }
            let full = format!("{name}/{lv}");
            if at.activation_skip {
                later.push(
                    Cmd::new(&lvm_argv(
                        "lvchange",
                        &devices,
                        &["--setactivationskip", "y", &full],
                    ))
                    .why(format!("{full}: ACTIVATION_SKIP, as on the source")),
                );
            }
            if at.read_only {
                later.push(
                    Cmd::new(&lvm_argv(
                        "lvchange",
                        &devices,
                        &["--permission", "r", &full],
                    ))
                    .why(format!("{full}: read-only, as on the source")),
                );
            }
        };
        for lv in vg
            .get("logical_volumes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let ln = s(lv, "name").unwrap_or_default();
            if ln.is_empty() || thin.dropped.contains(&ln) {
                continue;
            }
            let at = LvAttrs::of(lv);
            let full = format!("{name}/{ln}");
            if at.activation_skip {
                later.push(
                    Cmd::new(&lvm_argv(
                        "lvchange",
                        &devices,
                        &["--setactivationskip", "y", &full],
                    ))
                    .why(format!("{full}: ACTIVATION_SKIP, as on the source")),
                );
            }
            if at.read_only {
                later.push(
                    Cmd::new(&lvm_argv(
                        "lvchange",
                        &devices,
                        &["--permission", "r", &full],
                    ))
                    .why(format!("{full}: read-only, as on the source")),
                );
            }
        }
        for p in &thin.pools {
            let (data, meta) = (lvm_size(p.data_bytes), lvm_size(p.meta_bytes));
            let mut a: Vec<String> = [
                "--yes",
                "--type",
                "thin-pool",
                "-n",
                &p.name,
                "-L",
                &data,
                "--poolmetadatasize",
                &meta,
            ]
            .iter()
            .map(ToString::to_string)
            .collect();
            if let Some((n, size)) = p.data_stripes {
                a.extend(["-i".into(), n.to_string(), "-I".into(), lvm_size(size)]);
            }
            if let Some(c) = p.chunk_bytes {
                a.extend(["--chunksize".into(), lvm_size(c)]);
            }
            if let Some(d) = &p.discards {
                a.extend(["--discards".into(), d.clone()]);
            }
            a.extend(["--zero".into(), if p.zero { "y" } else { "n" }.into()]);
            // (Not --errorwhenfull: lvm2 2.03's lvcreate refuses it with
            // --type thin-pool, "unsupported with thin pools" (HoltTest1's
            // vanilla3, V7); a new pool queues writes when full, and
            // lvchange sets error-when-full just after, below, where the
            // source's had it.)
            a.extend([
                "--poolmetadataspare".into(),
                if thin.spare { "y" } else { "n" }.into(),
            ]);
            // A read-only pool stays as lvcreate makes it: its thin LVs are
            // what format and restore write to.
            let pool_attrs = LvAttrs {
                read_only: false,
                ..p.attrs.clone()
            };
            attrs(&p.name, &pool_attrs, &mut a, &mut later);
            a.push(name.clone());
            let rest: Vec<&str> = a.iter().map(String::as_str).collect();
            let thins = p
                .thins
                .iter()
                .map(|l| format!("{name}/{}", l.name))
                .collect::<Vec<_>>()
                .join(", ");
            out.push(Cmd::new(&lvm_argv("lvcreate", &devices, &rest)).why(format!(
                "volume group {name}: thin pool {} (data {}, metadata {}) made again by lvcreate, empty; its LV UUID, its data and metadata LVs', {} and their device ids are new (vgcfgrestore keeps the PVs', the group's and its other LVs' UUIDs); tags, activation skip and read-only are set as on the source, a profile and crop_metadata aren't carried over{}",
                p.name,
                crate::report::human(p.data_bytes),
                crate::report::human(p.meta_bytes),
                if thins.is_empty() { "its thin LVs' (it has none)".to_string() } else { format!("those of its thin LVs ({thins})") },
                if p.attrs.read_only { "; the pool itself was read-only, and is made read-write" } else { "" },
            )));
            // (Only then: lvchange fails when the flag is already as asked,
            // "Error when full is already unset".)
            if p.error_when_full {
                let full = format!("{name}/{}", p.name);
                out.push(
                    Cmd::new(&lvm_argv(
                        "lvchange",
                        &devices,
                        &["--errorwhenfull", "y", &full],
                    ))
                    .why(format!(
                        "{full}: errors at once when its data space is full, as on the source"
                    )),
                );
            }
            let auto_off = |lv: &str| {
                thin.no_autoactivation.contains(lv).then(|| {
                    let full = format!("{name}/{lv}");
                    Cmd::new(&no_autoactivation(&devices, &full))
                        .why(format!("{full}: no autoactivation, as on the source"))
                })
            };
            out.extend(auto_off(&p.name));
            out.extend(super::rawvol::pool_use_note(&name, p, &mut self.problems));
            self.pool_unshared(vg, p);
            self.pool_snapshots_note(vg, p);
            for l in &p.thins {
                // A thin snapshot waits for its origin's content: the restore
                // stage makes it (load/rawvol.rs).
                if l.origin.is_some() {
                    continue;
                }
                let v = lvm_size(l.bytes);
                let mut a: Vec<String> = [
                    "--type",
                    "thin",
                    "-V",
                    &v,
                    "-n",
                    &l.name,
                    "--thinpool",
                    &p.name,
                ]
                .iter()
                .map(ToString::to_string)
                .collect();
                attrs(&l.name, &l.attrs, &mut a, &mut later);
                a.push(name.clone());
                let rest: Vec<&str> = a.iter().map(String::as_str).collect();
                out.push(
                    Cmd::new(&lvm_argv("lvcreate", &devices, &rest)).why(format!(
                        "thin LV {name}/{}: {} virtual, device id {} on the source",
                        l.name,
                        crate::report::human(l.bytes),
                        l.device_id
                    )),
                );
                out.extend(auto_off(&l.name));
            }
        }
        // The group's seqno after this plan, the source's (`restore_seqno`):
        // the file's is one short of it for vgcfgrestore's commit and one
        // more for each of close's lvchanges (a read-only LV's, an
        // ACTIVATION_SKIP LV's), at least 0, so a source seqno too small
        // for them leaves the group above it.  (Close runs each only where
        // `lvs` finds its LV, `lv_flag_closer`: on a load that got this far
        // all of them, since vgcfgrestore made every LV they name; one that
        // stopped earlier has no group to check.)  Not with thin pools:
        // lvcreate commits a pool or a thin LV two or three times (a new
        // spare), as the LVM version has it.  Nor where the fit changed the group
        // (`Mapping::fitted_vgs`): there the restored /etc/lvm/backup
        // describes the group before the fit, and a seqno other than its
        // own is what makes LVM write it anew.  Both keep the dump's seqno
        // in the file and come out above the source's.  Not counted: the
        // restore stage's thin snapshots (rawvol.rs), and a resumed load's
        // open and close, which run a read-only LV's and an ACTIVATION_SKIP
        // LV's lvchanges again.
        let source = num(vg, "seqno");
        let exact = thin.pools.is_empty() && !self.names.mapping.fitted_vgs.contains(&name);
        if exact {
            let writes = later
                .iter()
                .filter(|c| c.argv.first().is_some_and(|a| a == "lvchange"))
                .count() as u64;
            match vg_metadata_at(vg, restore_seqno(source, writes)) {
                Ok(t) => out[text_at].stdin = Some(t),
                Err(e) => self.problems.push(format!("volume group {name:?}: {e}")),
            }
        }
        self.closers.push(settled_unless_gone(
            &lvm_argv("vgs", &devices, &[&name]),
            &format!("volume group {name}: not found, nothing to deactivate"),
            &lvm_argv("vgchange", &devices, &["--activate", "n", &name]),
        ));
        // (Closers run last first: this after close's lvchanges, before the
        // group's vgchange -an.)
        if let Some(want) = source.filter(|_| exact) {
            self.closers.push(seqno_check(&name, &devices, want));
        }
        // open: the PVs read back, close's read-only LVs writable again,
        // the group active (load/open.rs).
        let read_only: Vec<String> = later
            .iter()
            .filter(|c| c.argv.windows(2).any(|w| w[0] == "--permission" && w[1] == "r"))
            .filter_map(|c| c.argv.last().cloned())
            .collect();
        let pv_srcs: Vec<(String, String)> = vg
            .get("physical_volumes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|pv| s(pv, "device").unwrap_or_default())
            .zip(pvs.iter().map(|(d, _)| d.clone()))
            .collect();
        self.open_vg(&name, &devices, &pv_srcs, &read_only);
        self.closers
            .extend(later.into_iter().map(|c| lv_flag_closer(c, &devices)));
    }

    /// The `pools_from_labels` record of imported pool P: the one of P's own
    /// GUID (`properties.guid`), as a stale exported pool (an earlier
    /// install's rpool on another disk) may have the same name and sort
    /// first (audit zfs-3, `fit::one_pool`); by name where the dump has no
    /// GUID for P.
    fn pool_labels(&self, p: &Value) -> Option<Value> {
        let labels = self.layout.arr(&["storage", "zfs", "pools_from_labels"]);
        let found = match imported_guid(p) {
            Some(g) => labels
                .iter()
                .find(|l| guid_text(l.get("pool_guid")).as_deref() == Some(g.as_str())),
            None => {
                let name = s(p, "name");
                labels.iter().find(|l| s(l, "name").is_some() && s(l, "name") == name)
            }
        };
        found.cloned()
    }

    /// A hot spare's or cache device's labels (`aux_label`, label record L)
    /// are made with the pool that has the device as its spare or cache; on
    /// a device no imported pool of POOLS has so, they are said, and nothing
    /// is made there.
    fn aux_note(&mut self, l: &Value, pools: &[Value]) {
        let mut theirs: Vec<String> = Vec::new();
        for p in pools {
            for k in ["spares", "l2cache"] {
                for (n, v) in p
                    .at(&["vdevs", k])
                    .and_then(Value::as_object)
                    .into_iter()
                    .flatten()
                {
                    let path = v.get("path").and_then(Value::as_str).unwrap_or(n);
                    theirs.extend(self.names.src_of_path(path));
                }
            }
        }
        let left: Vec<String> = l
            .get("member_devices")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|d| !theirs.iter().any(|t| t == d))
            .map(str::to_string)
            .collect();
        if !left.is_empty() {
            self.notes.push(format!(
                "{}: a ZFS hot spare's or cache device's label, of no pool the dump has imported: nothing is made there",
                left.join(", ")
            ));
        }
    }

    /// What `one_of` made of pool NAME's replacing and spare vdevs, said;
    /// the devices it leaves out, or makes a spare not in use, kept for
    /// status, whose close check doesn't look for the pool's label there
    /// (`Built::zfs_set_aside`).
    fn aside_notes(&mut self, name: &str, aside: Vec<Aside>) {
        for a in aside {
            let kept = a.kept.clone().unwrap_or_else(|| "?".into());
            let left = a.left.join(", ");
            self.notes.push(if a.kind == "replacing" {
                format!(
                    "ZFS pool {name}: {} was a replace in progress when the dump was made; the pool is made with {kept} in its place, as it is once the replace is done{}",
                    a.vdev,
                    if left.is_empty() {
                        String::new()
                    } else {
                        format!(", and nothing is made on {left}")
                    }
                )
            } else if let Some(g) = &a.gone {
                format!(
                    "ZFS pool {name}: hot spare {kept} stood in for {g} ({}), which was gone when the dump was made; the pool is made with {kept} in its place, as `zpool detach` of the gone device leaves it, and {kept} is no longer a spare{}",
                    a.vdev,
                    if left.is_empty() {
                        String::new()
                    } else {
                        format!("; nothing is made on {left}")
                    }
                )
            } else {
                format!(
                    "ZFS pool {name}: hot spare {} stood in for {kept} ({}) when the dump was made; the pool is made with {kept}, and the spare is its spare again, not in use",
                    if left.is_empty() { "?" } else { left.as_str() },
                    a.vdev
                )
            });
            for d in a.left {
                if !self.zfs_set_aside.contains(&d) {
                    self.zfs_set_aside.push(d);
                }
            }
        }
    }

    /// The hostid in the source's labels of pool NAME (the dump's
    /// `storage.zfs.pools_from_labels`), where load runs on Linux (spl's
    /// hostid, `under_hostid`): what the restored pool is made and imported
    /// under (F6).  None without one, or with one of more than 32 bits.
    pub(crate) fn source_hostid(&self, name: &str) -> Option<u64> {
        if !self.fam.is_none_or(crate::other::Family::on_linux) {
            return None;
        }
        self.layout
            .arr(&["storage", "zfs", "pools_from_labels"])
            .iter()
            .find(|l| s(l, "name").as_deref() == Some(name))
            .and_then(|l| num(l, "hostid"))
            .filter(|&h| h > 0 && h <= u64::from(u32::MAX))
    }

    fn pool(&mut self, p: &Value, out: &mut Vec<Cmd>) {
        let name = s(p, "name").unwrap_or_default();
        let mut words = vec![];
        let mut leaves = vec![];
        let mut probs = vec![];
        let root = p
            .at(&["vdevs", "vdevs"])
            .and_then(Value::as_object)
            .and_then(|o| o.first())
            .and_then(|(_, r)| r.get("vdevs"))
            .cloned();
        let Some(root) = root else {
            self.problems.push(format!("ZFS pool {name}: its vdev tree isn't in the dump (zpool status -j failed when it was made)"));
            return;
        };
        let mut aside = vec![];
        vdev_words(&self.names, &root, "", &mut words, &mut leaves, &mut probs, &mut aside);
        // A spare made in a gone device's place (`one_of`) is the pool's
        // device now, no longer one of its spares.
        let promoted: Vec<String> = aside
            .iter()
            .filter(|a| a.gone.is_some())
            .filter_map(|a| a.kept.clone())
            .collect();
        for (k, class) in [("logs", "log"), ("l2cache", "cache"), ("spares", "spare")] {
            if let Some(t) = p.at(&["vdevs", k]).filter(|v| !v.is_null()) {
                let t = match t {
                    Value::Obj(o) if k == "spares" && !promoted.is_empty() => Value::Obj(
                        o.iter()
                            .filter(|(n, v)| {
                                let path = v.get("path").and_then(Value::as_str).unwrap_or(n);
                                !self
                                    .names
                                    .src_of_path(path)
                                    .is_some_and(|d| promoted.contains(&d))
                            })
                            .cloned()
                            .collect(),
                    ),
                    _ => t.clone(),
                };
                vdev_words(&self.names, &t, class, &mut words, &mut leaves, &mut probs, &mut aside);
            }
        }
        self.aside_notes(&name, aside);
        // zpool refuses a device named twice ("one or more vdevs refer to
        // the same device"), at assemble, after the wipe: a gone device's
        // old name that another device has now, say (audit lead-2).
        let mut twice: Vec<&String> = Vec::new();
        for (i, d) in leaves.iter().enumerate() {
            if leaves[..i].contains(d) && !twice.contains(&d) {
                twice.push(d);
            }
        }
        if !twice.is_empty() {
            probs.push(format!(
                "ZFS pool {name}: its vdev tree names {} more than once (a device gone when the dump was made, whose old name another device has now?), and zpool refuses that; dump again with the pool whole, or with the gone device detached (`zpool detach`)",
                twice.iter().map(|d| d.as_str()).collect::<Vec<_>>().join(", ")
            ));
        }
        probs.extend(unmade_classes(&name, p));
        self.problems.extend(probs);
        let mut a = vec![
            "zpool".to_string(),
            "create".into(),
            "-f".into(),
            "-d".into(),
            "-o".into(),
            "cachefile=none".into(),
        ];
        // The system load runs on has a pool of this name already (an
        // illumos rescue system's rpool): this one goes by another name
        // here, and keeps its own on the disks.
        let here = self.zname(&name);
        if here != name {
            a.extend(["-t".into(), here.clone()]);
        }
        self.truenas_pool_name(&name, &here);
        for (k, v) in p
            .get("local_properties")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            if POOL_PROPS_SKIP.contains(&k.as_str()) {
                continue;
            }
            if let Some(v) = v
                .as_str()
                .map(str::to_string)
                .or_else(|| v.as_u64().map(|n| n.to_string()))
            {
                a.push("-o".into());
                a.push(format!("{k}={v}"));
            }
        }
        let mut min_ashift: Option<u64> = None;
        // The vdevs' ashift, from their labels, where the pool's property is
        // 0 (automatic): FreeBSD's installer raises the minimum to 12, and a
        // pool made here would take the disk's 512-byte sectors (9).
        let has_ashift = p
            .get("local_properties")
            .and_then(|l| l.get("ashift"))
            .is_some();
        if !has_ashift
            && matches!(
                p.at(&["properties", "ashift"]).and_then(Value::as_str),
                Some("0") | None
            )
        {
            let label_ashift = self
                .pool_labels(p)
                .and_then(|l| {
                    l.get("top_level_vdevs")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|v| v.get("ashift").and_then(Value::as_u64))
                        .max()
                });
            // As FreeBSD's installer does it: through the minimum the
            // system picks, so that the pool's own property stays 0.
            min_ashift = label_ashift;
        }
        // A legacy pool (version 28, no feature flags) is made at its own
        // version, which takes no feature@ properties; left alone, zpool
        // create would make it 5000, which the source's older ZFS or boot
        // loader may not read.  (POOL_PROPS_SKIP keeps the local-property
        // loop from naming the version again.)
        let legacy = legacy_pool_version(p);
        if let Some(v) = legacy {
            a.push("-o".into());
            a.push(format!("version={v}"));
        }
        for (f, state) in p
            .get("features")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            if legacy.is_none() && matches!(state.as_str(), Some("enabled" | "active")) {
                a.push("-o".into());
                a.push(format!("feature@{f}=enabled"));
            }
        }
        if let Some(ds) = self.dataset(&name) {
            self.new_key(&ds, out);
            for (k, v) in self.ds_props(&ds, true) {
                a.push("-O".into());
                a.push(format!("{k}={v}"));
            }
        }
        a.push("-R".into());
        a.push(self.opts.target.clone());
        a.push(name.clone());
        let mut runs = words.into_iter();
        a.extend(runs.next().unwrap_or_default());
        // A single disk after a mirror or raidz (vdev_words): added after
        // the create, in the source's order, -f as zpool create's (zpool
        // add refuses a mismatched replication level without it).
        let adds: Vec<Vec<String>> = runs
            .map(|r| {
                let mut add = vec!["zpool".to_string(), "add".into(), "-f".into(), here.clone()];
                add.extend(r);
                add
            })
            .collect();
        let why = match legacy {
            Some(v) => format!("ZFS pool {name}, at the source's version {v} (no feature flags)"),
            None => format!("ZFS pool {name}, with the source's feature flags only"),
        };
        let add_why = format!(
            "ZFS pool {name}: a single-disk vdev after a mirror or raidz, as the source's (in zpool create it would join that group)"
        );
        // What the create runs under, set before it and put back after:
        // the vdevs' minimum ashift, and the source's hostid (F6).
        let hostid = self.source_hostid(&name);
        let (mut pre, mut post, mut said) = (Vec::new(), Vec::new(), Vec::new());
        if let Some(n) = min_ashift {
            let p = "/sys/module/zfs/parameters/zfs_vdev_min_auto_ashift";
            match self.fam {
                // FreeBSD: OpenZFS's vfs.zfs.vdev.min_auto_ashift (FreeBSD 13 on);
                // the old vfs.zfs.min_auto_ashift only where it isn't, as its
                // every use prints "WARNING: sysctl vfs.zfs.min_auto_ashift is
                // deprecated" on the kernel's console (FreeBSD 15), which is the
                // serial line bko-rescue draws on (RT14, rt14v).
                Some(crate::other::Family::FreeBsd) => {
                    pre.push(format!("ak=vfs.zfs.vdev.min_auto_ashift; sysctl -n $ak >/dev/null 2>&1 || ak=vfs.zfs.min_auto_ashift; old=$(sysctl -n $ak); sysctl $ak={n} >/dev/null"));
                    post.push("[ -z \"$ak\" ] || sysctl $ak=$old >/dev/null".to_string());
                    said.push(format!("its vdevs' ashift {n}, as the source's"));
                }
                f if f.is_none_or(crate::other::Family::on_linux) => {
                    pre.push(format!("old=$(cat {p}); echo {n} > {p}"));
                    post.push(format!("echo $old > {p}"));
                    said.push(format!("its vdevs' ashift {n}, as the source's"));
                }
                // illumos' ZFS (and NetBSD's) has no least ashift to set: a
                // vdev takes its disk's.  9, the least there is, needs
                // nothing; more is the pool's `ashift` property, which
                // would no longer be 0, as the source's: a note.
                Some(_) if n > 9 => self.notes.push(format!(
                    "ZFS pool {name}: the source's vdevs have ashift {n}, its pool property 0 (automatic); this system's ZFS has no least ashift to set, so each vdev takes its disk's ({n} where its sectors are {} bytes or more, less on a disk with smaller ones)",
                    1u64 << n.min(16)
                )),
                _ => {}
            }
        }
        if let Some(h) = hostid {
            said.push(hostid_words(h));
        }
        if pre.is_empty() && hostid.is_none() {
            out.push(Cmd {
                argv: a,
                why: Some(why),
                ..Cmd::default()
            });
            for add in adds {
                out.push(Cmd {
                    argv: add,
                    why: Some(add_why.clone()),
                    ..Cmd::default()
                });
            }
        } else {
            // The single-disk vdevs' `zpool add`s in the same script, after
            // the create: under the same least ashift and hostid.
            let mut create = std::iter::once(&a)
                .chain(&adds)
                .map(|c| c.iter().map(|w| shell_quote(w)).collect::<Vec<_>>().join(" "))
                .collect::<Vec<_>>()
                .join(" && ");
            if !adds.is_empty() {
                said.push(add_why);
                // One command, for `under_hostid`'s `9>&-`.
                if hostid.is_some() {
                    create = format!("{{ {create}; }}");
                }
            }
            let script = match hostid {
                Some(h) => under_hostid(h, &pre, &create, &post),
                None => format!("{}; {create}; s=$?; {}; exit $s", pre.join("; "), post.join("; ")),
            };
            let mut c = Cmd::new(&["sh", "-c", &script]).why(format!("{why}; {}", said.join("; ")));
            if hostid.is_some() {
                c = c.warns().may_lack(HOSTID_MAY_LACK);
            }
            out.push(c);
        }
        let guid = self
            .pool_labels(p)
            .and_then(|l| guid_text(l.get("pool_guid")));
        match &guid {
            // illumos' zpool reguid has no -g.
            Some(_) if self.fam == Some(crate::other::Family::Illumos) => self.notes.push(format!(
                "ZFS pool {name}: illumos can't set a pool's GUID; it gets a new one"
            )),
            Some(g) => out.push(
                Cmd::new(&["zpool", "reguid", "-g", g, &here])
                    .why("the source pool's GUID (vdev GUIDs can't be kept)"),
            ),
            None => self.notes.push(format!(
                "ZFS pool {name}: no pool GUID in the dump, so it gets a new one"
            )),
        }
        // zpool create mounts the pool's own dataset (FreeBSD's zroot, at
        // /zroot) at once; mount mounts it again in its place, after /.
        let qhere = shell_quote(&here);
        out.push(
            Cmd::new(&[
                "sh",
                "-c",
                &format!(
                    "[ \"$(zfs get -H -o value mounted {qhere})\" != yes ] || zfs unmount {qhere}"
                ),
            ])
            .why("mount mounts every dataset in order"),
        );
        // The leaves' devices here and the pool's encryption roots' keys:
        // for its import again (`pool_rescan`) and open's (load/open.rs).
        let leaf_devs: Vec<(String, String)> = leaves
            .iter()
            .map(|l| (l.clone(), self.names.node(l)))
            .collect();
        let keys: Vec<(String, String)> = self
            .layout
            .arr(&["storage", "zfs", "tools", "datasets"])
            .iter()
            .filter_map(|ds| {
                let n = s(ds, "name")?;
                let in_pool = n == name || n.starts_with(&format!("{name}/"));
                let root = s(ds, "encryptionroot").as_deref() == Some(n.as_str());
                if !in_pool || !root {
                    return None;
                }
                let key = match self.opts.key_file(&n) {
                    Some(f) => f.to_string(),
                    None => format!("{RUN_DIR}/keys/{}", n.replace('/', "_")),
                };
                Some((self.zname(&n), key))
            })
            .collect();
        if self.fam.is_none_or(crate::other::Family::on_linux)
            && records_dev_strs(self.pool_labels(p).as_ref(), p)
        {
            self.pool_rescan(&name, &here, guid.as_deref(), &leaf_devs, &keys, out);
        }
        // (On Linux, udev and its workers' mount namespaces can keep the
        // pool busy for a moment after the last unmount.)
        let export = ["zpool", "export", here.as_str()];
        self.closers.push(
            if self.fam.map_or(true, super::super::other::Family::on_linux) {
                settled_unless_gone(
                    &["zpool", "list", "-H", "-o", "name", &here],
                    &format!("{here}: not imported, nothing to export"),
                    &export,
                )
            } else {
                Cmd::new(&export)
            },
        );
        // Under another name here, the pool's own dataset would mount at
        // /<that name>: at the source's default place while load works,
        // inherited again before the export (closers run last first).
        let mut set_mp = false;
        if here != name
            && p.get("local_properties")
                .and_then(|l| l.get("mountpoint"))
                .is_none()
        {
            let local_mp = self.dataset(&name).and_then(|d| {
                d.at(&["properties", "mountpoint", "source"])
                    .and_then(Value::as_str)
                    .map(str::to_string)
            });
            if local_mp.as_deref() != Some("local") {
                set_mp = true;
                out.push(
                    Cmd::new(&["zfs", "set", &format!("mountpoint=/{name}"), &here])
                        .why(format!("{here} mounts where {name} does")),
                );
                // Not imported (close run again, or after a stop before
                // the export): nothing to set back.
                let q = shell_quote(&here);
                self.closers.push(Cmd::new(&[
                    "sh",
                    "-c",
                    &format!(
                        "zpool list -H -o name {q} >/dev/null 2>&1 || exit 0; zfs inherit mountpoint {q}"
                    ),
                ]));
            }
        }
        self.pools.push(here.clone());
        // Its zvols, now: what sits on them (LUKS: Ubuntu's keystore) is
        // made next in this stage.  Their parents first.
        for (_, zv) in zvols_of(self.layout, &name) {
            let mut chain: Vec<String> = Vec::new();
            let mut p = zv.as_str();
            while let Some((parent, _)) = p.rsplit_once('/') {
                chain.push(parent.to_string());
                p = parent;
            }
            for d in chain.into_iter().rev().chain([zv.clone()]) {
                if let Some(ds) = self
                    .dataset(&d)
                    .filter(|_| d != name && !self.datasets.contains(&self.zname(&d)))
                {
                    self.make_dataset(&ds, out);
                }
            }
        }
        // open: the pool imported, its keys loaded (load/open.rs).
        let zvols: Vec<String> = zvols_of(self.layout, &name)
            .into_iter()
            .map(|(_, ds)| self.zname(&ds))
            .collect();
        self.open_pool(&name, &here, guid.as_deref(), &leaf_devs, &keys, set_mp, &zvols);
    }

    /// Pool NAME (HERE on this system, with the source's GUID where it has
    /// it), just made, exported and imported again by a scan of its own
    /// devices LEAVES (`pool_import`, as open's; under the source's hostid,
    /// F6), nothing mounted, and its own dataset's key loaded again where
    /// it is an encryption root (KEYS; the encryption roots below it aren't
    /// made yet): on Linux, a pool made here has no `devid` or `phys_path` in
    /// its vdevs' config (zpool create ran before udev had seen the new
    /// device, and its by-uuid link names the pool's GUID, which reguid has
    /// only now set), and the zpool.cache the boot stage writes from it
    /// would have none either, so the restored system's first import, from
    /// that cache, would never record them.  A scan's import does
    /// (libzutil's `update_vdev_config_dev_strs`), and so its labels and
    /// the cache carry them, as the source's did.  Only for a pool whose
    /// source records them (`records_dev_strs`; docs/design/zfs-vdev-devid.md).
    /// Only the export fails the first step: udev's trigger and settle
    /// after it are warnings, so an exported pool always reaches the import.
    fn pool_rescan(
        &mut self,
        name: &str,
        here: &str,
        guid: Option<&str>,
        leaves: &[(String, String)],
        keys: &[(String, String)],
        out: &mut Vec<Cmd>,
    ) {
        let devs = leaves
            .iter()
            .map(|(_, d)| shell_quote(d))
            .collect::<Vec<_>>()
            .join(" ");
        out.push(
            Cmd::new(&[
                "sh",
                "-c",
                &format!(
                    "{}; udevadm trigger --action=change {devs} || echo \"warning: udevadm trigger failed, so the pool's vdevs may get no devid or phys_path\" >&2; udevadm settle || echo \"warning: udevadm settle failed, so the pool's vdevs may get no devid or phys_path\" >&2",
                    settled_loop(&["zpool", "export", here])
                ),
            ])
            .why(format!(
                "ZFS pool {name}: exported, and its devices shown to udev again (their ids, the pool's GUID in its by-uuid link), for its import again"
            ))
            .warns()
            .may_lack(&["udevadm"]),
        );
        let (c, hostid) = self.pool_import(name, here, guid, leaves);
        out.push(c.why(format!(
            "ZFS pool {name}: imported again by a scan of its own devices, nothing mounted, so that its vdevs' labels and the restored zpool.cache record their devid and phys_path, as the source's do{}",
            hostid.map_or_else(String::new, |h| format!(", {}", hostid_words(h)))
        )));
        for (ds, key) in keys.iter().filter(|(ds, _)| ds == here) {
            out.push(super::open::zfs_load_key(ds, key));
        }
    }

    /// An encryption root whose key is a file (keyformat raw or hex) that
    /// --key-file doesn't give: a new random key, which the restored
    /// system finds where the source kept it (see `keystores()`).
    fn new_key(&mut self, ds: &Value, out: &mut Vec<Cmd>) {
        let name = s(ds, "name").unwrap_or_default();
        let fmt = s(ds, "keyformat").unwrap_or_default();
        if s(ds, "encryptionroot").as_deref() != Some(name.as_str())
            || self.opts.key_file(&name).is_some()
            || !matches!(fmt.as_str(), "raw" | "hex")
        {
            return;
        }
        let key_name = name.replace('/', "_");
        if key_name.is_empty() || matches!(key_name.as_str(), "." | "..") || key_name.contains('\0')
        {
            self.problems.push(format!(
                "ZFS encryption root {name:?}: invalid dataset name"
            ));
            return;
        }
        let key = format!("{RUN_DIR}/keys/{key_name}");
        let qkey = shell_quote(&key);
        out.push(Cmd::new(&[
            "mkdir",
            "-p",
            "-m",
            "700",
            &format!("{RUN_DIR}/keys"),
        ]));
        let make_key = if fmt == "raw" {
            format!("head -c 32 /dev/urandom > {qkey}")
        } else {
            format!("od -An -tx1 -N32 /dev/urandom | tr -d ' \\n' > {qkey}")
        };
        out.push(Cmd::new(&["sh", "-c", &format!("umask 077; {make_key}")]).why(format!("ZFS encryption root {name}: a new {fmt} key (the data is all rewritten by the restore)")));
    }

    fn dataset(&self, name: &str) -> Option<Value> {
        self.layout
            .v
            .at(&["storage", "zfs", "tools", "datasets"])
            .and_then(Value::as_array)?
            .iter()
            .find(|d| s(d, "name").as_deref() == Some(name))
            .cloned()
    }

    /// What dataset NAME, made with no word of the create-time property K
    /// (normalization, utf8only, casesensitivity), takes from its parent as
    /// load makes it: the nearest ancestor's own value in the dump, which
    /// `ds_props` gives each it makes.  None for a pool's own dataset, or
    /// when no ancestor has the field.
    fn zpl_inherited(&self, name: &str, k: &str) -> Option<String> {
        let mut p = name;
        while let Some((parent, _)) = p.rsplit_once('/') {
            if let Some(v) = self
                .dataset(parent)
                .and_then(|d| s(&d, k))
                .filter(|v| v != "-")
            {
                return Some(v);
            }
            p = parent;
        }
        None
    }

    /// A dataset's own properties for `zfs create -o` / `zpool create -O`.
    /// Encryption keys come from --key-file or a temporary key file.
    fn ds_props(&mut self, ds: &Value, _root: bool) -> Vec<(String, String)> {
        let name = s(ds, "name").unwrap_or_default();
        let mut out = vec![];
        let is_enc_root = s(ds, "encryptionroot").as_deref() == Some(name.as_str());
        for (k, v) in ds
            .get("properties")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            if DS_PROPS_SKIP.contains(&k.as_str()) {
                continue;
            }
            let val = v
                .get("value")
                .and_then(|x| {
                    x.as_str()
                        .map(str::to_string)
                        .or_else(|| x.as_u64().map(|n| n.to_string()))
                })
                .unwrap_or_default();
            if k == "keylocation" {
                continue;
            }
            if matches!(k.as_str(), "encryption" | "keyformat" | "pbkdf2iters") && !is_enc_root {
                continue;
            }
            // A read-only dataset can't be restored into: made writable,
            // and read-only again at the end of the boot stage.
            if k == "readonly" && val == "on" {
                let here = self.zname(&name);
                if !self.readonly_later.contains(&here) {
                    self.readonly_later.push(here);
                }
                continue;
            }
            out.push((k.clone(), val));
        }
        // Properties set only when a dataset is made, which `zfs get -s
        // local` doesn't list: Debian's and Ubuntu's root pools have
        // normalization=formD and utf8only=on.
        if s(ds, "type").as_deref() == Some("volume") {
            if let Some(b) =
                num(ds, "volblocksize").filter(|_| !out.iter().any(|(k, _)| k == "volblocksize"))
            {
                out.push(("volblocksize".into(), b.to_string()));
            }
        } else {
            for (k, default) in [
                ("normalization", "none"),
                ("utf8only", "off"),
                ("casesensitivity", "sensitive"),
            ] {
                // A new dataset takes these from its parent, not from the
                // default (audit zfs-7): `normalization=none utf8only=off`
                // under Ubuntu's formD rpool, for names that aren't UTF-8.
                // So also said where the parent's, as made, differ.
                let from_parent = self.zpl_inherited(&name, k);
                if let Some(v) = s(ds, k).filter(|v| {
                    v != "-" && (v != default || from_parent.as_ref().is_some_and(|p| p != v))
                }) {
                    if !out.iter().any(|(x, _)| x == k) {
                        out.push((k.into(), v));
                    }
                }
            }
        }
        // Not encrypted under an encrypted parent (Ubuntu's keystore zvol,
        // which holds the parent's key): says so, or it would inherit.
        let enc = s(ds, "encryption").unwrap_or_default();
        if enc == "off" && !out.iter().any(|(k, _)| k == "encryption") {
            let mut p = name.as_str();
            while let Some((parent, _)) = p.rsplit_once('/') {
                if self
                    .dataset(parent)
                    .and_then(|d| s(&d, "encryption"))
                    .is_some_and(|e| e != "off")
                {
                    out.push(("encryption".into(), "off".into()));
                    break;
                }
                p = parent;
            }
        }
        if is_enc_root {
            // Set at creation, so `zfs get -s local` doesn't list them; the
            // dump has them as the dataset's own fields.
            for k in ["encryption", "keyformat"] {
                if let Some(v) = s(ds, k)
                    .filter(|v| !out.iter().any(|(x, _)| x == k) && v != "none" && v != "off")
                {
                    out.push((k.into(), v));
                }
            }
            let fmt = s(ds, "keyformat").unwrap_or_default();
            let key = match self.opts.key_file(&name) {
                Some(f) => f.to_string(),
                None => {
                    if !matches!(fmt.as_str(), "raw" | "hex") {
                        // A passphrase kept in a file inside the encrypted
                        // datasets (ZFSBootMenu's /etc/zfs/zroot.key) can't
                        // be read before they exist.
                        let kept = self.key_file_in_tree(ds).map(|p| format!(" (the source keeps its passphrase in {p}, inside the encrypted datasets: give that passphrase)")).unwrap_or_default();
                        self.coded(Problem::new(ProblemCode::KeyNeeded, format!("ZFS encryption root {name}: give its new key with --key-file {name}=FILE{kept}")).with("name", &name).with("group", &name).with("kind", "zfs"));
                    }
                    format!("{RUN_DIR}/keys/{}", name.replace('/', "_"))
                }
            };
            out.push(("keylocation".into(), format!("file://{key}")));
        }
        out
    }
}

// ---- format -------------------------------------------------------------

/// e2fsprogs feature names mke2fs can set; anything else in a superblock
/// (`needs_recovery`, `orphan_present`, ...) is state, not a choice.
/// `uninit_bg` (`gdt_csum`; e2fsprogs 1.42's default, RHEL 7 and Ubuntu
/// 16.04) is one, though not beside `metadata_csum`, which supersedes it
/// (`ext_superseded`).
pub(crate) const EXT_SETTABLE: [&str; 31] = [
    "has_journal",
    "ext_attr",
    "resize_inode",
    "dir_index",
    "sparse_super2",
    "fast_commit",
    "stable_inodes",
    "orphan_file",
    "filetype",
    "meta_bg",
    "extent",
    "64bit",
    "mmp",
    "flex_bg",
    "ea_inode",
    "metadata_csum_seed",
    "large_dir",
    "inline_data",
    "encrypt",
    "casefold",
    "sparse_super",
    "large_file",
    "huge_file",
    "dir_nlink",
    "extra_isize",
    "quota",
    "bigalloc",
    "metadata_csum",
    "project",
    "verity",
    "uninit_bg",
];

/// The -E resize=BLOCKS that has mke2fs reserve exactly the content's
/// reserved GDT blocks, worked out as mke2fs works them out from it
/// (e2fsprogs misc/mke2fs.c `parse_extended_opts)`: ceil(ceil(BLOCKS / bpg) /
/// per block) descriptor blocks, less the ceil(ceil(blocks / bpg) / per
/// block) the filesystem itself has, both counting groups from block 0, not
/// from the first data block (1 with 1 KiB blocks).  None without
/// `resize_inode`, for 0 reserved (mke2fs takes a resize= that reserves
/// none as no request, and refuses one that isn't past the size), and for
/// figures whose BLOCKS would be past 2^64 (a crafted dump's).
pub(crate) fn resize_for(c: &Value) -> Option<u64> {
    let has = |f: &str| {
        c.get("features")
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().any(|x| x.as_str() == Some(f)))
    };
    if !has("resize_inode") {
        return None;
    }
    let (r, bs, n, bpg) = (
        num(c, "reserved_gdt_blocks")?,
        num(c, "block_size")?,
        num(c, "blocks")?,
        num(c, "blocks_per_group")?,
    );
    // mke2fs works it out from its -g, which with bigalloc counts clusters.
    let bpg = bpg / ext_cluster_ratio(c);
    let desc = num(c, "descriptor_size").filter(|&d| d >= 32).unwrap_or(32);
    let gdpb = bs / desc;
    if r == 0 || gdpb == 0 || bpg == 0 {
        return None;
    }
    let d = n.div_ceil(bpg).div_ceil(gdpb);
    d.checked_add(r)?.checked_mul(gdpb)?.checked_mul(bpg)
}

/// Blocks a cluster of the ext content C: its cluster size over its block
/// size with bigalloc (each a power of two, the cluster no smaller), else 1.
/// A bigalloc dump without both is refused by the plan (`ext_bigalloc_problem`).
pub(crate) fn ext_cluster_ratio(c: &Value) -> u64 {
    let bigalloc = c
        .get("features")
        .and_then(Value::as_array)
        .is_some_and(|a| a.iter().any(|x| x.as_str() == Some("bigalloc")));
    match (num(c, "cluster_size"), num(c, "block_size")) {
        (Some(cs), Some(bs)) if bigalloc && bs > 0 && cs >= bs && cs % bs == 0 => cs / bs,
        _ => 1,
    }
}

/// Why load can't make the bigalloc ext content C again: mke2fs needs its
/// cluster size (-C), and -g in clusters, which the dump gives only as its
/// cluster and block sizes.  None for one it can make, and for no bigalloc.
pub(crate) fn ext_bigalloc_problem(c: &Value) -> Option<String> {
    let bigalloc = c
        .get("features")
        .and_then(Value::as_array)
        .is_some_and(|a| a.iter().any(|x| x.as_str() == Some("bigalloc")));
    if !bigalloc {
        return None;
    }
    match (num(c, "cluster_size"), num(c, "block_size")) {
        (Some(cs), Some(bs)) if bs > 0 && cs >= bs && cs % bs == 0 => {
            let ratio = cs / bs;
            match num(c, "blocks_per_group") {
                Some(g) if g % ratio != 0 => Some(format!(
                    "its bigalloc ext's {g} blocks a group aren't a whole number of its {cs}-byte clusters"
                )),
                _ => None,
            }
        }
        (cs, bs) => Some(format!(
            "its ext has bigalloc, but the dump gives its cluster size as {} and its block size as {}: mke2fs needs both (-C, and -g in clusters)",
            cs.map_or_else(|| "nothing".to_string(), |x| x.to_string()),
            bs.map_or_else(|| "nothing".to_string(), |x| x.to_string())
        )),
    }
}

/// Why load can't make the ext content C again, and what the user can do:
/// mke2fs doesn't make one of its size with its features (`fit::ext_made`),
/// where resize2fs, which goes further, grew it, or with its inodes
/// (`fit::ext_least`), where --fit made a bigalloc smaller.  None for one it
/// makes.
fn ext_size_problem(c: &Value) -> Option<String> {
    use super::fit::{ext_least, ext_made, ext_shrunk};
    let (bs, blocks) = (num(c, "block_size")?, num(c, "blocks")?);
    let least = ext_least(c);
    if blocks < least {
        let mib = least.saturating_mul(bs).div_ceil(1 << 20);
        let least = match mib.div_ceil(1 << 10) {
            gib if gib >= 10 => format!("{gib} GiB"),
            _ => format!("{mib} MiB"),
        };
        return Some(format!(
            "its {} of {} is too small for its {} inodes (a bigalloc keeps them all), so bko-holt load can't make it again: restore to a disk that leaves it {least} or more",
            s(c, "type").unwrap_or_default(),
            crate::report::human(blocks.saturating_mul(bs)),
            num(c, "inodes").unwrap_or_default()
        ));
    }
    let (_, why) = ext_made(c, blocks);
    if why.is_empty() {
        return None;
    }
    let feats: Vec<&str> = c
        .get("features")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|f| *f != "resize_inode")
        .collect();
    let mut without = c.clone();
    without.put("features", feats);
    let turn = "turn resize_inode off (tune2fs -O ^resize_inode, then e2fsck -f)";
    let mib = |c: &Value| ext_shrunk(c, blocks).saturating_mul(bs) >> 20;
    let shrink = |mib: u64| {
        let most = match mib >> 10 {
            gib if gib >= 100 => format!("{gib} GiB"),
            _ => format!("{mib} MiB"),
        };
        format!("shrink it to {most} or less (resize2fs)")
    };
    let fix = if ext_made(&without, blocks).1.is_empty() {
        turn.to_string()
    } else {
        match mib(c) {
            // Block groups too small for the reserved blocks, at any size.
            0 => format!("{turn}, and {}", shrink(mib(&without))),
            most => shrink(most),
        }
    };
    let ty = s(c, "type").unwrap_or_default();
    let or = if super::reformat::TYPES.contains(&ty.as_str()) {
        "; or restore it as another type (--reformat MOUNT=xfs)"
    } else {
        ""
    };
    Some(format!(
        "its {ty} of {} is more than mke2fs makes with its features ({why}), though resize2fs can grow one to that, so bko-holt load can't make it again: on the source, unmounted, {fix}, then dump and back up again{or}",
        crate::report::human(blocks.saturating_mul(bs))
    ))
}

/// Whether the ext feature F is one the content C's other features
/// supersede: `uninit_bg` beside `metadata_csum`.  mke2fs and tune2fs clear
/// it then, and e2fsck takes the pair for damage and clears it too
/// (e2fsprogs `PR_0_META_AND_GDT_CSUM_SET`), so no e2fsprogs makes it again:
/// the group descriptors' checksums are `metadata_csum`'s either way.
pub(crate) fn ext_superseded(c: &Value, f: &str) -> bool {
    f == "uninit_bg"
        && c.get("features")
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().any(|x| x.as_str() == Some("metadata_csum")))
}

/// The errors behaviour (`tune2fs -e`, the superblock's `s_errors`) of the
/// ext content C, as mke2fs's -e takes it: one the probe named.
fn ext_errors(c: &Value) -> Option<String> {
    s(c, "errors_behavior").filter(|e| matches!(e.as_str(), "continue" | "remount-ro" | "panic"))
}

pub fn mke2fs(dev: &str, c: &Value) -> Vec<String> {
    let ty = s(c, "type").unwrap_or("ext4".into());
    let feats: Vec<String> = c
        .get("features")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|f| f.as_str())
        .filter(|f| EXT_SETTABLE.contains(f) && !ext_superseded(c, f))
        .map(str::to_string)
        .collect();
    let mut a = vec![
        "mke2fs".to_string(),
        "-F".into(),
        "-q".into(),
        "-t".into(),
        ty,
        "-O".into(),
        format!("none,{}", feats.join(",")),
    ];
    if let Some(u) = s(c, "uuid") {
        a.extend(["-U".into(), u]);
    }
    if let Some(l) = s(c, "label") {
        a.extend(["-L".into(), l]);
    }
    if let Some(b) = num(c, "block_size") {
        a.extend(["-b".into(), b.to_string()]);
    }
    if let Some(i) = num(c, "inode_size") {
        a.extend(["-I".into(), i.to_string()]);
    }
    if let Some(n) = num(c, "inodes") {
        a.extend(["-N".into(), n.to_string()]);
    }
    // bigalloc: the cluster size, and -g in clusters a group, not blocks
    // (layload.md, "Feature sets"); mke2fs refuses the blocks' count.
    let ratio = ext_cluster_ratio(c);
    if feats.iter().any(|f| f == "bigalloc") {
        if let Some(cs) = num(c, "cluster_size") {
            a.extend(["-C".into(), cs.to_string()]);
        }
    }
    if let Some(g) = num(c, "blocks_per_group") {
        a.extend(["-g".into(), (g / ratio).to_string()]);
    }
    if let Some(g) = num(c, "flex_bg_size") {
        a.extend(["-G".into(), g.to_string()]);
    }
    // The errors behaviour the source's superblock holds (tune2fs -e; not
    // fstab's errors=, which the restored fstab keeps).  continue is
    // mke2fs's own (ext2fs_initialize's EXT2_ERRORS_DEFAULT), so it goes
    // unsaid; the read-back holds every one to the source's.
    if let Some(e) = ext_errors(c).filter(|e| e != "continue") {
        a.extend(["-e".into(), e]);
    }
    let mut ext = vec![];
    if let Some(h) = s(c, "hash_seed") {
        ext.push(format!("hash_seed={h}"));
    }
    if let Some(x) = num(c, "raid_stride") {
        ext.push(format!("stride={x}"));
    }
    if let Some(x) = num(c, "raid_stripe_width") {
        ext.push(format!("stripe_width={x}"));
    }
    if let Some(x) = num(c, "descriptor_size").filter(|&d| d > 32) {
        ext.push(format!("desc_size={x}"));
    }
    // The reserved GDT blocks (for online growing) as the source's: a
    // filesystem grown since it was made has fewer than mke2fs gives a new
    // one of its size.  mke2fs reserves enough for -E resize=BLOCKS.
    if let Some(r) = resize_for(c) {
        ext.push(format!("resize={r}"));
    }
    if !ext.is_empty() {
        a.extend(["-E".into(), ext.join(",")]);
    }
    if let (Some(b), Some(n)) = (num(c, "block_size"), num(c, "blocks")) {
        a.push(dev.to_string());
        // In u128: a crafted dump's blocks times block size can't wrap.
        a.push(format!("{}k", u128::from(b) * u128::from(n) / 1024));
    } else {
        a.push(dev.to_string());
    }
    a
}

/// mkfs.xfs's minimums for a new filesystem (xfsprogs 5.19 and newer):
/// its size, and its internal log's.
pub const XFS_FS_MIN: u64 = 300 << 20;
pub const XFS_LOG_MIN: u64 = 64 << 20;
/// What a mkfs.xfs under those runs behind: fstests' variables, which
/// mkfs.xfs reads as "a test filesystem" and so allows both, and one
/// allocation group too.
pub const XFS_TEST_ENV: [&str; 4] = ["env", "TEST_DIR=1", "TEST_DEV=1", "QA_CHECK_FS=xfs"];

/// The words before mkfs.xfs for the XFS C (with its log on LOGDEV, or
/// internal): fstests' variables (`XFS_TEST_ENV`) when it is smaller than
/// mkfs.xfs makes (300 MiB, without a last group that mkfs.xfs leaves out
/// before it looks: `xfs_made`), has an internal log under 64 MiB, or is one
/// allocation group (`xfs_one_group`), which mkfs.xfs refuses ("Filesystem
/// must be larger than 300MB.", "Log size must be at least 64MB.",
/// "Filesystem must have at least 2 superblocks for redundancy!", whatever
/// its log; 6.13.0) since xfsprogs 5.19: such a
/// one is made as xfsprogs' own tests and Tiny Hat's persist make theirs
/// (docs/design/tinyhat.md, "What TH1 found"), with fstests' variables set,
/// which lift those three refusals and nothing else.  Only then: every
/// other XFS's command is as before.
fn xfs_test_env(c: &Value, logdev: Option<&str>) -> Vec<String> {
    let bytes = |k: &str| num(c, k).zip(num(c, "block_size")).map(|(n, b)| n * b);
    let small_log = logdev.is_none() && bytes("log_blocks").is_some_and(|l| l < XFS_LOG_MIN);
    let made = xfs_made(c).zip(num(c, "block_size")).map(|(m, b)| m.blocks * b);
    if small_log || made.or(bytes("blocks")).is_some_and(|d| d < XFS_FS_MIN) || xfs_one_group(c) {
        XFS_TEST_ENV.iter().map(|x| (*x).to_string()).collect()
    } else {
        vec![]
    }
}

/// Whether the XFS content C has ASCII case-insensitive names (its
/// version_flags' asciici).
pub(crate) fn xfs_ascii_ci(c: &Value) -> bool {
    c.get("version_flags")
        .and_then(Value::as_array)
        .is_some_and(|a| a.iter().any(|x| x.as_str() == Some("asciici")))
}

/// Whether `mkfs_xfs` gives mkfs.xfs one allocation group for the XFS C: a
/// data size no bigger than its group, or agcount=1.
fn xfs_one_group(c: &Value) -> bool {
    match (num(c, "blocks"), num(c, "ag_blocks"), num(c, "block_size")) {
        (Some(n), Some(ag), Some(_)) if n > 0 && ag > 0 => n <= ag,
        _ => num(c, "ag_count") == Some(1),
    }
}

/// xfsprogs' `XFS_AG_MAX_BYTES`, 1 TiB: the most an allocation group may
/// be.  The kernel's superblock check refuses a bigger one
/// (`xfs_validate_sb_common`, "SB sanity check failed"), and mkfs.xfs makes
/// none even that big: its largest agsize is (2^40 - 1) >> the block
/// size's log ("agsize (268435456 blocks) too big, maximum is 268435455
/// blocks" at 4 KiB; 6.13.0 and 6.18.0).
pub(crate) const XFS_AG_MAX_BYTES: u64 = 1 << 40;

/// The XFS C's one allocation group where the dump gives it as bigger than
/// the whole filesystem (`ag_count` 1, `ag_blocks` past `blocks`): that
/// group's blocks, the filesystem's, and the block size.  The kernel's
/// superblock check takes it (`xfs_validate_sb_common`: the last group may be
/// short, and the only one is the last), but no tool makes it: mkfs.xfs
/// refuses a group bigger than its filesystem ("agsize too big"), and
/// Linux's growfs won't shrink an XFS to fewer than two groups.  A
/// superblock whose dblocks was written smaller by hand (`xfs_db -x`, `sb
/// 0`, `write dblocks`) has it.  `mkfs_xfs` makes that group the
/// filesystem's size, which mkfs.xfs takes: the one way the restored XFS
/// differs from the source; the format stage says so in a note.  More
/// groups than one, or none named, and it's refused (sizes.rs
/// `xfs_counts`), as is one group that can't be made that size.  So is a
/// group past 1 TiB (`XFS_AG_MAX_BYTES`): that is a damaged superblock,
/// which no kernel mounts, not a shrunk XFS.  A group within it leaves the
/// filesystem, smaller still, an agsize mkfs.xfs takes.
pub(crate) fn xfs_group_past_fs(c: &Value) -> Option<(u64, u64, u64)> {
    let (n, ag, b) = (num(c, "blocks")?, num(c, "ag_blocks")?, num(c, "block_size")?);
    let whole = u128::from(ag) * u128::from(b) <= u128::from(XFS_AG_MAX_BYTES);
    (num(c, "ag_count") == Some(1) && n > 0 && ag > n && whole).then_some((ag, n, b))
}

/// The data section mkfs.xfs makes for an XFS from `mkfs_xfs`'s size= and
/// agsize= (`xfs_made`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct XfsMade {
    /// Its allocation groups: all of `ag` blocks but the last, which may
    /// be short.
    pub groups: u64,
    /// Its blocks: the dump's, less a last group mkfs.xfs leaves out.
    pub blocks: u64,
    /// Its group size, the superblock's agblocks.
    pub ag: u64,
}

/// What mkfs.xfs makes of the XFS C from `mkfs_xfs`'s size= and agsize=,
/// where the dump gives its blocks, group size and block size.  One group
/// bigger than the filesystem is made its size (`xfs_group_past_fs`).  A
/// last group under 16 MiB (fit.rs `XFS_AG_MIN_BYTES`) mkfs.xfs leaves out,
/// with its blocks (`xfs_mkfs.c`, `align_ag_geometry`: "If the last AG is too
/// small, reduce the filesystem size and drop the blocks"): 2058 MiB in
/// 1 GiB groups is two groups, 2048 MiB, and 1034 MiB in 1 GiB groups one,
/// 1024 MiB (6.13.0 and 6.18.0).  `xfs_growfs` leaves such a group (it keeps
/// a last one of 64 blocks or more), so an XFS grown or shrunk in place may
/// end in one; the format stage says it is left out, or refuses the XFS
/// (`xfs_one_group_left`).  None where the dump doesn't give those, or
/// gives a group bigger than the filesystem that isn't made its size, which
/// mkfs.xfs refuses and sizes.rs too.
pub(crate) fn xfs_made(c: &Value) -> Option<XfsMade> {
    let (n, b) = (num(c, "blocks")?, num(c, "block_size")?);
    let ag = if xfs_group_past_fs(c).is_some() { n } else { num(c, "ag_blocks")? };
    if n == 0 || ag == 0 || b == 0 || ag > n {
        return None;
    }
    let rem = n % ag;
    let left_out = rem != 0 && rem < super::fit::XFS_AG_MIN_BYTES / b;
    Some(XfsMade {
        groups: n.div_ceil(ag) - u64::from(left_out),
        blocks: if left_out { n - rem } else { n },
        ag,
    })
}

/// The XFS C as mkfs.xfs makes it (`xfs_made`), where that is the one
/// group left of a whole one and a last one it leaves out, and `mkfs_xfs`
/// sets no fstests' variables for its size or its internal log (with its
/// log on LOGDEV, or internal; `xfs_test_env`): mkfs.xfs then refuses the
/// one group ("Filesystem must have at least 2 superblocks for
/// redundancy!"; 6.13.0 and 6.18.0) once the disk is wiped, and the format
/// stage refuses the XFS before (`unsupported`, `xfs_short_last_group`),
/// as the dump warns (report.rs `warn_unbuildable`).  Making it one group
/// behind the variables, or the source's two (mkfs.xfs of the whole group,
/// then `xfs_growfs` to the source's size), would change what a restore
/// writes; neither is done.  With the variables set for its size or log,
/// mkfs.xfs makes the one group: the format stage says so in a note.
/// --fit-largest makes its own (fit.rs).
pub(crate) fn xfs_one_group_left(c: &Value, logdev: Option<&str>) -> Option<XfsMade> {
    let m = xfs_made(c)?;
    (m.groups == 1 && m.blocks < num(c, "blocks")? && xfs_test_env(c, logdev).is_empty()).then_some(m)
}

/// Where mkfs.xfs puts an XFS's internal log, and how big it may be there
/// (`xfs_log_room`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct XfsLogRoom {
    /// The data section the log is in (`xfs_made`).
    pub made: XfsMade,
    /// The group mkfs.xfs puts it in: agcount/2.
    pub group: u64,
    /// That group's blocks.
    pub group_blocks: u64,
    /// The most blocks the log may be: one more, and mkfs.xfs refuses it
    /// ("internal log size N too large, must be less than ROOM").
    pub room: u64,
    /// The most there are in the group past its headers: one more, and
    /// mkfs.xfs fails as it writes the group, after the wipe ("Metadata
    /// corruption detected ... `xfs_agf`").  Less than `room` only in the
    /// short last group of two.
    pub fits: u64,
}

/// Where mkfs.xfs puts the internal log of the XFS C as `mkfs_xfs` makes it
/// (`xfs_made`), and the most it may be there: group agcount/2
/// (`xfs_mkfs.c`, `calculate_log_size`), whose blocks, less
///
/// - its headers and reserves (`libxfs_alloc_ag_max_usable`: four sectors,
///   the four blocks of the free list's reserve, three btree roots, and a
///   root more for each of finobt, rmapbt and reflink) and a block more;
/// - in group 0 (an XFS of one group), room for the root directory's inode
///   chunk too, four times its 64 inodes or twice the stripe unit,
///   whichever is more (`adjust_ag0_internal_logblocks`, xfsprogs 5.19 and
///   newer): a log of 4053 blocks is the most a group of 4096 blocks of
///   4 KiB takes with crc, finobt, reflink and 512-byte inodes, 3573 with
///   a 1 MiB stripe unit;
///
/// and no more than that group holds past its own headers
/// (`libxfs_prealloc_blocks`: three sectors, then a block each for the
/// btree roots: free space by block and by size, inodes, and those of
/// finobt, rmapbt and reflink), which only the short last group of two
/// may make less.  Found exact on mkfs.xfs 6.13.0 and 6.18.0, by dry runs
/// (-N) and real ones: blocks of 1 to 64 KiB, sectors of 512 and 4096
/// bytes, inodes of 256 to 2048, v4 and v5, each of those btrees on and
/// off, one to four groups.  It leaves out that mkfs.xfs makes the log a
/// whole number of log stripe units, and starts it on one.  The sector
/// and inode sizes mkfs.xfs picks itself where the dump doesn't give them
/// are taken as 512 and its default (512 with crc, else 256), so the room
/// is never less than mkfs.xfs's.  None where `xfs_made` is, or mkfs.xfs
/// would round the group to a whole number of stripe units, so that the
/// group isn't the one it makes.
pub(crate) fn xfs_log_room(c: &Value) -> Option<XfsLogRoom> {
    let made = xfs_made(c)?;
    let b = num(c, "block_size")?;
    let f: Vec<&str> = c
        .get("features")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let on = |n: &str| u64::from(f.contains(&n));
    // The data stripe unit `mkfs_xfs` names (-d sunit=), in blocks.
    let su = match (num(c, "stripe_unit"), num(c, "stripe_width")) {
        (Some(su), Some(_)) if su > 0 => su,
        _ => 0,
    };
    if su > 0 && made.ag % su != 0 {
        return None;
    }
    let sector = num(c, "sector_size").filter(|&s| s > 0).unwrap_or(512);
    let inode = num(c, "inode_size")
        .filter(|&i| i > 0)
        .unwrap_or(if on("crc") == 1 { 512 } else { 256 });
    let roots = on("finobt") + on("rmapbt") + on("reflink");
    let group = made.groups / 2;
    // Saturating: a crafted dump's sizes are up to 64 PiB each (layout.rs
    // `impossible_numbers`).
    let root_chunk = if group == 0 {
        (inode.saturating_mul(64) / b).saturating_mul(4).max(su.saturating_mul(2))
    } else {
        0
    };
    let kept = sector
        .saturating_mul(4)
        .div_ceil(b)
        .saturating_add(4 + 3 + roots + 1)
        .saturating_add(root_chunk);
    let group_blocks = if group + 1 == made.groups {
        made.blocks - group * made.ag
    } else {
        made.ag
    };
    let headers = (sector.saturating_mul(3) / b).saturating_add(4 + roots);
    Some(XfsLogRoom {
        made,
        group,
        group_blocks,
        room: made.ag.saturating_sub(kept),
        fits: group_blocks.saturating_sub(headers),
    })
}

pub fn mkfs_xfs(dev: &str, c: &Value, logdev: Option<&str>) -> Vec<String> {
    let f: Vec<&str> = c
        .get("features")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str())
        .collect();
    let on = |n: &str| if f.contains(&n) { "1" } else { "0" };
    let mut m = vec![
        format!("crc={}", on("crc")),
        format!("finobt={}", on("finobt")),
        format!("rmapbt={}", on("rmapbt")),
        format!("reflink={}", on("reflink")),
    ];
    m.push(format!("inobtcount={}", on("inobtcount")));
    m.push(format!("bigtime={}", on("bigtime")));
    if let Some(u) = s(c, "uuid") {
        m.push(format!("uuid={u}"));
    }
    // exchange, parent and metadir are named off too: xfsprogs 6.18's
    // defaults turn exchange and parent on (by the running kernel), and an
    // older distro's kernel or GRUB may not know them.  Every rescuer's
    // mkfs.xfs takes all three, off or on: the Debian 13 one's 6.13.0 and
    // the Linux image's 6.18.0 (both tried, 2026-11-14).  An xfsprogs older
    // than 6.13 would refuse metadir, and one older than 6.10 the other two.
    m.push(format!("metadir={}", on("metadir")));
    let mut i = vec![
        format!("sparse={}", on("sparse")),
        format!("nrext64={}", on("nrext64")),
    ];
    if let Some(sz) = num(c, "inode_size") {
        i.push(format!("size={sz}"));
    }
    i.push(format!("exchange={}", on("exchange")));
    // A V4 XFS (no crc) made before projid32bit was mkfs.xfs's default
    // (xfsprogs 3.2.0; RHEL 6's): mkfs.xfs turns it on unasked, and the
    // read-back would stop the format.  A V5 one always has it (mkfs.xfs
    // refuses projid32bit=0 with crc).
    if !f.contains(&"crc") && !f.contains(&"projid32bit") {
        i.push("projid32bit=0".into());
    }
    // The most of the space inodes may take: mkfs.xfs's default depends on
    // the size, which --fit-largest changes.  It's an inode option (-d
    // maxpct is refused).
    if let Some(p) = num(c, "imax_pct") {
        i.push(format!("maxpct={p}"));
    }
    let mut n = vec![format!("ftype={}", on("ftype"))];
    if let Some(d) = num(c, "dir_block_size") {
        n.push(format!("size={d}"));
    }
    n.push(format!("parent={}", on("parent")));
    // ASCII case-insensitive names (version_flags' asciici, a superblock
    // version bit, not a feature): mkfs.xfs's -n version=ci.  Only then, so
    // every other plan is as before.  A kernel built without
    // CONFIG_XFS_SUPPORT_ASCII_CI can't mount it: kernelfs asks first.
    if xfs_ascii_ci(c) {
        n.push("version=ci".into());
    }
    let mut a = [
        xfs_test_env(c, logdev),
        vec![
            "mkfs.xfs".to_string(),
            "-f".into(),
            "-m".into(),
            m.join(","),
            "-i".into(),
            i.join(","),
            "-n".into(),
            n.join(","),
        ],
    ]
    .concat();
    if let Some(b) = num(c, "block_size") {
        a.extend(["-b".into(), format!("size={b}")]);
    }
    if let Some(sz) = num(c, "sector_size") {
        a.extend(["-s".into(), format!("size={sz}")]);
    }
    let mut d = vec![];
    // The source's data size and AG size where the dump has them: with
    // agcount alone, another mkfs.xfs version picks its own AG size (it
    // rounds to the stripe unit differently) and fills the device, so a
    // filesystem the source's installer made smaller than its LV changes.
    match (num(c, "blocks"), num(c, "ag_blocks"), num(c, "block_size")) {
        (Some(n), Some(ag), Some(b)) if n > 0 && ag > 0 => {
            d.push(format!("size={}", n * b));
            // One group bigger than the filesystem: the filesystem's size.
            let ag = if xfs_group_past_fs(c).is_some() { n } else { ag };
            d.push(format!("agsize={}", ag * b));
        }
        _ => {
            if let Some(ag) = num(c, "ag_count") {
                d.push(format!("agcount={ag}"));
            }
        }
    }
    if let (Some(su), Some(sw)) = (num(c, "stripe_unit"), num(c, "stripe_width")) {
        if su > 0 {
            d.push(format!(
                "sunit={}",
                su * num(c, "block_size").unwrap_or(4096) / 512
            ));
            d.push(format!(
                "swidth={}",
                sw * num(c, "block_size").unwrap_or(4096) / 512
            ));
        }
    }
    if !d.is_empty() {
        a.extend(["-d".into(), d.join(",")]);
    }
    let mut l = vec![format!("lazy-count={}", on("lazysbcount"))];
    match logdev {
        Some(ld) => l.push(format!("logdev={ld}")),
        None => {
            if let (Some(lb), Some(b)) = (num(c, "log_blocks"), num(c, "block_size")) {
                l.push(format!("size={}", lb * b));
            }
        }
    }
    if let Some(v) = num(c, "log_version") {
        l.push(format!("version={v}"));
    }
    if let Some(su) = num(c, "log_stripe_unit").filter(|&s| s > 1) {
        l.push(format!("su={su}"));
    }
    a.extend(["-l".into(), l.join(",")]);
    if let Some(lb) = s(c, "label") {
        a.extend(["-L".into(), lb]);
    }
    a.push(dev.to_string());
    a
}

/// btrfs's superblock names to mkfs.btrfs -O names, for the features
/// mkfs.btrfs can choose.
pub(crate) const BTRFS_FEATURES: [(&str, &str); 9] = [
    ("extended_iref", "extref"),
    ("skinny_metadata", "skinny-metadata"),
    ("no_holes", "no-holes"),
    ("raid56", "raid56"),
    ("raid1c34", "raid1c34"),
    ("zoned", "zoned"),
    ("simple_quota", "squota"),
    ("free_space_tree", "free-space-tree"),
    ("block_group_tree", "block-group-tree"),
];

pub fn mkfs_btrfs(devs: &[String], c: &Value, fs: &Value) -> Vec<String> {
    let mut have: Vec<&str> = c
        .get("features")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str())
        .collect();
    have.extend(
        c.get("compat_ro_features")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str()),
    );
    let feats: Vec<String> = BTRFS_FEATURES
        .iter()
        .map(|(sb, opt)| {
            if have.contains(sb) {
                opt.to_string()
            } else {
                format!("^{opt}")
            }
        })
        .collect();
    let mut a = vec![
        "mkfs.btrfs".to_string(),
        "-f".into(),
        "-O".into(),
        feats.join(","),
    ];
    if let Some(u) = s(c, "uuid") {
        a.extend(["-U".into(), u]);
    }
    if let Some(l) = s(c, "label") {
        a.extend(["-L".into(), l]);
    }
    if let Some(cs) = s(c, "checksum") {
        a.extend(["--csum".into(), cs]);
    }
    if let Some(n) = num(c, "node_size") {
        a.extend(["-n".into(), n.to_string()]);
    }
    if let Some(n) = num(c, "sector_size") {
        a.extend(["-s".into(), n.to_string()]);
    }
    if have.contains(&"mixed_groups") {
        a.push("--mixed".into());
    }
    for (kind, flag) in [("data", "-d"), ("metadata", "-m")] {
        if let Some(p) = fs
            .at(&["allocation_profiles", kind, "0"])
            .and_then(Value::as_str)
        {
            a.extend([flag.into(), p.to_string()]);
        }
    }
    // The device's own UUID (dev_item's), which mkfs.btrfs can set for a
    // single device only.
    if let (1, Some(u)) = (
        devs.len(),
        c.at(&["device", "uuid"]).and_then(Value::as_str),
    ) {
        a.extend(["--device-uuid".into(), u.to_string()]);
    }
    a.extend(devs.iter().cloned());
    a
}

/// GRUB's environment block in btrfs's reserved area (probe/btrfs.rs),
/// written to DEV as the source's: its signature, VARS (as GRUB wrote
/// them) and '#' to the sector's end.  mkfs.btrfs zeroed it, and GRUB,
/// told by grubenv's `env_block=512+1` to read it, prints "invalid
/// environment block" at every boot (openSUSE Leap 16; docs/design/leap16.md).
pub fn grub_env_block(dev: &str, vars: &Value) -> Result<Cmd, String> {
    use crate::probe::btrfs::{GRUB_ENV_BLOCK, GRUB_ENV_SIGNATURE, GRUB_ENV_SIZE};
    let mut b = String::from_utf8_lossy(GRUB_ENV_SIGNATURE).into_owned();
    for (k, v) in vars.as_object().into_iter().flatten() {
        b += &format!("{k}={}\n", v.as_str().unwrap_or_default());
    }
    if b.len() > GRUB_ENV_SIZE {
        return Err(format!(
            "GRUB's environment block on it holds {} bytes, more than its {GRUB_ENV_SIZE}",
            b.len()
        ));
    }
    b += &"#".repeat(GRUB_ENV_SIZE - b.len());
    let seek = GRUB_ENV_BLOCK / GRUB_ENV_SIZE as u64;
    Ok(Cmd::new(&["dd".to_string(), format!("of={dev}"), format!("bs={GRUB_ENV_SIZE}"), format!("seek={seek}"), "count=1".into(), "iflag=fullblock".into(), "conv=notrunc,fsync".into(), "status=none".into()])
        .input(b)
        .why(format!("GRUB's environment block in btrfs's reserved area (grubenv's env_block={seek}+1), as the source's: mkfs.btrfs zeroed it")))
}

/// mkfs.fat with the source's geometry.  It rounds the FAT up to whole
/// clusters and the sectors down to whole tracks by itself, so a FAT the
/// source's mkfs (dosfstools 3.0.28's, PCLinuxOS's) didn't align, its size no
/// multiple of a cluster, takes `-a` (`fat_unaligned`): the same FAT,
/// sectors and clusters, and no rounding to whole tracks.
/// Its `-g` is the source's geometry where the dump has it, on every
/// target (`fat_geometry`): the source's sector count and boot sector.  In
/// an older dump, a FAT whose sector count isn't whole 63-sector tracks
/// takes one, or it comes out short; one that is takes it on an NVMe
/// target, or it fills its partition (F5).
/// A FAT on a whole disk is told its size (`fat_disk_kib`), as the source's
/// FAT's own: the disk here is the source's size (`mkfs_fat_on` for another).
pub fn mkfs_fat(dev: &str, c: &Value) -> Vec<String> {
    // With no disk size, the FAT's own: its size is always one it can have.
    mkfs_fat_on(dev, c, None).unwrap_or_default()
}

/// `mkfs_fat` for the FAT C on DEV, which for a FAT on a whole disk is a
/// disk of DISK bytes (None: the FAT's own size); an error where mkfs.fat
/// can't make a FAT of the source's sector count there (`fat_disk_kib`).
pub fn mkfs_fat_on(dev: &str, c: &Value, disk: Option<u64>) -> Result<Vec<String>, String> {
    let mut a = vec!["mkfs.fat".to_string()];
    // On a whole disk.
    if c.get("mbr").is_some() {
        a.push("-I".into());
    }
    let unaligned = fat_unaligned(c);
    if unaligned {
        a.push("-a".into());
    }
    if let Some(b) = num(c, "fat_bits") {
        a.extend(["-F".into(), b.to_string()]);
    }
    if let Some(u) = s(c, "uuid") {
        a.extend(["-i".into(), u.replace('-', "")]);
    }
    if let Some(l) = s(c, "label") {
        a.extend(["-n".into(), l]);
    }
    for (k, f) in [
        ("bytes_per_sector", "-S"),
        ("sectors_per_cluster", "-s"),
        ("fats", "-f"),
        ("reserved_sectors", "-R"),
        ("root_entries", "-r"),
        ("hidden_sectors", "-h"),
    ] {
        if let Some(n) = num(c, k).filter(|&n| n > 0 || k == "hidden_sectors") {
            a.extend([f.into(), n.to_string()]);
        }
    }
    let geometry = fat_geometry(c, dev, unaligned);
    if let Some((heads, spt)) = geometry {
        a.extend(["-g".into(), format!("{heads}/{spt}")]);
    }
    if let Some(m) = num(c, "media") {
        a.extend(["-M".into(), format!("0x{m:02x}")]);
    }
    if let Some(b) = fat_backup_boot(c) {
        a.extend(["-b".into(), b.to_string()]);
    }
    a.push(dev.to_string());
    // A partition has the source's size.  A disk may be bigger: the FAT, of
    // the source's clusters, may not fill it.
    if let Some(kib) = fat_disk_kib(c, disk, unaligned, geometry.map(|g| g.1))? {
        a.push(kib.to_string());
    }
    Ok(a)
}

/// The backup boot sector mkfs.fat is told (`-b`) for the FAT C on a whole
/// disk: the source's, where C is a FAT32 and mkfs.fat 4.2 takes it (0:
/// none; else a reserved sector past 1, where it puts the `FSInfo` sector).
/// It is a copy of the first sector, bytes 440 to 509 too, which on a whole
/// disk mkfs.fat fills with its own disk signature and entry, as in the
/// first, and load writes the source's first sector's into both (`format`):
/// the dump doesn't have the copy's.  None for a FAT in a partition, which
/// keeps mkfs.fat's own as before.
fn fat_backup_boot(c: &Value) -> Option<u64> {
    c.get("mbr")?;
    let reserved = num(c, "reserved_sectors")?;
    let b = num(c, "backup_boot_sector").filter(|_| num(c, "fat_bits") == Some(32))?;
    (b == 0 || (2..reserved).contains(&b)).then_some(b)
}

/// The size in KiB mkfs.fat is told for the FAT C on a whole disk of DISK
/// bytes (None: the FAT's own size), so that it has the source's
/// `total_sectors`; None for a FAT in a partition, or one the dump has no
/// size for.  UNALIGNED is whether mkfs.fat is told `-a`, SPT the sectors
/// per track it is told (`fat_geometry`).
/// mkfs.fat 4.2 makes it that many KiB and adds by itself the disk's own
/// sectors past its last whole KiB (its `orphaned_sectors`: 1 on a disk of
/// an odd number of 512-byte sectors); unless told `-a`, it then rounds the
/// count down to whole tracks.  Told more than the disk has, it only warns
/// ("block count mismatch") and makes the FAT past the disk's end (seen
/// with dosfstools 4.2 on Bigfoot, 2026-12-23).  So a FAT of 512-byte
/// sectors whose count and the disk's differ in being odd is told one
/// sector more, which whole tracks of more than one sector take off again;
/// with `-a`, or 1 sector to a track, no size gives its count: an error.
fn fat_disk_kib(
    c: &Value,
    disk: Option<u64>,
    unaligned: bool,
    spt: Option<u64>,
) -> Result<Option<u64>, String> {
    if c.get("mbr").is_none() {
        return Ok(None);
    }
    let (Some(n), Some(b)) = (
        num(c, "total_sectors"),
        num(c, "bytes_per_sector").filter(|&b| b > 0),
    ) else {
        return Ok(None);
    };
    let fat = n.saturating_mul(b);
    let disk = disk.unwrap_or(fat);
    if disk < fat {
        return Err(format!(
            "its FAT has {n} sectors of {b} bytes, more than the {disk} bytes of the disk here"
        ));
    }
    let odd = (disk % 1024) / b;
    let bytes = n.saturating_sub(odd).saturating_mul(b);
    if n >= odd && bytes % 1024 == 0 {
        return Ok(Some(bytes / 1024));
    }
    if !unaligned && spt.is_some_and(|s| s > 1 && n % s == 0) {
        return Ok(Some(bytes.div_ceil(1024)));
    }
    let parity = |x: u64| if x % 2 == 1 { "an odd" } else { "an even" };
    Err(format!(
        "its FAT has {n} sectors, {} number, with no whole tracks to round to, and the disk here has {}, {} number: mkfs.fat 4.2 sizes a FAT in KiB and adds a disk's odd sector itself, so there it makes {} or {} sectors, not {n}; restore it to a disk with {} number of sectors",
        parity(n),
        disk / b,
        parity(disk / b),
        n.saturating_sub(1),
        n.saturating_add(1),
        parity(n)
    ))
}

/// Whether mkfs.fat is given `-a` for the FAT C: the source's FAT (its
/// size in sectors) is no multiple of a cluster, so its mkfs didn't align
/// its structures.  `mkfs_fat` and `fat_geometry` both go by it.
fn fat_unaligned(c: &Value) -> bool {
    let spc = num(c, "sectors_per_cluster").unwrap_or(0);
    spc > 1 && num(c, "fat_sectors").is_some_and(|n| n % spc != 0)
}

/// The `-g HEADS/SECTORS` mkfs.fat is told for the FAT C on DEV, if any;
/// UNALIGNED is whether it is also told `-a` (`fat_unaligned`).
/// mkfs.fat (dosfstools 4.2) writes the geometry into the boot sector, and
/// unless told `-a` rounds the filesystem's sector count down to whole
/// tracks of it (its `setup_tables`, under `align_structures` only), which
/// the target reports where it isn't told one.
///
/// The source's own, from its boot sector (`heads` and `sectors_per_track`,
/// dumps since the review of F5, 2026-12-16), on every target: the FAT
/// then has the source's sector count and the source's BPB, whatever the
/// target reports (an NVMe namespace's 64/32, an eMMC's or a virtio disk's
/// own).  With `-a` it always is, as nothing is rounded (PCLinuxOS's ESP,
/// 16/63 and 585728 sectors, no whole tracks: 2026-12-17).  Without, as
/// long as its count is whole tracks of it, as an aligned mkfs.fat makes
/// it; one that isn't (made by another tool) keeps its count: the source's
/// heads, with the sectors per track the rest picks.
///
/// Without them (an older dump), as before: QEMU's disks and the BIOS
/// translation have 63 sectors to a track.  A source FAT of whole 63-sector
/// tracks keeps its size there
/// and is told nothing, as before, its geometry the target's; on an NVMe
/// target (`reports_64_32`), which reports 32 sectors to a track, it is
/// told 63 (F5, the user's decision of 2026-12-16): left to the device's
/// 64/32, mkfs.fat made it whole 32-sector tracks, which in a partition of
/// whole MiB is the whole partition, more than the source's.  Its heads are
/// mkfs.fat's own for a FAT of that size where those have 63-sector tracks,
/// else 255 (LBA-Assist's): the dump doesn't hold the source's.  Any other
/// FAT is told a geometry whose sectors per track divide its count, the one
/// its source most likely had: mkfs.fat's own for a disk without one, where
/// that divides it (`mkfs_fat_default_geometry`: an image file's, as Tiny
/// Hat's 16 MiB ESP of 32768 sectors has, 2/32, which a 63-sector disk made
/// 32760); else Linux's 64/32 for a disk that reports none (NVMe's, a
/// virtio disk's without one), where 32 divides it; else the largest
/// sectors per track up to 63 that do.
fn fat_geometry(c: &Value, dev: &str, unaligned: bool) -> Option<(u64, u64)> {
    let total = num(c, "total_sectors").filter(|&t| t > 0)?;
    // mkfs.fat takes 1 to 65535 of each, as the boot sector holds them.
    let word = |k: &str| num(c, k).filter(|n| (1..=65535).contains(n));
    let source = (word("heads"), word("sectors_per_track"));
    if let (Some(h), Some(spt)) = source {
        if unaligned || total % spt == 0 {
            return Some((h, spt));
        }
    }
    let bps = num(c, "bytes_per_sector").filter(|&b| b > 0).unwrap_or(512);
    let (heads, spt) = mkfs_fat_default_geometry(total.saturating_mul(bps));
    let (heads, spt) = if total % 63 == 0 {
        let heads = if spt == 63 { heads } else { 255 };
        if source.0.is_none() && !reports_64_32(dev) {
            return None;
        }
        (heads, 63)
    } else if total % spt == 0 {
        (heads, spt)
    } else if total % 32 == 0 {
        (64, 32)
    } else {
        (heads, (1..=63).rev().find(|s| total % s == 0).unwrap_or(1))
    };
    Some((source.0.unwrap_or(heads), spt))
}

/// Whether DEV is on a disk Linux gives 64 heads and 32 sectors to a track
/// whatever its size: an NVMe namespace (the nvme driver's `getgeo`).
fn reports_64_32(dev: &str) -> bool {
    dev.strip_prefix("/dev/nvme").is_some_and(|r| r.starts_with(|c: char| c.is_ascii_digit()))
}

/// The heads and sectors per track mkfs.fat 4.2 gives a disk of BYTES that
/// reports no geometry (an image file): the SD Card File System
/// Specification's table up to 256 MiB, then LBA-Assist Translation's, as
/// it writes them (seen on Chopin 2026-12-07).
fn mkfs_fat_default_geometry(bytes: u64) -> (u64, u64) {
    const MIB: u64 = 1 << 20;
    [
        (2, 2, 16),
        (16, 2, 32),
        (32, 4, 32),
        (128, 8, 32),
        (256, 16, 32),
        (504, 16, 63),
        (1008, 32, 63),
        (2016, 64, 63),
        (4032, 128, 63),
    ]
    .into_iter()
    .find(|&(mib, _, _)| bytes <= mib * MIB)
    .map_or((255, 63), |(_, h, s)| (h, s))
}

/// F2FS features mkfs.f2fs -O can set; the rest of the superblock's bits
/// (`atomic_write`, blkzoned) aren't chosen there.
pub(crate) const F2FS_SETTABLE: [&str; 13] = [
    "encrypt",
    "extra_attr",
    "project_quota",
    "inode_checksum",
    "flexible_inline_xattr",
    "quota",
    "inode_crtime",
    "lost_found",
    "verity",
    "sb_checksum",
    "casefold",
    "compression",
    "ro",
];

/// The most mkfs.f2fs makes: it refuses a bigger device ("F2FS can support
/// 16TB at most!!!"), unless it's told to use fewer of its sectors.
pub(crate) const F2FS_MOST: u64 = 16 << 40;

pub fn mkfs_f2fs(dev: &str, c: &Value) -> Vec<String> {
    let feats: Vec<String> = c
        .get("features")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|f| f.as_str())
        .filter(|f| F2FS_SETTABLE.contains(f))
        .map(str::to_string)
        .collect();
    let mut a = vec!["mkfs.f2fs".to_string(), "-f".into(), "-q".into()];
    if let Some(u) = s(c, "uuid") {
        a.extend(["-U".into(), u]);
    }
    if let Some(l) = s(c, "label") {
        a.extend(["-l".into(), l]);
    }
    if !feats.is_empty() {
        a.extend(["-O".into(), feats.join(",")]);
    }
    if s(c, "encoding").as_deref() == Some("utf8") {
        a.extend(["-C".into(), "utf8".into()]);
    }
    if let Some(n) = num(c, "segments_per_section").filter(|&n| n > 1) {
        a.extend(["-s".into(), n.to_string()]);
    }
    if let Some(n) = num(c, "sections_per_zone").filter(|&n| n > 1) {
        a.extend(["-z".into(), n.to_string()]);
    }
    a.push(dev.to_string());
    a
}

/// `BCH_VERSION(major`, minor) = major << 10 | minor, from "1.13".
pub(crate) fn bcachefs_version(v: &str) -> Option<u32> {
    let (major, minor) = v.split_once('.')?;
    let (major, minor): (u32, u32) = (major.parse().ok()?, minor.parse().ok()?);
    (major < 64 && minor < 1024).then_some(major << 10 | minor)
}

/// bcachefs format with the source's UUID, label, options and on-disk
/// version: its `version_min` (the oldest version anything on it is
/// written in), or its version when it has none.
///
/// --`no_initialize` leaves the journal and the root directory to the
/// kernel's first mount, which is what format does by itself whenever the
/// version asked for isn't the tools' own (the image's 1.39 tools
/// recreating a 1.13 source).  When it is the tools' own, format would
/// open the filesystem in userspace to initialize it, and 1.13's tools
/// (the `HoltTest` rescuer's) corrupt their heap there in about one run of
/// three, dying of SIGSEGV or SIGABRT (`tcache_thread_shutdown(): unaligned
/// tcache chunk detected`) after the superblock is written.  The kernel
/// initializes it at its first mount instead, load's or the restored
/// system's, as it does for every other version.
pub fn mkfs_bcachefs(dev: &str, c: &Value) -> Vec<String> {
    let mut a = vec![
        "bcachefs".to_string(),
        "format".into(),
        "--force".into(),
        "--no_initialize".into(),
    ];
    // Left to itself, format writes the tools' newest version (1.39 from
    // the Linux image's 1.39 tools), which the source's older kernel may
    // not mount: the one-kernel rescue recreates the source's version
    // instead.  The number is BCH_VERSION as a decimal integer, which
    // both tools generations take the same way: 1.13's C cmd_format.c
    // reads --version with kstrtouint base 10, and 1.39's Rust
    // version_parse reads a bare integer as the minor with major 0, the
    // same number.  "1.13" wouldn't parse in the C tools.
    if let Some(n) = s(c, "version_min")
        .or_else(|| s(c, "version"))
        .as_deref()
        .and_then(bcachefs_version)
    {
        a.push(format!("--version={n}"));
    }
    if let Some(u) = s(c, "uuid") {
        a.push(format!("--uuid={u}"));
    }
    if let Some(l) = s(c, "label") {
        a.push(format!("--fs_label={l}"));
    }
    for k in ["block_size", "btree_node_size"] {
        if let Some(n) = num(c, k).filter(|&n| n > 0) {
            a.push(format!("--{k}={n}"));
        }
    }
    for k in [
        "metadata_checksum",
        "data_checksum",
        "compression",
        "str_hash",
    ] {
        // No compression is the default, and isn't a value --compression takes.
        if let Some(v) = s(c, k).filter(|v| !(k == "compression" && v == "none")) {
            a.push(format!("--{k}={v}"));
        }
    }
    if c.get("acl").and_then(Value::as_bool) == Some(true) {
        a.push("--acl".into());
    }
    for k in ["metadata_replicas", "data_replicas"] {
        if let Some(n) = num(c, k).filter(|&n| n > 1) {
            a.push(format!("--{k}={n}"));
        }
    }
    a.push(dev.to_string());
    a
}

/// mkfs.nilfs2 can't set a UUID: `nilfs-tune -U` sets it after (`nilfs_tune`).
pub fn mkfs_nilfs2(dev: &str, c: &Value) -> Vec<String> {
    let have: Vec<&str> = c
        .get("features")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|f| f.as_str())
        .collect();
    let mut a = vec!["mkfs.nilfs2".to_string(), "-f".into(), "-q".into()];
    if let Some(l) = s(c, "label") {
        a.extend(["-L".into(), l]);
    }
    if let Some(n) = num(c, "block_size") {
        a.extend(["-b".into(), n.to_string()]);
    }
    if let Some(n) = num(c, "blocks_per_segment") {
        a.extend(["-B".into(), n.to_string()]);
    }
    if let Some(n) = num(c, "reserved_segments_percentage") {
        a.extend(["-m".into(), n.to_string()]);
    }
    let feats: Vec<String> = crate::probe::nilfs2::FEATURES
        .iter()
        .map(|(_, _, n)| {
            if have.contains(n) {
                n.to_string()
            } else {
                format!("^{n}")
            }
        })
        .collect();
    a.extend(["-O".into(), feats.join(",")]);
    a.push(dev.to_string());
    a
}

pub fn nilfs_tune(dev: &str, c: &Value) -> Option<Vec<String>> {
    s(c, "uuid").map(|u| vec!["nilfs-tune".to_string(), "-U".into(), u, dev.to_string()])
}

/// mkfs.jfs: 4 KiB blocks only, and no UUID option (`jfs_tune` sets it).
pub fn mkfs_jfs(dev: &str, c: &Value) -> Vec<String> {
    let mut a = vec!["mkfs.jfs".to_string(), "-q".into()];
    if let Some(l) = s(c, "label") {
        a.extend(["-L".into(), l]);
    }
    a.push(dev.to_string());
    a
}

pub fn jfs_tune(dev: &str, c: &Value) -> Option<Vec<String>> {
    s(c, "uuid").map(|u| vec!["jfs_tune".to_string(), "-U".into(), u, dev.to_string()])
}

/// `s_version` back to 1 in both superblocks (at 32 KiB and 60 KiB; the
/// field is their fifth byte).  A version-1 superblock still has its UUID
/// field: mkfs.jfs writes one there.
pub fn jfs_version1(dev: &str) -> Vec<String> {
    let qdev = shell_quote(dev);
    let w = |off: u32| {
        format!("printf '\\001' | dd of={qdev} bs=1 seek={off} count=1 conv=notrunc status=none")
    };
    vec![
        "sh".to_string(),
        "-c".into(),
        format!("{} && {}", w(0x8000 + 4), w(0xF000 + 4)),
    ]
}

pub fn mkswap(dev: &str, c: &Value) -> Vec<String> {
    let mut a = vec!["mkswap".to_string()];
    if let Some(u) = s(c, "uuid") {
        a.extend(["-U".into(), u]);
    }
    if let Some(l) = s(c, "label") {
        a.extend(["-L".into(), l]);
    }
    if let Some(p) = num(c, "page_size") {
        a.extend(["--pagesize".into(), p.to_string()]);
    }
    a.push(dev.to_string());
    a
}

/// Contents assemble makes, not format.
pub(crate) const MADE_BY_ASSEMBLE: [&str; 6] = [
    "linux_raid_member",
    "crypto_LUKS",
    "LVM2_member",
    "zfs_member",
    "xfs_external_log",
    "geli",
];

/// Whether `format` makes nothing of a content for its kind alone, on a
/// system of the family FAM (none: Linux): NTFS and exFAT, whose device it
/// leaves empty; swap on a system other than Linux, which needs no format;
/// and a FAT whose bytes the partition stage has written (IMAGED: its
/// partition's `esp_image`).
pub(super) fn passed_over(c: &Value, fam: Option<crate::other::Family>, imaged: bool) -> bool {
    match maker("", c, fam) {
        Ok(Maker::LeftEmpty) => true,
        Ok(Maker::Swap) => fam.is_some_and(|f| !f.on_linux()),
        Ok(Maker::Fat) => imaged,
        _ => false,
    }
}

/// What format makes a content with (`maker`), and what of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Maker {
    Ext,
    Xfs,
    Btrfs,
    Fat,
    F2fs,
    Bcachefs,
    Nilfs2,
    Jfs,
    Swap,
    Redoxfs,
    Befs,
    Hammer2,
    Ufs,
    /// Not made, and not refused: a note says that it is left empty.
    LeftEmpty,
}

/// What format makes the content C of the source device SRC with, on a
/// system of the family FAM (none: Linux), or the plan's problem where it is
/// one load can't make at all, whatever its features.
fn maker(src: &str, c: &Value, fam: Option<crate::other::Family>) -> Result<Maker, Problem> {
    let refuse = |what: &str, text: String| {
        Err(Problem::new(ProblemCode::Unsupported, text).with("what", what))
    };
    let ty = s(c, "type").unwrap_or_default();
    Ok(match ty.as_str() {
        "ext2" | "ext3" | "ext4" => Maker::Ext,
        "xfs" => Maker::Xfs,
        "btrfs" => Maker::Btrfs,
        "vfat" | "msdos" => Maker::Fat,
        "f2fs" => Maker::F2fs,
        "bcachefs" => {
            if c.get("encrypted").and_then(Value::as_bool) == Some(true) {
                return refuse(
                    "bcachefs_encrypted",
                    format!("{src}: encrypted bcachefs isn't one bko-holt load can make"),
                );
            }
            // No devices: no bcachefs writes that.  An older dump took a
            // bcache superblock (whose magic bcachefs's first versions kept)
            // for bcachefs (audit r2stacks-4).
            match num(c, "nr_devices").unwrap_or(1) {
                0 => {
                    return refuse(
                        "bcache",
                        format!(
                            "{src}: the dump records bcachefs with no devices (nr_devices 0), which is most likely a bcache device (the block-layer cache, not bcachefs) that this dump's bko-holt took for bcachefs: bko-holt load can't make bcache, and won't format it as bcachefs; dump again with this bko-holt to see what it is"
                        ),
                    );
                }
                1 => Maker::Bcachefs,
                _ => {
                    return refuse(
                        "bcachefs_multi_device",
                        format!(
                            "{src}: bcachefs on more than one device isn't one bko-holt load can make"
                        ),
                    );
                }
            }
        }
        "nilfs2" => Maker::Nilfs2,
        "jfs" if c.get("external_log").and_then(Value::as_bool) == Some(true) => {
            return refuse(
                "jfs_external_log",
                format!("{src}: JFS with an external log isn't one bko-holt load can make"),
            );
        }
        "jfs" => Maker::Jfs,
        "swap" => Maker::Swap,
        "ntfs" | "exfat" => Maker::LeftEmpty,
        "redoxfs" => Maker::Redoxfs,
        "befs" if fam.is_some() => Maker::Befs,
        "hammer2" if fam.is_some() => Maker::Hammer2,
        "ufs" if fam.is_some() => Maker::Ufs,
        // The block-layer cache (audit r2stacks-4): its backing and cache
        // devices, and what is on bcache0.
        "bcache" => {
            return refuse(
                "bcache",
                format!(
                    "{src}: a bcache {} device (the block-layer cache, not bcachefs): bko-holt load can't make bcache, so it can't restore this layout",
                    s(c, "role").unwrap_or_else(|| "member".into())
                ),
            );
        }
        other => {
            return refuse(
                other,
                format!("{src}: {other} isn't a filesystem bko-holt load can make"),
            );
        }
    })
}

impl Builder<'_> {
    /// Every source device that holds a filesystem or swap, with its content.
    fn leaves(&self) -> Vec<(String, Value)> {
        let mut out = Vec::new();
        for d in &self.layout.disks {
            if self.names.mapping.target_of(&d.name).is_none() {
                continue;
            }
            if !d.content.is_null() && !Self::leftover_under_table(&self.layout.v, d) {
                out.push((d.name.clone(), d.content.clone()));
                out.extend(crate::other::geli::inner_leaf(self.layout, &d.name));
            }
            for p in &d.parts {
                if !p.content.is_null() {
                    out.push((p.name.clone(), p.content.clone()));
                    out.extend(crate::other::geli::inner_leaf(self.layout, &p.name));
                }
            }
            for p in self
                .layout
                .device(&d.name)
                .and_then(|v| v.get("label_partitions"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if let (Some(n), Some(c)) =
                    (s(p, "name"), p.get("content").filter(|c| !c.is_null()))
                {
                    out.push((n, c.clone()));
                }
            }
        }
        for sect in ["md_arrays", "dm_devices"] {
            for x in self.layout.arr(&["storage", sect]) {
                // A thin pool's own devices (its data and metadata LVs, the
                // pool, their raid1, mirror or cache sub-LVs): what a probe
                // found on them is a thin LV's, or nothing.  lvcreate makes
                // them (vg).
                if super::layout::thin_pool_own(&self.layout.v, x) {
                    continue;
                }
                if let (Some(n), Some(c)) =
                    (s(x, "name"), x.get("content").filter(|c| !c.is_null()))
                {
                    out.push((n, c.clone()));
                }
            }
        }
        // OpenBSD's softraid volumes' disklabel partitions, once assemble
        // has planned the volume (other/softraid.rs).
        out.extend(
            crate::other::softraid::leaves(self.layout)
                .into_iter()
                .filter(|(n, _)| self.names.made.contains_key(n)),
        );
        out
    }

    /// Whether the own content of disk D of layout V is a leftover under its
    /// partition table (`probe-1`): a filesystem made on the whole disk
    /// before an MBR table was written over it by a tool that didn't wipe (a
    /// scripted sfdisk), whose superblock past sector 0 is still there.  The
    /// kernel made partitions from the table, and nothing mounts or reads the
    /// whole disk, so the table is what the disk holds: making that
    /// filesystem on the whole target would wipe the table the partition
    /// stage has just written.  (A FAT on the whole disk reads as a table
    /// with no partitions, and stays.)  Members and containers, which
    /// assemble judges, are left as they are.
    pub(super) fn leftover_under_table(v: &Value, d: &Disk) -> bool {
        if d.content.is_null()
            || MADE_BY_ASSEMBLE.contains(&s(&d.content, "type").unwrap_or_default().as_str())
            || d.parts.is_empty()
            || d.table.as_ref().is_none_or(|t| t.kind != TableKind::Mbr)
        {
            return false;
        }
        let names = |list: &str, key: &str| {
            v.arr_at(&["storage", list])
                .iter()
                .any(|e| e.get(key).and_then(Value::as_str) == Some(d.name.as_str()))
        };
        ![
            ("fstab", "resolves_to"),
            ("crypttab", "resolves_to"),
            ("mounts", "device"),
            ("swaps", "device"),
            ("backup_sources", "device"),
        ]
        .iter()
        .any(|(list, key)| names(list, key))
    }

    /// Whether SRC goes on a device mkfs.f2fs refuses to fill (`F2FS_MOST`).
    fn past_f2fs_most(&self, src: &str) -> bool {
        self.bytes_here(src, 0).is_some_and(|b| b > F2FS_MOST)
    }

    /// How big SRC is here: a whole disk as its target; a LUKS mapping or an
    /// md array, which fill what they are on (mdadm gets no --size), as much
    /// bigger than the layout says as that makes them; and any other as the
    /// layout says, which `--fit` may have grown.
    pub(crate) fn bytes_here(&self, src: &str, depth: usize) -> Option<u64> {
        let targets = &self.names.mapping.target_bytes;
        if let Some(&(_, b)) = targets.iter().find(|(d, _)| d == src) {
            return Some(b);
        }
        let d = self.layout.device(src)?;
        let size = num(d, "size_bytes")?;
        let members = d.at(&["md", "members"]).and_then(Value::as_array);
        let crypt = d.at(&["dm", "target"]).and_then(Value::as_str) == Some("crypt");
        if depth > 8 || members.is_none() && !crypt {
            return Some(size);
        }
        // An array goes by neither its write journal nor a member that was
        // faulty, which `md` leaves out.
        let aside = |m: &Value| {
            let slot = s(m, "slot").unwrap_or_default();
            let state = s(m, "state").unwrap_or_default();
            let mut words = state.split(',').chain([slot.as_str()]);
            slot.parse::<usize>().is_err()
                && words.any(|w| matches!(w.trim(), "journal" | "faulty"))
        };
        let on: Vec<String> = match members {
            Some(m) => m
                .iter()
                .filter(|m| !aside(m))
                .filter_map(|m| s(m, "device"))
                .collect(),
            None => self.layout.slaves(src),
        };
        // What each has in the layout, and has here.
        let (was, now): (Vec<u64>, Vec<u64>) = on
            .iter()
            .filter_map(|x| {
                let was = num(self.layout.device(x)?, "size_bytes")?;
                Some((was, self.bytes_here(x, depth + 1)?))
            })
            .unzip();
        let sum = |v: &[u64]| v.iter().copied().fold(0, u64::saturating_add);
        let least = |v: &[u64]| v.iter().copied().min().unwrap_or(0);
        let more = least(&now).saturating_sub(least(&was));
        let n = |k: &str| d.get("md").and_then(|m| num(m, k));
        let disks = n("raid_disks").unwrap_or(1);
        let more = match d.at(&["md", "level"]).and_then(Value::as_str) {
            Some("linear" | "raid0") => sum(&now).saturating_sub(sum(&was)),
            Some("raid4" | "raid5") => more.saturating_mul(disks.saturating_sub(1)),
            Some("raid6") => more.saturating_mul(disks.saturating_sub(2)),
            Some("raid10") => {
                // Its copies: near ones by far ones.
                let l = n("layout").unwrap_or(0x102);
                more.saturating_mul(disks) / ((l & 0xff) * (l >> 8 & 0xff)).max(1)
            }
            _ => more,
        };
        Some(size.saturating_add(more))
    }

    fn format(&mut self) -> Vec<Cmd> {
        let mut out = Vec::new();
        let mut btrfs_done: Vec<String> = Vec::new();
        for d in &self.layout.disks {
            if self.names.mapping.target_of(&d.name).is_some()
                && Self::leftover_under_table(&self.layout.v, d)
            {
                self.notes.push(format!(
                    "{}: the {}{} signature on the whole disk is a leftover under its partition table (nothing mounts the whole disk): it isn't made; its partitions are",
                    d.name,
                    s(&d.content, "type").unwrap_or_default(),
                    s(&d.content, "label")
                        .map(|l| format!(" \"{l}\""))
                        .unwrap_or_default()
                ));
            }
        }
        let mut on = OnMark::at(out.len());
        // Beside an own tree (not on `SteamOS`, whose plan has no way through).
        let own_tree = super::unbacked::own_tree(&self.layout.v).is_some();
        let apart = own_tree.then(|| super::apart::all(self.layout));
        let apart = apart.unwrap_or_default();
        for (src, c) in self.leaves() {
            on.next(&mut out, self.disks_under(&src));
            let ty = s(&c, "type").unwrap_or_default();
            if MADE_BY_ASSEMBLE.contains(&ty.as_str()) {
                // (One beside an own tree is among `apart_notes`' already.)
                let said = self.unbacked.iter().any(|x| x.dev == src);
                if !said && self.closed_container(&src) && !self.closed.contains(&src) {
                    self.closed.push(src.clone());
                }
                self.closed_lv_note(&src, &ty);
                continue;
            }
            // A raw volume (load/rawvol.rs) gets its bytes in the restore
            // stage, whatever they hold.
            if self.is_raw_volume(&src) {
                continue;
            }
            // On GNOME OS, a dm-verity device (its /usr): nothing to make; the
            // raw partitions under it come back byte for byte, and the
            // restored system opens it at boot (load/gnomeos.rs; one over
            // anything else is a problem there).
            if let Some((_, under)) = super::gnomeos::of(&self.layout.v)
                .map(|_| super::gnomeos::verity_devices(self.layout))
                .unwrap_or_default()
                .into_iter()
                .find(|(n, _)| *n == src)
            {
                self.notes.push(format!(
                    "{src} ({ty}) is a dm-verity device on {}: nothing is made on it; the restored system opens it at boot over the partitions the restore stage writes back byte for byte",
                    under.join(" and ")
                ));
                continue;
            }
            // crypttab makes it, and what's on it, at boot (items()).
            if self.layout.random_key_crypt(&src).is_some() {
                continue;
            }
            let Some(dev) = self.names.dev(&src) else {
                if !self.names.made.contains_key(&src) && !self.lost_group(&src) {
                    self.problems.push(format!(
                        "{src} holds {ty}, but nothing in this layout makes {src}"
                    ));
                    self.unread_vg_problem(&src);
                }
                continue;
            };
            // (`apart_notes` has said what becomes of it.)
            if apart.iter().any(|a| a.dev == src) {
                if let Err(p) = maker(&src, &c, self.fam) {
                    self.apart_problem(&src, p);
                }
                continue;
            }
            // (A seed device's files are in the backup: `btrfs_seeds`.)
            if !super::seeds::is_seed(&self.layout.v, &src) {
                self.unmounted_lv_note(&src, &c);
                self.unbacked_note(&src, &c);
            }
            let why = format!(
                "{src}: {ty}{}",
                s(&c, "label")
                    .map(|l| format!(" \"{l}\""))
                    .unwrap_or_default()
            );
            // An ESP written byte for byte by the partition stage (esp_image)
            // isn't format's.
            let imaged = self
                .layout
                .device(&src)
                .is_some_and(|v| v.get("esp_image").is_some());
            let made_with = maker(&src, &c, self.fam);
            // Record only targets that format() actually formats (including
            // supported bcachefs, and excluding unformatted non-Linux swap or
            // unsupported bcachefs/jfs configurations).
            let non_linux_swap = ty == "swap" && self.fam.is_some_and(|f| !f.on_linux());
            if !imaged
                && !non_linux_swap
                && matches!(
                    made_with,
                    Ok(Maker::Ext
                        | Maker::Xfs
                        | Maker::Btrfs
                        | Maker::F2fs
                        | Maker::Bcachefs
                        | Maker::Nilfs2
                        | Maker::Jfs
                        | Maker::Fat
                        | Maker::Swap)
                )
            {
                self.filesystems
                    .push((dev.clone(), ty.clone(), s(&c, "uuid")));
            }
            // plan's check 4: a feature the probes can't name is one load
            // can't ask for, nor read back.
            let unnamed = super::readback::unnamed(&c);
            if !imaged && super::readback::reads_back(&ty) && !unnamed.is_empty() {
                self.problems.push(format!("{src}: its {ty} has features bko-holt can't name ({}), so load can't promise to make them again", unnamed.join(", ")));
            }
            // The types whose maker is given it, and would refuse only once
            // the disk is wiped.
            let size = match ty.as_str() {
                "ext2" | "ext3" | "ext4" | "xfs" | "nilfs2" | "befs" | "ufs" => "block_size",
                "btrfs" => "sector_size",
                _ => "",
            };
            if num(&c, size) == Some(0) {
                self.problems.push(format!("{src}: the layout gives its {ty} a block size of 0, which none has: the layout file is damaged or was changed"));
            }
            let made_with = match made_with {
                Ok(m) => m,
                Err(p) => {
                    self.coded(p);
                    continue;
                }
            };
            match made_with {
                Maker::Ext => {
                    if let Some(p) = ext_bigalloc_problem(&c) {
                        self.problems.push(format!("{src}: {p}"));
                    } else if let Some(p) = ext_size_problem(&c) {
                        self.coded(
                            Problem::new(ProblemCode::Unsupported, format!("{src}: {p}"))
                                .with("what", "ext_size"),
                        );
                    }
                    out.push(Cmd {
                        argv: mke2fs(&dev, &c),
                        why: Some(why),
                        ..Cmd::default()
                    });
                    // The exact count: mke2fs takes only a percentage, and
                    // rounds it down.
                    if let Some(r) = num(&c, "reserved_blocks") {
                        out.push(Cmd::new(&["tune2fs", "-r", &r.to_string(), &dev]));
                    }
                    out.push(Cmd::read_back(&dev, &c));
                }
                Maker::Xfs => {
                    let uuid = s(&c, "uuid").unwrap_or_default();
                    let logsrc = self
                        .layout
                        .arr(&["storage", "xfs_external_logs"])
                        .iter()
                        .find(|l| s(l, "filesystem_uuid").as_deref() == Some(uuid.as_str()))
                        .and_then(|l| s(l, "log_device"));
                    if let Some(ld) = &logsrc {
                        on.add(self.disks_under(ld));
                    }
                    let logdev = logsrc.and_then(|ld| self.names.dev(&ld));
                    // A realtime section (audit probe-5): mkfs.xfs would get
                    // no -r rtdev=, and the mount the source's rtdev=.
                    if let Some(rt) = num(&c, "realtime_blocks").filter(|&n| n > 0) {
                        self.coded(Problem::new(ProblemCode::Unsupported, format!("{src}: its XFS has a realtime section ({rt} blocks, on a realtime device of its own): bko-holt load can't make an XFS realtime section, so it can't restore this filesystem")).with("what", "xfs_realtime"));
                    }
                    if let Some((ag, n, b)) = xfs_group_past_fs(&c) {
                        let h = |n: u64| crate::report::human(n.saturating_mul(b));
                        self.notes.push(format!(
                            "{src}: its XFS is one allocation group of {} ({ag} blocks) in the dump, more than the filesystem itself, {} ({n} blocks); mkfs.xfs makes no group bigger than its filesystem, so the group is made {}: the restored XFS's ag_blocks is {n}, not the source's {ag}",
                            h(ag),
                            h(n),
                            h(n)
                        ));
                    }
                    // A last group under 16 MiB, which xfs_growfs leaves
                    // and mkfs.xfs doesn't make (`xfs_made`): refused where
                    // mkfs.xfs would refuse the one group left
                    // (`xfs_one_group_left`), said in a note else.
                    if let (Some(m), Some(n), Some(b)) =
                        (xfs_made(&c), num(&c, "blocks"), num(&c, "block_size"))
                    {
                        if m.blocks < n {
                            let h = |n: u64| crate::report::human(n.saturating_mul(b));
                            let stub = format!(
                                "{src}: its XFS ends in an allocation group of {} ({} blocks), under the 16 MiB mkfs.xfs makes a group of (xfs_growfs leaves one, growing or shrinking a filesystem in place); mkfs.xfs leaves it out",
                                h(n - m.blocks),
                                n - m.blocks
                            );
                            if xfs_one_group_left(&c, logdev.as_deref()).is_some() {
                                self.coded(Problem::new(ProblemCode::Unsupported, format!("{stub}, and refuses the one group of {} ({} blocks) left (\"Filesystem must have at least 2 superblocks for redundancy!\") once the disk is wiped: bko-holt load can't make this XFS, so it can't restore this filesystem", h(m.blocks), m.blocks)).with("what", "xfs_short_last_group"));
                            } else {
                                let groups = |k: u64| {
                                    if k == 1 {
                                        "one group".to_string()
                                    } else {
                                        format!("{k} groups")
                                    }
                                };
                                self.notes.push(format!(
                                    "{stub}, so the restored XFS is {} ({} blocks) in {}, not the source's {} ({n} blocks) in {}",
                                    h(m.blocks),
                                    m.blocks,
                                    groups(m.groups),
                                    h(n),
                                    groups(m.groups + 1)
                                ));
                            }
                        }
                    }
                    out.push(Cmd {
                        argv: mkfs_xfs(&dev, &c, logdev.as_deref()),
                        why: Some(why),
                        ..Cmd::default()
                    });
                    out.push(Cmd::read_back(&dev, &c));
                }
                Maker::Btrfs => {
                    let uuid = s(&c, "uuid").unwrap_or_default();
                    if btrfs_done.contains(&uuid) {
                        continue;
                    }
                    btrfs_done.push(uuid.clone());
                    let fs = self
                        .layout
                        .arr(&["storage", "btrfs"])
                        .iter()
                        .find(|f| s(f, "uuid").as_deref() == Some(uuid.as_str()))
                        .cloned()
                        .unwrap_or(Value::Null);
                    let (fs, _) = super::seeds::lowered(fs, &c);
                    let mut members: Vec<(u64, String, Option<Value>)> = vec![];
                    for m in fs
                        .get("devices")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|x| x.as_str())
                    {
                        on.add(self.disks_under(m));
                        let mc = self.layout.content(m);
                        let devid = mc.and_then(|c| num(c, "devid")).unwrap_or(0);
                        members.push((
                            devid,
                            self.names.node(m),
                            mc.and_then(|c| c.get("grub_env_block")).cloned(),
                        ));
                    }
                    if members.is_empty() {
                        members.push((1, dev.clone(), c.get("grub_env_block").cloned()));
                    }
                    members.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
                    let devs: Vec<String> = members.iter().map(|m| m.1.clone()).collect();
                    out.push(Cmd {
                        argv: mkfs_btrfs(&devs, &c, &fs),
                        why: Some(why),
                        ..Cmd::default()
                    });
                    out.push(Cmd::read_back(&dev, &c));
                    for (_, d, env) in &members {
                        match env
                            .as_ref()
                            .filter(|e| !e.is_null())
                            .map(|e| grub_env_block(d, e))
                        {
                            Some(Ok(cmd)) => out.push(cmd),
                            Some(Err(e)) => self.problems.push(format!("{src}: {e}")),
                            None => {}
                        }
                    }
                    self.btrfs_inside(&uuid, &devs[0], &fs, &mut out);
                }
                Maker::Fat
                    if self.fam.is_none_or(super::super::other::Family::on_linux)
                        && self
                            .layout
                            .device(&src)
                            .is_none_or(|v| v.get("esp_image").is_none()) =>
                {
                    // A FAT on a whole disk: the disk here, by its size.
                    let whole = self.layout.disk(&src);
                    let here = whole.map(|d| {
                        let m = &self.names.mapping;
                        let here = m.target_bytes.iter().find(|(s, _)| *s == src);
                        here.map_or(d.size_bytes, |&(_, b)| b)
                    });
                    match mkfs_fat_on(&dev, &c, here) {
                        Ok(argv) => out.push(Cmd {
                            argv,
                            why: Some(why),
                            ..Cmd::default()
                        }),
                        Err(e) => {
                            self.problems.push(format!("{src}: {e}"));
                            continue;
                        }
                    }
                    // On a whole disk mkfs.fat 4.2 puts a partition entry in
                    // the FAT's first sector by its own rule, older ones none;
                    // and into FAT32's backup boot sector, its copy.
                    if let Some(b) = whole
                        .and_then(|d| crate::wholedisk::fat_mbr(&c, d.size_bytes, d.sector_size))
                    {
                        out.push(write_bytes(&dev, 440, &b).why(format!(
                            "{src}: the partition entries in the FAT's first sector, as the source's"
                        )));
                        let backup = fat_backup_boot(&c).filter(|&s| s > 0);
                        let at = backup
                            .zip(num(&c, "bytes_per_sector"))
                            .and_then(|(s, bps)| {
                                usize::try_from(s.checked_mul(bps)?.checked_add(440)?).ok()
                            });
                        if let (Some(s), Some(at)) = (backup, at) {
                            out.push(write_bytes(&dev, at, &b).why(format!(
                                "{src}: the same in the FAT's backup boot sector (sector {s}), the first one's copy"
                            )));
                        }
                    }
                    out.push(Cmd::read_back(&dev, &c));
                }
                Maker::F2fs => {
                    let mut argv = mkfs_f2fs(&dev, &c);
                    if self.past_f2fs_most(&src) {
                        let at = argv.len() - 1;
                        argv.splice(at..at, ["-w".to_string(), "512".into()]);
                        argv.push((F2FS_MOST / 512).to_string());
                    }
                    out.push(Cmd {
                        argv,
                        why: Some(why),
                        ..Cmd::default()
                    });
                    out.push(Cmd::read_back(&dev, &c));
                }
                Maker::Bcachefs => {
                    out.push(Cmd {
                        argv: mkfs_bcachefs(&dev, &c),
                        why: Some(why),
                        ..Cmd::default()
                    });
                    out.push(Cmd::read_back(&dev, &c));
                }
                Maker::Nilfs2 => {
                    out.push(Cmd {
                        argv: mkfs_nilfs2(&dev, &c),
                        why: Some(why),
                        ..Cmd::default()
                    });
                    if let Some(t) = nilfs_tune(&dev, &c) {
                        out.push(Cmd {
                            argv: t,
                            why: Some("the source's UUID (mkfs.nilfs2 can't set one)".into()),
                            ..Cmd::default()
                        });
                    }
                    out.push(Cmd::read_back(&dev, &c));
                }
                Maker::Jfs => {
                    out.push(Cmd {
                        argv: mkfs_jfs(&dev, &c),
                        why: Some(why),
                        ..Cmd::default()
                    });
                    if let Some(t) = jfs_tune(&dev, &c) {
                        out.push(Cmd {
                            argv: t,
                            why: Some("the source's UUID (mkfs.jfs can't set one)".into()),
                            ..Cmd::default()
                        });
                        if s(&c, "version").as_deref() == Some("1") {
                            out.push(Cmd { argv: jfs_version1(&dev), why: Some("jfs_tune -U makes the superblock version 2; mkfs.jfs's, and the source's, is 1".into()), ..Cmd::default() });
                        }
                    }
                    out.push(Cmd::read_back(&dev, &c));
                }
                Maker::Swap if self.fam.is_some_and(|f| !f.on_linux()) => {
                    self.notes.push(format!("{src}: swap needs no format here"));
                }
                Maker::Swap => {
                    if c.get("hibernation_image").is_some_and(|h| !h.is_null()) {
                        self.notes.push(format!("{src}: the source's swap held a hibernation image; the new swap doesn't"));
                    }
                    out.push(Cmd {
                        argv: mkswap(&dev, &c),
                        why: Some(why),
                        ..Cmd::default()
                    });
                    out.push(Cmd::read_back(&dev, &c));
                }
                Maker::LeftEmpty => self.notes.push(format!(
                    "{src}: {ty} isn't restored by BackOtter; the partition is left empty"
                )),
                Maker::Fat
                    if self
                        .layout
                        .device(&src)
                        .is_some_and(|v| v.get("esp_image").is_some()) =>
                {
                    self.notes.push(format!(
                        "{src}: the ESP, written as the source's with the partition table"
                    ));
                }
                Maker::Fat => out.extend(self.other_newfs_msdos(&src, &dev, &c)),
                Maker::Redoxfs => {
                    self.filesystems.push((dev.clone(), ty.clone(), None));
                    out.push(Cmd::new(&["redoxfs-mkfs", &dev]).why(format!("{src}: RedoxFS")));
                }
                Maker::Befs => {
                    self.filesystems.push((dev.clone(), ty.clone(), None));
                    let c2 = self.other_mkbfs(&src, &dev, &c);
                    out.extend(c2);
                }
                Maker::Hammer2 => {
                    self.filesystems.push((dev.clone(), ty.clone(), None));
                    let c = self.other_newfs_hammer2(&src, &dev);
                    out.extend(c);
                }
                Maker::Ufs => {
                    self.filesystems.push((dev.clone(), ty.clone(), None));
                    let c = self.other_newfs(&src, &dev);
                    out.extend(c);
                }
            }
        }
        on.done(&mut out);
        self.datasets(&mut out);
        self.keystores(&mut out);
        if self.fam == Some(crate::other::Family::FreeBsd) {
            out.extend(self.other_glabels());
        }
        out
    }

    /// An encryption root whose key file lives on a filesystem this layout
    /// makes (Ubuntu's keystore: /run/keystore/rpool/system.key on LUKS on
    /// the zvol rpool/keystore): its new key goes there, so the restored
    /// system finds it where the source's was.  Only a mount that the dump
    /// leaves out of the backup is written: the deepest device-backed mount
    /// above the key file, not in fstab, at /run or under it (report.rs
    /// `not_backed_up()`'s rule).  Any other mount is backed up, so the
    /// restore would write the old key over the new one: a random raw/hex
    /// key then needs --key-file (refuse), and a given key or passphrase
    /// comes back with the restore, as backed up.
    fn keystores(&mut self, out: &mut Vec<Cmd>) {
        // Resolve /run keystores through mounts[].device and src_of_path,
        // normalize trailing slashes, and require the keystore block device
        // to be formatted whenever boot points keylocation at it.
        fn trim(p: &str) -> &str {
            if p == "/" {
                "/"
            } else {
                p.trim_end_matches('/')
            }
        }
        let mounts = self.layout.arr(&["storage", "mounts"]).to_vec();
        let fstab_mounts: Vec<String> = self
            .layout
            .arr(&["storage", "fstab"])
            .iter()
            .filter(|e| s(e, "type").as_deref() != Some("swap"))
            .filter_map(|e| s(e, "file").map(|f| trim(&f).to_string()))
            .collect();
        for ds in self
            .layout
            .v
            .at(&["storage", "zfs", "tools", "datasets"])
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            let name = s(&ds, "name").unwrap_or_default();
            if s(&ds, "encryptionroot").as_deref() != Some(name.as_str()) {
                continue;
            }
            let pool = name.split('/').next().unwrap_or("");
            if !self.pools.contains(&self.zname(pool)) {
                continue;
            }
            let fmt = s(&ds, "keyformat").unwrap_or_default();
            let need_random =
                self.opts.key_file(&name).is_none() && matches!(fmt.as_str(), "raw" | "hex");
            let refuse = |this: &mut Self| {
                if need_random {
                    let kept = this.key_file_in_tree(&ds).map(|p| format!(" (the source keeps its {fmt} key in {p}, inside the encrypted datasets: give that key)")).unwrap_or_default();
                    this.problem_once_coded(Problem::new(ProblemCode::KeyNeeded, format!("ZFS encryption root {name}: give its new key with --key-file {name}=FILE{kept}")).with("name", &name).with("group", &name).with("kind", "zfs"));
                }
            };
            let Some(path) = s(&ds, "keylocation")
                .and_then(|l| l.strip_prefix("file://").map(str::to_string))
                .filter(|p| safe_target_subpath(p))
            else {
                refuse(self);
                continue;
            };
            let Some(m) = mounts
                .iter()
                .filter_map(|m| Some((s(m, "target")?, s(m, "source")?, s(m, "device"))))
                .filter(|(t, _, _)| {
                    t == "/" || path.starts_with(&format!("{}/", t.trim_end_matches('/')))
                })
                .max_by_key(|(t, _, _)| trim(t).len())
            else {
                refuse(self);
                continue;
            };
            let base = trim(&m.0);
            if fstab_mounts.iter().any(|f| f == base)
                || (base != "/run" && !base.starts_with("/run/"))
            {
                refuse(self);
                continue;
            }
            let src_dev =
                m.2.clone()
                    .filter(|n| self.names.dev(n).is_some())
                    .or_else(|| self.names.src_of_path(&m.1))
                    .or_else(|| {
                        self.layout
                            .arr(&["storage", "dm_devices"])
                            .iter()
                            .chain(self.layout.arr(&["storage", "md_arrays"]))
                            .chain(self.layout.arr(&["storage", "disks"]))
                            .find_map(|d| {
                                let n = s(d, "name")?;
                                let mapper = d.at(&["dm", "mapper_path"]).and_then(Value::as_str);
                                if m.1 == format!("/dev/{n}") || Some(m.1.as_str()) == mapper {
                                    return Some(n);
                                }
                                d.get("partitions")
                                    .and_then(Value::as_array)
                                    .into_iter()
                                    .flatten()
                                    .find_map(|p| {
                                        let pn = s(p, "name")?;
                                        (m.1 == format!("/dev/{pn}")).then_some(pn)
                                    })
                            })
                    });
            let Some(dev) = src_dev
                .as_deref()
                .and_then(|n| self.names.dev(n))
                .filter(|d| self.filesystems.iter().any(|(f, _, _)| f == d))
            else {
                if m.1.starts_with("/dev/") || m.2.is_some() {
                    self.problem_once(format!("ZFS encryption root {name}: its key file {path} lives on {}, which this layout doesn't format", m.1));
                } else {
                    refuse(self);
                }
                continue;
            };
            let key = match self.opts.key_file(&name) {
                Some(f) => f.to_string(),
                None => match temp_key_name(&name) {
                    Some(k) => format!("{RUN_DIR}/keys/{k}"),
                    None => {
                        refuse(self);
                        continue;
                    }
                },
            };
            let mnt = format!("{RUN_DIR}/keystore");
            let base = m.0.trim_end_matches('/');
            let rel = &path[base.len()..];
            let dest = format!("{mnt}{rel}");
            let dir = dest
                .rsplit_once('/')
                .map(|(d, _)| d.to_string())
                .unwrap_or(mnt.clone());
            let from = out.len();
            out.push(Cmd::new(&["mkdir", "-p", &mnt]));
            out.push(
                Cmd::new(&["mount", &dev, &mnt])
                    .why(format!("{name}'s key file {path} lives on {}", m.1)),
            );
            out.push(Cmd::new(&["mkdir", "-p", &dir]));
            out.push(Cmd::new(&["install", "-m", "400", &key, &dest]));
            out.push(Cmd::new(&["umount", &mnt]));
            mark_on(
                out,
                from,
                &src_dev
                    .as_deref()
                    .map(|n| self.disks_under(n))
                    .unwrap_or_default(),
            );
        }
    }

    /// The subvolumes a btrfs's mounts name, for a layout that doesn't list
    /// them (a dump that couldn't run btrfs: NixOS's, before its tools were
    /// on the dump's path): fstab's subvol= and those mounted when it was
    /// dumped, without the top level, parents first.
    fn btrfs_named_subvolumes(&self, fs: &Value) -> Vec<String> {
        let devs: Vec<String> = fs
            .get("devices")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|d| d.as_str().map(str::to_string))
            .collect();
        let strip = |p: &str| {
            p.trim_start_matches("<FS_TREE>/")
                .trim_matches('/')
                .to_string()
        };
        let mut names: Vec<String> = Vec::new();
        for e in self.layout.arr(&["storage", "fstab"]) {
            if !may_mount_btrfs(e) || !s(e, "resolves_to").is_some_and(|r| devs.contains(&r)) {
                continue;
            }
            // fstab's \040 decoded, as libmount does (audit records-2).
            let o = crate::mounts::unescape(&s(e, "options").unwrap_or_default());
            names.extend(last_value(&o, "subvol=").map(strip));
        }
        names.extend(
            fs.get("mounted_subvolumes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|m| {
                    let (at, sv) = (s(m, "target").unwrap_or_default(), s(m, "subvol")?);
                    Some(crate::covered::subvol_at(&self.layout.v, &at, &sv))
                }),
        );
        names.retain(|p| {
            !p.is_empty() && !p.split('/').any(|c| c.is_empty() || c == "." || c == "..")
        });
        names.sort_by(|a, b| {
            a.matches('/')
                .count()
                .cmp(&b.matches('/').count())
                .then(a.cmp(b))
        });
        names.dedup();
        names
    }

    fn btrfs_inside(&mut self, uuid: &str, dev: &str, fs: &Value, out: &mut Vec<Cmd>) {
        let mut subs = fs
            .get("subvolumes")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if fs.get("subvolumes").and_then(Value::as_array).is_none() {
            let named = self.btrfs_named_subvolumes(fs);
            if !named.is_empty() {
                self.notes.push(format!(
                    "btrfs {uuid}: the layout doesn't list its subvolumes (its dump couldn't read them); made are those its mounts name, {}: any other comes back as a plain directory, without its properties",
                    named.join(", ")
                ));
                subs = named
                    .into_iter()
                    .map(|p| crate::json::Obj::new().set("path", p).build())
                    .collect();
            }
        }
        // Timeshift's and nobara-updater's snapshots aren't made, nor their
        // NAME or JOB directories (btrfs_plans noted them).  (UUID, path)
        // of each, for a subvolume made from one.
        let nm_ids = self.not_made_ids(fs);
        let nm_uuids: Vec<(String, String)> = subs
            .iter()
            .filter(|v| self.not_made_kind(fs, v).is_some())
            .filter_map(|v| {
                let p = s(v, "path")?;
                Some((
                    s(v, "uuid")?,
                    p.trim_start_matches("<FS_TREE>/").to_string(),
                ))
            })
            .collect();
        subs.retain(|v| self.not_made_kind(fs, v).is_none());
        let quota = fs
            .get("quota_enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let default_id = fs
            .at(&["default_subvolume", "id"])
            .and_then(Value::as_u64)
            .unwrap_or(5);
        // `btrfs subvolume set-default` sets the incompat flag DEFAULT_SUBVOL
        // whatever the ID it names, and nothing else sets it: a source on
        // which it was run for ID 5 (BigLinux's big-btrfs-fix-to-timeshift,
        // at every boot) has the flag with the top level as its default.
        let flag_only = default_id == 5
            && fs
                .get("features")
                .and_then(Value::as_array)
                .is_some_and(|f| f.iter().any(|x| x.as_str() == Some("default_subvol")));
        if subs.is_empty() && !quota && default_id == 5 && !flag_only {
            return;
        }
        let top = btrfs_top(uuid);
        out.push(Cmd::new(&["mkdir", "-p", &top]));
        out.push(
            Cmd::new(&["mount", "-t", "btrfs", "-o", "subvolid=5", dev, &top])
                .why(format!("btrfs {uuid}: its subvolumes")),
        );
        let mut list: Vec<(String, Value)> = subs
            .iter()
            .filter_map(|v| {
                Some((
                    s(v, "path")?.trim_start_matches("<FS_TREE>/").to_string(),
                    v.clone(),
                ))
            })
            .collect();
        // In the source's ID order, so that each gets the source's ID: btrfs
        // numbers subvolumes from 256 up, and a gap (a deleted subvolume)
        // is burnt with a placeholder, deleted once all are made.  A
        // subvolume inside another always has the larger ID.
        list.sort_by_key(|(p, v)| {
            (
                v.get("id").and_then(Value::as_u64).unwrap_or(u64::MAX),
                p.clone(),
            )
        });
        let mut next = 256u64;
        let mut placeholders = Vec::new();
        let mut made: Vec<(String, String)> = Vec::new();
        let mut nesting = Nesting::default();
        let plan = self.btrfs.get(uuid).cloned().unwrap_or_default();
        // Nested subvolumes in path order: one made (by ID) before the
        // subvolume it is nested in (moved there after it was made, on the
        // source) is made at the top level under a temporary name and moved
        // into place once all are made, parents first.  (its temporary
        // path, its path.)
        let made_here: Vec<String> = list
            .iter()
            .map(|(p, _)| p.clone())
            .filter(|p| !plan.is_shared(p))
            .collect();
        let mut nested_later: Vec<(String, String)> = Vec::new();
        for (i, (path, v)) in list.iter().enumerate() {
            // A shared snapshot is made after the restore (restore stage).
            if plan.is_shared(path) {
                continue;
            }
            if let Some(id) = v.get("id").and_then(Value::as_u64) {
                while next < id && id - next <= 4096 {
                    let ph = format!("{top}/.bko-holt-placeholder-{next}");
                    out.push(
                        Cmd::new(&["btrfs", "subvolume", "create", &ph])
                            .why(format!("burns ID {next}, unused on the source")),
                    );
                    placeholders.push(ph);
                    next += 1;
                }
                next = next.max(id.saturating_add(1));
            }
            // Where PATH is now: below a subvolume still at its temporary
            // name, there.
            let now_at = |p: &str, later: &[(String, String)]| -> String {
                later
                    .iter()
                    .filter(|(_, q)| p == q || p.starts_with(&format!("{q}/")))
                    .max_by_key(|(_, q)| q.len())
                    .map_or_else(
                        || format!("{top}/{p}"),
                        |(tmp, q)| format!("{tmp}{}", &p[q.len()..]),
                    )
            };
            let early = made_here
                .iter()
                .any(|a| path.starts_with(&format!("{a}/")) && !nesting.0.contains_key(a));
            let full = if early {
                let tmp = format!(
                    "{top}/.bko-holt-nested-{}",
                    v.get("id").and_then(Value::as_u64).unwrap_or(i as u64)
                );
                nested_later.push((tmp.clone(), path.clone()));
                tmp
            } else {
                let at = |p: &str| now_at(p, &nested_later);
                out.extend(nesting.place(path, &top, at));
                at(path)
            };
            // A snapshot is made as one of its origin (still empty: the
            // restore fills both), so that it stays a snapshot.
            let origin = v
                .get("parent_uuid")
                .and_then(Value::as_str)
                .and_then(|pu| made.iter().find(|(u, _)| u == pu))
                .map(|(_, p)| p.clone());
            nesting.made(path, origin.clone());
            match &origin {
                Some(o) => out.push(
                    Cmd::new(&[
                        "btrfs",
                        "subvolume",
                        "snapshot",
                        &now_at(o, &nested_later),
                        &full,
                    ])
                    .why(format!("a snapshot of {o}, as on the source")),
                ),
                None => out.push(Cmd::new(&["btrfs", "subvolume", "create", &full])),
            }
            if let Some(u) = s(v, "uuid") {
                made.push((u, path.clone()));
            }
            for (k, pv) in v
                .get("properties")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
            {
                if k == "ro" {
                    continue; // read-only comes after the restore (boot)
                }
                if let Some(val) = pv.as_str() {
                    out.push(Cmd::new(&["btrfs", "property", "set", &full, k, val]));
                }
            }
            let later = v.get("parent_uuid").and_then(Value::as_str).and_then(|pu| {
                list.iter().find(|(p, w)| {
                    plan.is_shared(p) && w.get("uuid").and_then(Value::as_str) == Some(pu)
                })
            });
            let unmade_origin = v
                .get("parent_uuid")
                .and_then(Value::as_str)
                .and_then(|pu| nm_uuids.iter().find(|(u, _)| u == pu));
            if let Some((o, _)) = later {
                self.notes.push(format!("btrfs {uuid}: {path} was a snapshot of {o}, which is made after the restore; it's made as a plain subvolume"));
            } else if let Some((_, o)) = unmade_origin.filter(|_| origin.is_none()) {
                self.notes.push(format!("btrfs {uuid}: {path} was a snapshot of {o}, which isn't made (not in the backup); it's made as a plain subvolume"));
            } else if origin.is_none() && v.get("parent_uuid").is_some_and(|p| !p.is_null()) {
                self.notes.push(format!("btrfs {uuid}: {path} was a snapshot of a subvolume that's gone; it's made as a plain subvolume"));
            }
        }
        // The nested subvolumes made early, into place: parents first.
        nested_later.sort_by_key(|(_, p)| (p.matches('/').count(), p.clone()));
        for (tmp, path) in &nested_later {
            let at = |p: &str| format!("{top}/{p}");
            out.extend(nesting.place(path, &top, at));
            out.push(Cmd::new(&["mv", "-T", tmp, &at(path)]).why(format!(
                "{path}, made before the subvolume it is nested in (its ID is smaller: it was moved there on the source), into place"
            )));
        }
        // A shared snapshot's place too, though it's made later: the main
        // restore makes the directories down to it, and one there.
        for x in &plan.shared {
            let way = nesting.in_way(&x.path, false);
            out.extend(way.and_then(|w| w.rmdir(&x.path, |p| format!("{top}/{p}"))));
        }
        if !placeholders.is_empty() {
            let mut a = vec![
                "btrfs".to_string(),
                "subvolume".into(),
                "delete".into(),
                "--commit-after".into(),
            ];
            a.extend(placeholders);
            out.push(Cmd {
                argv: a,
                ..Cmd::default()
            });
            out.push(
                Cmd::new(&["btrfs", "subvolume", "sync", &top])
                    .why("the placeholders gone before quotas are on (no qgroups for them)"),
            );
        }
        if default_id != 5 {
            match list.iter().find(|(_, v)| v.get("id").and_then(Value::as_u64) == Some(default_id)) {
                Some((p, _)) if plan.is_shared(p) => {} // set once it's made
                Some((p, _)) => out.push(Cmd::new(&["btrfs", "subvolume", "set-default", &format!("{top}/{p}")])),
                None => match nm_ids.iter().find(|(i, _)| *i == default_id) {
                    Some((_, k)) => self.problems.push(format!("btrfs {uuid}: the default subvolume (ID {default_id}) is a {}, which isn't in the backup", k.what())),
                    None => self.problems.push(format!("btrfs {uuid}: the default subvolume (ID {default_id}) isn't in its subvolume list")),
                },
            }
        } else if flag_only {
            out.push(Cmd::new(&["btrfs", "subvolume", "set-default", &top]).why(format!("btrfs {uuid}: the default stays the top level (ID 5), set as on the source, whose superblock has the default_subvol flag that only set-default sets")));
        }
        // With shared snapshots, full qgroups go on after the restore,
        // which they would slow down, with the IDs those got.  Simple
        // quotas are on from mkfs (-O squota) and count only extents
        // written while on: nothing of them waits for the restore but the
        // shared snapshots' own qgroups (btrfs_quota).
        if quota && (plan.shared.is_empty() || self.btrfs_squota(fs)) {
            self.btrfs_quota(fs, &top, &plan, None, out);
        }
        out.push(Cmd::new(&["umount", &top]));
    }

    /// The btrfs FS has simple quotas (`simple_quota`, mkfs's `squota`):
    /// in sysfs's feature list or its superblock's.
    pub(crate) fn btrfs_squota(&self, fs: &Value) -> bool {
        let has = |v: Option<&Value>| {
            v.and_then(Value::as_array)
                .is_some_and(|f| f.iter().any(|x| x.as_str() == Some("simple_quota")))
        };
        has(fs.get("features"))
            || fs
                .get("devices")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter_map(|d| self.layout.content(d))
                .any(|c| has(c.get("features")))
    }

    /// Quotas, as the source had them: on, the higher-level qgroups
    /// (snapper's 1/0), their members and limits.  A shared snapshot's
    /// level-0 qgroup is by the ID it has here (`OF_ITS_GROUP`).
    ///
    /// Simple quotas (docs/design/kde-linux.md, "Simple quotas") are on
    /// from `mkfs -O squota` and count only the extents written while they
    /// are: never a full `quota enable` (which would turn on full
    /// qgroups) and no rescan (simple quotas have none).  Their
    /// higher-level qgroups, members and limits are made in the format
    /// stage (AFTER false), but for the shared snapshots' level-0 qgroups,
    /// which don't exist until the restore stage makes them (AFTER: how it
    /// marks a snapshot's steps, but not a live subvolume's).
    fn btrfs_quota(
        &self,
        fs: &Value,
        top: &str,
        plan: &crate::load::shared::Plan,
        marks: Option<&LateMarks<'_>>,
        out: &mut Vec<Cmd>,
    ) {
        let top = top.to_string();
        let after = marks.is_some();
        let squota = self.btrfs_squota(fs);
        // In the restore stage (AFTER), a qgroup or a membership an
        // earlier attempt made is there already, and btrfs refuses it
        // again with EEXIST: that one is taken as made (Try again, Go on
        // after a reboot: audit meta-3).  Any other failure fails.
        let made_once = |argv: &[&str]| -> Cmd {
            if !after {
                return Cmd::new(argv);
            }
            let mut a: Vec<String> = vec![
                "sh".into(),
                "-c".into(),
                "o=$(LC_ALL=C \"$@\" 2>&1) && exit 0; case $o in *'File exists'*) exit 0 ;; esac; printf '%s\\n' \"$o\" >&2; exit 1".into(),
                "sh".into(),
            ];
            a.extend(argv.iter().map(|w| (*w).to_string()));
            Cmd {
                argv: a,
                ..Cmd::default()
            }
        };
        // The shared snapshot whose level-0 qgroup it is, or that holds the
        // subvolume whose it is, and that one's path.
        let made_later = |id: &str| -> Option<(String, String)> {
            let n = id.strip_prefix("0/")?.parse::<u64>().ok()?;
            plan.shared.iter().find_map(|x| {
                let kids = x.children.iter().map(|c| (c.id, &c.path));
                let mut all = kids.chain([(x.id, &x.path)]);
                let (_, p) = all.find(|(i, _)| *i == Some(n))?;
                Some((x.path.clone(), p.clone()))
            })
        };
        {
            if !squota {
                out.push(Cmd::new(&["btrfs", "quota", "enable", &top]));
                out.push(Cmd::new(&["btrfs", "quota", "rescan", "-w", &top]));
            }
            let mut qgroups = fs
                .get("qgroups")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            // A Timeshift or nobara-updater snapshot's level-0 qgroup: its
            // subvolume isn't made.
            let ts: Vec<String> = self
                .not_made_ids(fs)
                .iter()
                .map(|(i, _)| format!("0/{i}"))
                .collect();
            qgroups.retain(|q| !s(q, "qgroupid").is_some_and(|id| ts.contains(&id)));
            // Higher-level qgroups (snapper's 1/0), their members, and limits.
            for q in &qgroups {
                let Some(id) = s(q, "qgroupid") else { continue };
                if !id.starts_with("0/") && !(squota && after) {
                    out.push(made_once(&["btrfs", "qgroup", "create", &id, &top]));
                }
            }
            for q in &qgroups {
                let Some(id) = s(q, "qgroupid") else { continue };
                let later = made_later(&id);
                if squota && later.is_some() != after {
                    continue;
                }
                let from = out.len();
                for p in q
                    .get("parents")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    out.push(made_once(&[
                        "btrfs",
                        "qgroup",
                        "assign",
                        "--no-rescan",
                        &id,
                        p,
                        &top,
                    ]));
                }
                for (k, flag) in [("max_referenced", None), ("max_exclusive", Some("-e"))] {
                    if let Some(n) = num(q, k) {
                        let mut a = vec!["btrfs".to_string(), "qgroup".into(), "limit".into()];
                        a.extend(flag.map(str::to_string));
                        a.extend([n.to_string(), id.clone(), top.clone()]);
                        out.push(Cmd {
                            argv: a,
                            ..Cmd::default()
                        });
                    }
                }
                let Some((snapshot, path)) = later.filter(|_| after) else {
                    continue;
                };
                for c in &mut out[from..] {
                    let its = c.argv.iter().skip_while(|w| *w != "btrfs");
                    let its = its.map(|w| if *w == id { "0/-" } else { w }.to_string());
                    let args = [format!("{top}/{path}"), RUN.to_string()].into_iter();
                    *c = Cmd::script(OF_ITS_GROUP, &args.chain(its).collect::<Vec<_>>())
                        .why(format!("{path}: its qgroup, by the ID it has here"));
                }
                if let Some(m) = marks {
                    m.set(&mut out[from..], Some((&snapshot, None)), Kind::Quota);
                }
            }
            if !squota
                && qgroups.iter().any(|q| {
                    q.get("parents")
                        .and_then(Value::as_array)
                        .is_some_and(|p| !p.is_empty())
                })
            {
                out.push(Cmd::new(&["btrfs", "quota", "rescan", "-w", &top]));
            }
        }
    }

    /// Each btrfs's plan of shared snapshots (shared.rs), from its
    /// subvolumes and the mounts the mount stage makes of it; with
    /// --btrfs-snapshots copy, only its aliases.  Not by --repo: each stage
    /// may run on its own (--only), and format's must be restore's.
    fn btrfs_plans(&mut self) {
        use crate::load::shared::{Mount, Sub};
        if self.fam.is_some() {
            return;
        }
        let share = !self.opts.btrfs_copy;
        // Every mount point the backup read: one of another filesystem at
        // or above a path where a subvolume would show again means the
        // backup holds that filesystem's files there, not an alias's.
        let others = crate::load::shared::backup_mount_points(&self.layout.v);
        for fs in self.layout.arr(&["storage", "btrfs"]).to_vec() {
            let Some(uuid) = s(&fs, "uuid") else { continue };
            let strip = |p: &str| {
                p.trim_start_matches("<FS_TREE>/")
                    .trim_start_matches('/')
                    .to_string()
            };
            let mut subs: Vec<Sub> = fs
                .get("subvolumes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|v| {
                    Some(Sub {
                        path: strip(&s(v, "path")?),
                        id: v.get("id").and_then(Value::as_u64),
                        generation: v.get("gen").and_then(Value::as_u64),
                        uuid: s(v, "uuid"),
                        parent_uuid: s(v, "parent_uuid"),
                        readonly: v.get("readonly").and_then(Value::as_bool) == Some(true),
                    })
                })
                .collect();
            let devs: Vec<String> = fs
                .get("devices")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|d| d.as_str().map(str::to_string))
                .collect();
            let by_id = |id: u64| {
                if id == 5 {
                    Some(String::new())
                } else {
                    subs.iter()
                        .find(|x| x.id == Some(id))
                        .map(|x| x.path.clone())
                }
            };
            let default = fs
                .at(&["default_subvolume", "id"])
                .and_then(Value::as_u64)
                .unwrap_or(5);
            // The subvolume that a line's options name (no such one: None), if
            // they name any.
            let line_mounts = |e: &Value| {
                // fstab's \040 decoded, as libmount does (audit records-2).
                let o = crate::mounts::unescape(&s(e, "options").unwrap_or_default());
                match last_value(&o, "subvol=") {
                    Some(p) => Some(Some(strip(p))),
                    None => last_value(&o, "subvolid=")
                        .and_then(|i| i.parse().ok())
                        .map(by_id),
                }
            };
            let mut needed: BTreeMap<String, String> = self
                .btrfs_lines(&devs)
                .filter(|l| may_stop_the_start(l) && !self.skips(l))
                .filter_map(|l| Some((line_mounts(l)??, s(l, "file")?)))
                .collect();
            let mut mounts = Vec::new();
            // The lines whose place had nothing mounted, which the mount
            // stage doesn't mount either (load/unlisted.rs): no mount
            // point of the backup's.  Their subvolumes are planned where
            // another mount shows them (the top level's at /mnt/pool), as
            // any unmounted subvolume is (audit, btrfs noauto subvolume).
            let mut unmounted = Vec::new();
            for e in self.layout.arr(&["storage", "fstab"]) {
                if !may_mount_btrfs(e)
                    || !s(e, "resolves_to").is_some_and(|r| devs.contains(&r))
                    || self.skips(e)
                {
                    continue;
                }
                let Some(target) = s(e, "file").filter(|f| f.starts_with('/')) else {
                    continue;
                };
                let skip = s(e, "resolves_to").is_some_and(|r| {
                    self.unmounted_kind(e, &target, &r) == Some(false)
                });
                let subvol = line_mounts(e).unwrap_or_else(|| {
                    // transactional-update's /: the booted slot, which the
                    // mount stage mounts (a pending update's default isn't).
                    match super::transactional::booted_root(&self.layout.v)
                        .filter(|_| target == "/")
                    {
                        Some(b) => Some(strip(&b)),
                        None => by_id(default),
                    }
                });
                if let Some(subvol) = subvol {
                    if skip {
                        unmounted.push(Mount { target, subvol });
                    } else {
                        mounts.push(Mount { target, subvol });
                    }
                }
            }
            // The source's mounts of it that no fstab line made (a mount by
            // hand, a .mount unit: load/unlisted.rs), which the backup holds
            // its files at and the mount stage mounts too.
            let sub_paths: Vec<String> = subs.iter().map(|x| x.path.clone()).collect();
            let ways = self.unlisted_btrfs(&devs, &sub_paths, &mut mounts);
            self.unlisted_btrfs_ways.extend(ways);
            // KDE Linux: its tree is the top level at / (load/kdelinux.rs),
            // whatever fstab says.  A line the user added (the same btrfs's
            // subvol=/ at /mnt/top) would plan the shared snapshots from
            // paths the backup doesn't have; the mount stage ignores fstab
            // there too.
            let kde = self.kdelinux_btrfs_mounts(&devs, &subs);
            if !kde.is_empty() {
                mounts = kde;
            }
            // GNOME OS: the root's top level at / (load/gnomeos.rs).
            let gn = self.gnomeos_btrfs_mounts(&devs);
            if !gn.is_empty() {
                mounts = gn;
            }
            let mounts = self.mounts_as_read(&uuid, &devs, &mounts, &others);
            // What a bind mount without them shows: its source is in the tree.
            for l in self.layout.arr(&["storage", "fstab"]) {
                let o = crate::mounts::unescape(&s(l, "options").unwrap_or_default());
                let is_bind = split_options(&o).0.iter().any(|x| ["bind", "rbind"].contains(x));
                let Some((from, file)) = s(l, "spec").zip(s(l, "file")) else {
                    continue;
                };
                if is_bind && from.starts_with('/') && may_stop_the_start(l) && !self.skips(l) {
                    let from = crate::mounts::unescape(&from);
                    let its = crate::load::shared::shown_at(&subs, &mounts, &others, &from);
                    needed.extend(its.filter(|p| !needed.contains_key(p)).map(|p| (p, file)));
                }
            }
            // Timeshift's and nobara-updater's snapshots: not in the
            // backup, so neither made by format nor planned as shared
            // snapshots.  Their IDs are burnt by format's placeholders when
            // a later subvolume needs its own.
            let nm: Vec<(String, NotMade, String)> = subs
                .iter()
                .filter_map(|x| {
                    NotMade::of(&x.path, &mounts, &others)
                        // (Made empty, for the line of fstab.)
                        .filter(|_| !needed.contains_key(&x.path))
                        .map(|(k, n)| (x.path.clone(), k, n.to_string()))
                })
                .collect();
            for kind in [NotMade::Timeshift, NotMade::NobaraUpdater] {
                let names: BTreeSet<&str> = nm
                    .iter()
                    .filter(|(_, k, _)| *k == kind)
                    .map(|(_, _, n)| n.as_str())
                    .collect();
                if names.is_empty() {
                    continue;
                }
                let one = names.len() == 1;
                let list = names.iter().copied().collect::<Vec<_>>().join(", ");
                let n = names.len();
                match kind {
                    NotMade::Timeshift => {
                        let (s_, verb) = if one { ("", "is") } else { ("s", "are") };
                        self.notes.push(format!(
                            "btrfs {uuid}: {n} Timeshift snapshot{s_} ({list}) {verb} not in the backup; not made"
                        ));
                    }
                    // Each job holds two or three subvolumes (saved, root,
                    // displaced): the note counts jobs.
                    NotMade::NobaraUpdater => {
                        let (s_, their) = if one { ("", "its") } else { ("s", "their") };
                        self.notes.push(format!(
                            "btrfs {uuid}: {n} nobara-updater recovery job{s_} ({list}): {their} snapshots are not in the backup; not made"
                        ));
                        // A job's recovery entry and its kernel, on /boot,
                        // come back with /boot, and boot a root that isn't
                        // made; prune_recovery, finding no .nobara-updater,
                        // never removes them (docs/design/nobara.md).  The
                        // job booted (its root at /) keeps its entry.
                        let dead: Vec<&str> = names
                            .iter()
                            .copied()
                            .filter(|j| {
                                let root = format!(".nobara-updater/{j}/root");
                                !mounts.iter().any(|m| m.subvol == root)
                            })
                            .collect();
                        if !dead.is_empty() {
                            let one = dead.len() == 1;
                            let (s_, it, boot) = if one {
                                ("y", "it", "boots")
                            } else {
                                ("ies", "them", "boot")
                            };
                            let files: Vec<String> = dead
                                .iter()
                                .map(|j| format!("/boot/loader/entries/nobara-recovery-{j}.conf and /boot/nobara-updater/{j}/"))
                                .collect();
                            self.notes.push(format!(
                                "btrfs {uuid}: nobara-updater's recovery entr{s_} ({}), restored with /boot, {boot} nothing: {} root (.nobara-updater/JOB/root) isn't made, and nobara-updater, with no .nobara-updater to look in, won't remove {it}; delete {it}, and unset nobara_fallback in /boot/grub2/grubenv if it is set",
                                files.join("; "),
                                if one { "its" } else { "their" }
                            ));
                        }
                    }
                }
            }
            // (The links between snapshots run through those too.)
            let all = subs.clone();
            if !nm.is_empty() {
                subs.retain(|x| !nm.iter().any(|(p, _, _)| *p == x.path));
                self.not_made.insert(
                    uuid.clone(),
                    nm.into_iter().map(|(p, k, _)| (p, k)).collect(),
                );
            }
            // Any other subvolume the backup has none of (mounted nowhere,
            // and no mount shows it: below none, or covered there by
            // another mount, `shared::hidden`): format makes it, empty, so
            // that the others keep their IDs and the tree its shape.  One
            // the backup read through a mount of its own isn't (by hand at
            // its own path inside /, which load mounts nowhere:
            // load/unlisted.rs), nor one that holds subvolumes the backup
            // has (openSUSE's @, all of whose content is @/home, @/var...;
            // a container with files of its own besides is left out too,
            // since the layout doesn't tell), nor that of a line that
            // isn't mounted, whose own note says it's made empty
            // (`line_unmounted`).
            let read: BTreeSet<String> = self
                .layout
                .arr(&["storage", "backup_sources"])
                .iter()
                .filter(|e| s(e, "device").is_some_and(|d| devs.contains(&d)))
                .filter_map(|e| crate::covered::source_subvol(&self.layout.v, e))
                .collect();
            let backed = |p: &str| !unbacked(p, &mounts, &others) || read.contains(p);
            let empty: Vec<String> = subs
                .iter()
                .filter(|x| !backed(&x.path))
                .filter(|x| {
                    let inner = format!("{}/", x.path);
                    !subs
                        .iter()
                        .any(|y| y.path.starts_with(&inner) && backed(&y.path))
                })
                .filter(|x| !unmounted.iter().any(|u| u.subvol == x.path))
                .map(
                    |x| match crate::load::shared::hidden(&mounts, &others, &x.path) {
                        Some(h) => format!(
                            "{} (at {}, covered by the mount at {})",
                            x.path, h.path, h.by
                        ),
                        None => x.path.clone(),
                    },
                )
                .collect();
            if !empty.is_empty() {
                let (s_, verb, its, it) = if empty.len() == 1 {
                    ("", "is", "its", "it")
                } else {
                    ("s", "are", "their", "them")
                };
                self.notes.push(format!(
                    "btrfs {uuid}: {} subvolume{s_} {verb} made empty, the backup having none of {its} files (mounted nowhere, and no mount of the backup's shows {it}): {}",
                    empty.len(),
                    empty.join(", ")
                ));
            }
            // Booted into a nobara-updater recovery root: it is restored,
            // and only its own entry boots it; the system's other entries
            // name its usual root, which the backup has none of.
            if let Some(job) = mounts.iter().filter(|m| m.target == "/").find_map(|m| {
                nobara_job_path(&m.subvol)
                    .filter(|(_, name)| *name == "root")
                    .map(|(job, _)| job.to_string())
            }) {
                let others_empty = if empty.is_empty() {
                    String::new()
                } else {
                    format!(
                        "; an entry whose root is one made empty ({}) boots an empty root",
                        empty.join(", ")
                    )
                };
                self.notes.push(format!(
                    "btrfs {uuid}: the source ran from nobara-updater's recovery root .nobara-updater/{job}/root (at /), restored there: its entry nobara-recovery-{job} boots it{others_empty}"
                ));
            }
            // The IDs that a line of fstab or a boot entry goes by.
            let line = |x: &Sub| Some((x.id?, self.line_by_id(&devs, x.id?)?));
            let line_ids: BTreeSet<u64> = all.iter().filter_map(line).map(|(id, _)| id).collect();
            let by_id = all.iter().filter_map(|x| Some((x.path.clone(), line(x)?.1)));
            let by_id: BTreeMap<String, (String, bool)> = by_id.collect();
            // Where the tree isn't fstab's, the mounts here aren't the system's.
            let mut plan = if self.fstab_tree() {
                let facts = crate::load::shared::Facts {
                    all: &all,
                    is_needed: &|at| super::elsewhere::for_the_boot(&self.layout.v, at),
                    not_held: &|m| self.not_held(&devs, m),
                    is_part: &|x| self.may_be_part(&devs, x),
                    needs_id: &|x| self.needs_id(&fs, &devs, x),
                    line_ids: &line_ids,
                };
                crate::load::shared::plan_mounted(&subs, &mounts, &others, &facts)
            } else {
                crate::load::shared::plan_among(&subs, &mounts, &others, &line_ids)
            };
            let moved = plan.shared.iter().filter(|x| x.id != Some(x.new_id));
            let moved = moved.filter_map(|x| Some((x.id?, &x.path, by_id.get(&x.path)?)));
            let moved = moved.map(|(id, path, (what, stops))| {
                let how = snapshots::by_name(path, id, stops.then(|| self.fstab()).as_deref());
                format!("{what} goes by the ID {id} of {path}, which that can't have here, and so finds nothing to mount; {how}")
            });
            let moved: Vec<String> = moved.collect();
            plan.notes.extend(moved);
            // (Not where the backup has other files at its own mount:
            // load/elsewhere.rs.)
            plan.aliases.retain(|a| !self.has_its_own(a));
            plan.alias_mounts.retain(|(a, _)| !self.has_its_own(a));
            if share {
                self.notes
                    .extend(plan.notes.iter().map(|n| format!("btrfs {uuid}: {n}")));
                if self.opts.repo.is_none() && !plan.shared.is_empty() {
                    let list: Vec<&str> = plan.shared.iter().map(|x| x.path.as_str()).collect();
                    self.notes.push(format!(
                        "btrfs {uuid}: the snapshots {} are made by the restore stage, with --repo; to restore by hand, give --btrfs-snapshots copy (format then makes them, for a restore in full)",
                        list.join(", ")
                    ));
                }
            } else {
                plan.shared.clear();
                plan.filled.clear();
            }
            if self.opts.repo.is_none() {
                for a in &plan.aliases {
                    self.notes.push(format!("btrfs {uuid}: {a} is a subvolume mounted elsewhere, seen again there: a restore by hand leaves it out"));
                }
            }
            plan.notes.clear();
            let its = plan.shared.iter().map(|x| &x.path);
            let its = its.chain(plan.filled.iter().map(|f| &f.path));
            let files = its.map(|p| {
                let dir = p.rsplit_once('/').map_or("", |(d, _)| d);
                let files = beside(p).split_whitespace();
                let files = files.filter_map(|f| {
                    crate::load::shared::backup_path(&mounts, &others, &format!("{dir}/{f}"))
                });
                (p.clone(), files.collect())
            });
            plan.beside = files.collect();
            let a_name = crate::load::shared::backup_path(&mounts, &others, "x");
            plan.top_at = a_name.map(|p| p[..p.len() - 1].to_string());
            plan.by_id = by_id;
            plan.needed = needed;
            plan.unfinished = snapshots::free_prefix(all.iter().map(|x| x.path.as_str()));
            self.btrfs.insert(uuid, plan);
        }
    }

    /// The lines of fstab that mount a btrfs on DEVS.
    fn btrfs_lines<'v>(&'v self, devs: &'v [String]) -> impl Iterator<Item = &'v Value> + 'v {
        self.layout
            .arr(&["storage", "fstab"])
            .iter()
            .filter(move |l| {
                may_mount_btrfs(l) && s(l, "resolves_to").is_some_and(|d| devs.contains(&d))
            })
    }

    /// Whether X, a mounted snapshot of the btrfs on DEVS, may be mounted as a
    /// working part of the system.  Not if its line in fstab has `nofail` or
    /// `noauto` (the user, 2026-12-25; X is read-only, or one of Timeshift's).  Nor
    /// where people look at an old state, below /mnt, /media, /run or /tmp: with a
    /// line that needs it, it is live there too (`Plan::needed`), but made again as
    /// a snapshot, which shares more.  Without a line it may be: the dump doesn't
    /// say whether a unit mounted it or somebody by hand.
    fn may_be_part(&self, devs: &[String], x: &crate::load::shared::Own) -> bool {
        let is_aside = ["/mnt", "/media", "/run", "/tmp"]
            .iter()
            .any(|d| crate::load::shared::under_dir(&x.at, d));
        let is_its = |l: &&Value| s(l, "file").is_some_and(|f| crate::covered::trim(&f) == x.at);
        let mut its = self.btrfs_lines(devs).filter(is_its).peekable();
        !is_aside && (its.peek().is_none() || its.any(may_stop_the_start))
    }

    /// The restored system's fstab, from here.
    fn fstab(&self) -> String {
        format!("{}/etc/fstab", self.opts.target)
    }

    /// What mounts a subvolume of the btrfs on DEVS by its ID ID: a line of fstab, or a
    /// boot entry that the dump has; and whether it is a line without `nofail` or
    /// `noauto`, which stops the start.
    fn line_by_id(&self, devs: &[String], id: u64) -> Option<(String, bool)> {
        let is_its = |l: &&Value| {
            let o = crate::mounts::unescape(&s(l, "options").unwrap_or_default());
            last_value(&o, "subvolid=").and_then(|i| i.parse().ok()) == Some(id)
        };
        let stops = |l: &&Value| may_stop_the_start(l) && !self.skips(l);
        let mut plain = self.btrfs_lines(devs).filter(is_its).filter(stops);
        let line = plain.next().or_else(|| self.btrfs_lines(devs).find(is_its));
        if let Some((l, file)) = line.and_then(|l| Some((l, s(l, "file")?))) {
            return Some((format!("fstab's line for {file}"), stops(&l)));
        }
        let boot = self.layout.v.get("boot").map(Value::compact);
        let mut after = boot.iter().flat_map(|b| b.split("subvolid=").skip(1));
        let has_id = |t: &str| t.split(|c: char| !c.is_ascii_digit()).next() == Some(&id.to_string());
        after.any(has_id).then(|| ("a boot entry".into(), false))
    }

    /// What goes by the ID ID of a subvolume of the btrfs FS on DEVS: a line of
    /// fstab, the default subvolume, a qgroup's limit or place in another.
    fn goes_by_id(&self, fs: &Value, devs: &[String], id: u64) -> Option<String> {
        if let Some((what, _)) = self.line_by_id(devs, id) {
            return Some(format!("{what} goes by that"));
        }
        if default_subvolume(fs) == id {
            return Some("it is the default subvolume".into());
        }
        let group = format!("0/{id}");
        let groups = fs.get("qgroups").and_then(Value::as_array);
        let is_used = |q: &Value| {
            let parents = q.get("parents").and_then(Value::as_array);
            parents.is_some_and(|p| !p.is_empty())
                || ["max_referenced", "max_exclusive"]
                    .iter()
                    .any(|k| num(q, k).is_some())
        };
        let its = groups.into_iter().flatten();
        let mut its = its.filter(|q| s(q, "qgroupid").as_deref() == Some(&group));
        its.any(is_used)
            .then(|| format!("its qgroup {group} has a limit, or is in another"))
    }

    /// What goes by the ID of the mounted snapshot X, of the btrfs FS on DEVS,
    /// or may.
    fn needs_id(
        &self,
        fs: &Value,
        devs: &[String],
        x: &crate::load::shared::Own,
    ) -> Option<String> {
        let is_its = |l: &Value| s(l, "file").is_some_and(|f| crate::covered::trim(&f) == x.at);
        if let Some(why) = x.id.and_then(|id| self.goes_by_id(fs, devs, id)) {
            return Some(why);
        }
        let has_line = self.btrfs_lines(devs).any(is_its);
        (!has_line).then(|| "what mounted it, no line of fstab, may go by that".into())
    }

    /// The read-only shared snapshots, as paths in the target: made
    /// read-only in the restore stage, which nothing reads after.
    pub(crate) fn ro_shared(&self) -> Vec<String> {
        let t = &self.opts.target;
        self.btrfs
            .values()
            .flat_map(|p| p.shared.iter())
            .flat_map(|x| {
                let me = x.readonly.then(|| format!("{t}{}", x.backup));
                let kids = x
                    .children
                    .iter()
                    .filter(|c| c.readonly && !x.readonly)
                    .map(move |c| format!("{t}{}/{}", x.backup, c.rest));
                me.into_iter().chain(kids)
            })
            .collect()
    }

    /// Every mount the mount stage makes, as a path of the restored system
    /// (`/` for the root).
    fn tree_mount_points(&self) -> Vec<String> {
        self.mount_points
            .iter()
            .filter_map(|d| d.strip_prefix(self.opts.target.as_str()))
            .map(|r| if r.is_empty() { "/".to_string() } else { r.to_string() })
            .collect()
    }

    /// The directories, as paths in the target, that the atimes' listing has
    /// to name because `find` won't come to them (`looped_mount_points`);
    /// those in a read-only shared snapshot are left out with it
    /// (`ro_shared`: no atime can be put back there).
    fn atime_dirs(&self) -> Vec<String> {
        let (t, ro) = (&self.opts.target, self.ro_shared());
        let mount_points = self.tree_mount_points();
        self.btrfs
            .values()
            .flat_map(|p| p.looped_mount_points(&mount_points))
            .map(|p| format!("{t}{p}"))
            .filter(|p| !ro.iter().any(|r| super::shared::under_dir(p, r)))
            .collect()
    }

    /// The kind of `v`, a subvolume of the btrfs `fs`, if it is one of the
    /// snapshots `btrfs_plans` found outside the backup, which aren't made.
    pub(crate) fn not_made_kind(&self, fs: &Value, v: &Value) -> Option<NotMade> {
        let nm = s(fs, "uuid").and_then(|u| self.not_made.get(&u))?;
        let p = s(v, "path")?;
        nm.get(p.trim_start_matches("<FS_TREE>/").trim_start_matches('/'))
            .copied()
    }

    /// The source's IDs of the btrfs `fs`'s snapshots that aren't made,
    /// with their kinds.
    fn not_made_ids(&self, fs: &Value) -> Vec<(u64, NotMade)> {
        fs.get("subvolumes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|v| {
                Some((
                    v.get("id").and_then(Value::as_u64)?,
                    self.not_made_kind(fs, v)?,
                ))
            })
            .collect()
    }

    fn datasets(&mut self, out: &mut Vec<Cmd>) {
        let pools: Vec<String> = self
            .layout
            .v
            .at(&["storage", "zfs", "tools", "imported_pools"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|p| s(p, "name"))
            .collect();
        let mut list: Vec<Value> = self
            .layout
            .v
            .at(&["storage", "zfs", "tools", "datasets"])
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        list.sort_by_key(|d| s(d, "name").unwrap_or_default());
        let mut on = OnMark::at(out.len());
        for ds in list {
            let name = s(&ds, "name").unwrap_or_default();
            on.next(
                out,
                self.pool_disks(name.split('/').next().unwrap_or_default()),
            );
            if pools.contains(&name) || self.datasets.contains(&self.zname(&name)) {
                continue; // the root dataset came with zpool create; zvols with assemble
            }
            self.make_dataset(&ds, out);
        }
        on.done(out);
        for p in self
            .layout
            .v
            .at(&["storage", "zfs", "tools", "imported_pools"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let (Some(n), Some(b)) = (
                s(p, "name"),
                p.at(&["properties", "bootfs"])
                    .and_then(Value::as_str)
                    .filter(|b| *b != "-"),
            ) {
                let b = self.bootfs_made(&n, b);
                out.push(
                    Cmd::new(&[
                        "zpool",
                        "set",
                        &format!("bootfs={}", self.zname(&b)),
                        &self.zname(&n),
                    ])
                    .made_on(self.pool_disks(&n)),
                );
            }
        }
        self.clone_notes();
        self.illumos_be_notes();
        self.unbacked_bootfs_note();
        self.unmounted_note();
    }

    /// The datasets the dump found unmounted, so a backup has no source for
    /// them, that held more than 1 MiB (freebsd-bs1's `check_coverage`
    /// threshold, which empty containers stay under): made empty, said
    /// (audit zfs-8), as a locked boot environment is by the dump.  Only
    /// where the dump lists its backup sources (older ones don't) and has
    /// none for the dataset.
    fn unmounted_note(&mut self) {
        let Some(sources) = self
            .layout
            .v
            .at(&["storage", "backup_sources"])
            .and_then(Value::as_array)
        else {
            return;
        };
        let backed: Vec<String> = sources.iter().filter_map(|b| s(b, "source")).collect();
        let empty: Vec<String> = self
            .layout
            .arr(&["storage", "zfs", "tools", "datasets"])
            .iter()
            .filter(|d| {
                s(d, "type").as_deref() == Some("filesystem")
                    && s(d, "mounted").as_deref() == Some("no")
                    && num(d, "referenced").is_some_and(|r| r > 1 << 20)
                    && s(d, "name").is_some_and(|n| !backed.contains(&n))
            })
            .filter_map(|d| {
                Some(format!(
                    "{} ({})",
                    s(d, "name")?,
                    crate::report::human(num(d, "referenced")?)
                ))
            })
            .collect();
        if empty.is_empty() {
            return;
        }
        let (shown, more) = empty.split_at(empty.len().min(10));
        self.notes.push(format!(
            "ZFS datasets that weren't mounted when the dump was made, so the backup has none of their files: {}{}; they are made empty (mount them, or load their keys, and dump and back up again to have them)",
            shown.join(", "),
            if more.is_empty() {
                String::new()
            } else {
                format!(" and {} more", more.len())
            }
        ));
    }

    fn make_dataset(&mut self, ds: &Value, out: &mut Vec<Cmd>) {
        let ds = ds.clone();
        let name = s(&ds, "name").unwrap_or_default();
        // A clone keeps its origin's key, so its encryption root can be a
        // dataset that is neither it nor a parent of it (audit zfs-2).
        // Made as it is made here, it would be unencrypted and its files
        // restored in clear: refused.
        if let Some(root) = s(&ds, "encryptionroot").filter(|r| {
            !r.is_empty()
                && r != "-"
                && *r != name
                && !name.starts_with(&format!("{r}/"))
                && s(&ds, "encryption").map_or(true, |e| e != "off")
        }) {
            let origin = s(&ds, "origin")
                .filter(|o| o != "-")
                .map(|o| format!(" (a clone of {o})"))
                .unwrap_or_default();
            self.problem_once(format!("ZFS dataset {name}{origin} is encrypted with the key of {root}, which is neither it nor one of its parents: load can't make it so, and made otherwise it would be unencrypted, its files restored in clear; on the source, copy its files into a dataset that isn't a clone, under an encryption root that is it or one of its parents, then dump and back up again"));
        }
        self.new_key(&ds, out);
        {
            // -u (don't mount) is for filesystems; zfs refuses it for a volume.
            let mut a = vec!["zfs".to_string(), "create".into()];
            if s(&ds, "type").as_deref() == Some("volume") {
                // Sparse on the source (`zfs create -s`): no refreservation
                // set or received, where a thick one has it (audit cmds-6,
                // zfs-4).  Without -s, zfs reserves the whole volume, which
                // a pool that held it sparse may not have room for.
                if ds
                    .get("properties")
                    .and_then(Value::as_object)
                    .is_some_and(|p| {
                        // (None at all: `zfs get` failed at dump, so unknown.)
                        !p.is_empty() && !p.iter().any(|(k, _)| k == "refreservation")
                    })
                {
                    a.push("-s".into());
                }
                a.extend(["-V".into(), num(&ds, "volsize").unwrap_or(0).to_string()]);
                let pve = if self
                    .layout
                    .str_at(&["boot", "packages", "pve-manager"])
                    .is_some()
                {
                    "; Proxmox: VM disks are vzdump's or Proxmox Backup Server's to back up"
                } else {
                    ""
                };
                self.notes.push(format!(
                    "ZFS volume {name}: made empty; archivers back up files, not zvols{pve}"
                ));
            } else if self.fam != Some(crate::other::Family::Illumos) {
                a.push("-u".into());
            }
            for (k, v) in self.ds_props(&ds, false) {
                if k == "volsize" {
                    continue;
                }
                a.push("-o".into());
                a.push(format!("{k}={v}"));
            }
            let here = self.zname(&name);
            a.push(here.clone());
            // (volmode=none: no device node, nothing to wait for.)
            let node = !a.iter().any(|x| x == "volmode=none");
            out.push(Cmd {
                argv: a,
                ..Cmd::default()
            });
            if s(&ds, "type").as_deref() == Some("volume")
                && node
                && self.fam.map_or(true, super::super::other::Family::on_linux)
            {
                out.push(zvol_wait(&here));
            }
            // illumos' zfs create has no -u: what it mounted, unmounted
            // (mount mounts every dataset in order).
            if self.fam == Some(crate::other::Family::Illumos)
                && s(&ds, "type").as_deref() != Some("volume")
            {
                let qhere = shell_quote(&here);
                out.push(Cmd::new(&["sh", "-c", &format!("[ \"$(zfs get -H -o value mounted {qhere})\" != yes ] || zfs unmount {qhere}")]));
            }
            self.datasets.push(here);
        }
    }
}

impl Builder<'_> {
    /// A dataset's name here: its pool's in-core name when that differs
    /// (`Mapping::pool_names`).
    pub(crate) fn zname(&self, ds: &str) -> String {
        let (pool, rest) = match ds.split_once('/') {
            Some((p, r)) => (p, Some(r)),
            None => (ds, None),
        };
        match self
            .names
            .mapping
            .pool_names
            .iter()
            .find(|(s, _)| s == pool)
        {
            Some((_, h)) => rest.map_or_else(|| h.clone(), |r| format!("{h}/{r}")),
            None => ds.to_string(),
        }
    }
}

/// The start of a script run in the restored system's chroot that labels
/// with its `SELinux` policy: it exits 0 unless `SELinux` is enabled there, and
/// has setfiles and the policy's `file_contexts`, which it leaves in $f.
const SELINUX_SETFILES_GATE: &str = "[ -f /etc/selinux/config ] || exit 0; . /etc/selinux/config; [ \"${SELINUX:-disabled}\" != disabled ] || exit 0; f=/etc/selinux/${SELINUXTYPE:-targeted}/contexts/files/file_contexts; [ -f \"$f\" ] && command -v setfiles >/dev/null || exit 0; ";

// ---- mount, restore -----------------------------------------------------

/// fstab's options for the mount stage's own mounts: without those that
/// only matter at the restored system's own boot, and without `ro`, since
/// the restore writes into every mount (ostree's fstab mounts / ro).
pub(crate) fn mount_options(o: &str) -> String {
    let (all, _) = split_options(o);
    let keep: Vec<&str> = all
        .into_iter()
        .filter(|x| !x.is_empty())
        .filter(|x| {
            !matches!(
                *x,
                "defaults"
                    | "noauto"
                    | "auto"
                    | "nofail"
                    | "_netdev"
                    | "user"
                    | "users"
                    | "owner"
                    | "sw"
                    | "ro"
            )
        })
        // util-linux's ro=vfs (or ro=fs): read-only too (MicroOS's /).
        .filter(|x| !x.starts_with("ro="))
        // libmount's userspace-only options: x-* (kept in utab) and X-*
        // (not even there; Nobara's X-fstrim.notrim), never the kernel's.
        .filter(|x| !x.starts_with("x-") && !x.starts_with("X-") && !x.starts_with("comment="))
        .collect();
    if keep.is_empty() {
        "defaults".to_string()
    } else {
        keep.join(",")
    }
}

/// The options of `o` that change what a mount shows (util-linux 2.39's
/// `X-mount.subdir=`, a subdirectory of the filesystem, and
/// `X-mount.idmap=`, an ID-mapped view; `x-` spelled too): libmount's own,
/// which `mount_options` drops with every other `X-*`/`x-*`.  Mounted
/// without them, the restore would put the files at the filesystem's
/// root, or with the unmapped owners: a problem (`Builder::mount`).
pub(crate) fn view_options(o: &str) -> Vec<&str> {
    let (all, _) = split_options(o);
    all.into_iter()
        .filter(|x| {
            let k = x.split_once('=').map_or(*x, |(k, _)| k);
            matches!(
                k,
                "X-mount.subdir" | "x-mount.subdir" | "X-mount.idmap" | "x-mount.idmap"
            )
        })
        .collect()
}

/// The option a FAT filesystem's mount for the restore needs so that the
/// files load writes onto it (the restore's, and the boot stage's, which
/// writes through the same mount) get the stamps the source's had on disk.
/// FAT keeps local time, and Linux's vfat converts with the mount's
/// tz=UTC or `time_offset`= (minutes east of UTC), else with the kernel's
/// `sys_tz`: on the source `hwclock --systz` may have set that (Artix's
/// dinit does at every boot: Europe/Paris in winter is `tz_minuteswest`
/// -60, so `time_offset=60`), where the rescue's is 0.  `opts` is the
/// mount's own option list (it already says, if it names either);
/// `source` the source's running mount's options, whose `tz=/time_offset`=
/// is reproduced (fstab may not have had it); else the dump's `sys_tz`
/// (`storage.sys_tz_minuteswest)`: `time_offset`= when it isn't 0, tz=UTC
/// when it is (so a rescue whose own `sys_tz` isn't 0, live media that ran
/// hwclock --systz, doesn't shift the stamps).  None: nothing to add (an
/// older dump without `sys_tz`: the rescue's own, 0 on our images).
pub(crate) fn fat_time_option(
    opts: &str,
    source: Option<&str>,
    sys_tz_minuteswest: Option<i64>,
) -> Option<String> {
    let named = |o: &str| {
        o.split(',')
            .find(|x| x.starts_with("tz=") || x.starts_with("time_offset="))
            .map(str::to_string)
    };
    if named(opts).is_some() {
        return None;
    }
    if let Some(o) = source.and_then(named) {
        return Some(o);
    }
    // vfat refuses a time_offset beyond a day.
    sys_tz_minuteswest.filter(|m| (-24 * 60..=24 * 60).contains(m)).map(|m| {
        if m == 0 {
            "tz=UTC".to_string()
        } else {
            format!("time_offset={}", -m)
        }
    })
}

impl Builder<'_> {
    /// A Linux vfat/msdos mount of the mount stage (`mount -t TYPE -o OPTS
    /// DEV DIR`, at `at` in the restored system; an fstab `auto` one too
    /// when the source had a vfat/msdos filesystem mounted there) with
    /// `fat_time_option`'s option added, and the plan saying why.
    pub(crate) fn fat_time(&self, at: &str, c: &mut Cmd) {
        if self.fam.is_some()
            || c.argv.len() != 7
            || c.argv[0] != "mount"
            || c.argv[1] != "-t"
            || c.argv[3] != "-o"
            || !matches!(c.argv[2].as_str(), "vfat" | "msdos" | "auto")
        {
            return;
        }
        // KDE Linux's ESP is @system/boot in the tree, /boot on the source.
        let src_at = self.kdelinux_source_at(at);
        let src_at = src_at.as_deref().unwrap_or(at);
        let source: Option<String> = self
            .layout
            .arr(&["storage", "mounts"])
            .iter()
            .find(|m| {
                s(m, "target").as_deref() == Some(src_at)
                    && s(m, "fstype").is_some_and(|t| matches!(t.as_str(), "vfat" | "msdos"))
            })
            .map(|m| {
                format!(
                    "{},{}",
                    s(m, "options").unwrap_or_default(),
                    s(m, "super_options").unwrap_or_default()
                )
            });
        if c.argv[2] == "auto" && source.is_none() {
            return;
        }
        let tz = self
            .layout
            .v
            .at(&["storage", "sys_tz_minuteswest"])
            .and_then(Value::as_i64);
        let Some(add) = fat_time_option(&c.argv[4], source.as_deref(), tz) else {
            return;
        };
        let why = if source
            .as_deref()
            .is_some_and(|o| o.split(',').any(|x| x == add))
        {
            format!(
                "{add}: as the source's {at} was mounted, so FAT's local-time stamps are written as its were"
            )
        } else if add == "tz=UTC" {
            format!(
                "{add}: the source's vfat kept {at}'s FAT local-time stamps as UTC (sys_tz tz_minuteswest 0), whatever the rescue's kernel time zone; the restore and the boot stage write through this mount"
            )
        } else {
            format!(
                "{add}: the source's vfat kept {at}'s FAT local-time stamps by its kernel time zone (sys_tz tz_minuteswest {}), not the rescue's; the restore and the boot stage write through this mount",
                tz.unwrap_or(0)
            )
        };
        c.argv[4] = if c.argv[4] == "defaults" {
            add
        } else {
            format!("{},{add}", c.argv[4])
        };
        c.why = Some(match c.why.take() {
            Some(w) => format!("{w}; {why}"),
            None => why,
        });
    }

    /// The type the mount stage mounts fstab entry E (at FILE, on SRC) with:
    /// fstab's TY, except fstab's `none` on a device that isn't a bind or
    /// a move (openKylin's `UUID=... /data none rw,relatime`), where the
    /// kernel has no file system "none" to mount: the file system the dump
    /// found on SRC, said in a note.  The restored fstab is the source's,
    /// unchanged.
    fn fstab_none_type(&mut self, e: &Value, file: &str, src: &str, ty: String) -> String {
        if ty != "none"
            || s(e, "options")
                .unwrap_or_default()
                .split(',')
                .any(|o| matches!(o, "bind" | "rbind" | "move"))
        {
            return ty;
        }
        let Some(found) = self
            .layout
            .content(src)
            .filter(|c| s(c, "usage").as_deref() == Some("filesystem"))
            .and_then(|c| s(c, "type"))
            .filter(|t| t != "swap" && !t.is_empty())
        else {
            return ty;
        };
        self.notes.push(format!(
            "fstab's {file} has type none on {src}, which isn't a bind: mounted for the restore as {found}, the file system the dump found there; fstab comes back as it was"
        ));
        found
    }

    /// The device (kernel name) the dump's mounts show at FILE, for fstab
    /// entry E of type TY whose spec didn't resolve: the file system itself
    /// (no bind or alias: its root, or the btrfs subvolume E's `subvol=`
    /// names), of TY (or E's `auto`, or one of E's comma list), not ZFS (its
    /// datasets are mounted by name).  None when another line of FSTAB at
    /// FILE resolves (a stale or alternate line beside the one the source
    /// mounted: that one is mounted), or when E names its subvolume by
    /// `subvolid=` only (no id the dump's mounts show).
    /// FreeBSD: where the source had fstab's line E (FILE) mounted, when
    /// that is another path: a mount point below a link, which mount(8)
    /// resolved and `mount -p` shows resolved.  bsdinstall's boot-pool
    /// layout has fstab's /boot/efi, /boot being a link to bootpool/boot,
    /// so the ESP is mounted at /bootpool/boot/efi; mounted at /boot/efi
    /// here, the mount stage's directory would stand where the restore
    /// makes the link (and fail there), and the ESP's files would go
    /// nowhere the restored system has them.  Only the one mount of E's
    /// spec, of its type, a safe path that ends in FILE's last component.
    fn fstab_real_mount_point(&self, e: &Value, file: &str) -> Option<String> {
        if self.fam != Some(crate::other::Family::FreeBsd) {
            return None;
        }
        let (spec, ty) = (s(e, "spec")?, s(e, "type")?);
        let mut at = self
            .layout
            .arr(&["storage", "mounts"])
            .iter()
            .filter(|m| m.get("alias_of").is_none())
            .filter(|m| {
                s(m, "source").as_deref() == Some(spec.as_str())
                    && s(m, "fstype").as_deref() == Some(ty.as_str())
            })
            .filter_map(|m| s(m, "target"));
        let t = at.next()?;
        let last = |p: &str| p.trim_end_matches('/').rsplit('/').next().map(str::to_string);
        (at.next().is_none()
            && t != file
            && safe_target_subpath(&t)
            && t != "/"
            && last(&t) == last(file))
        .then_some(t)
    }

    fn mounted_device_at(
        &self,
        layout: &Layout,
        fstab: &[Value],
        file: &str,
        ty: &str,
        e: &Value,
    ) -> Option<String> {
        if ty == "zfs" {
            return None;
        }
        if fstab.iter().any(|o| {
            !std::ptr::eq(o, e)
                && s(o, "file").as_deref() == Some(file)
                && s(o, "resolves_to").is_some()
        }) {
            return None;
        }
        let opts = crate::mounts::unescape(&s(e, "options").unwrap_or_default());
        let root = match last_value(&opts, "subvol=") {
            Some(v) => format!("/{}", v.trim_start_matches('/')),
            None if last_value(&opts, "subvolid=").is_some() => return None,
            None => "/".to_string(),
        };
        layout
            .arr(&["storage", "mounts"])
            .iter()
            .filter(|m| s(m, "target").as_deref() == Some(file))
            .filter(|m| m.get("alias_of").is_none())
            .filter(|m| {
                let fstype = s(m, "fstype").unwrap_or_default();
                ty == "auto" || ty.split(',').any(|t| t == fstype)
            })
            // The last one mounted there is the one seen.
            .rfind(|m| s(m, "root").as_deref() == Some(root.as_str()))
            .and_then(|m| s(m, "device"))
    }

    /// SRC's filesystem type when the format stage leaves it empty
    /// (`format`'s ntfs and exfat arm: BackOtter makes neither).
    pub(crate) fn left_empty(&self, src: &str) -> Option<String> {
        self.layout
            .content(src)
            .and_then(|c| s(c, "type"))
            .filter(|t| matches!(t.as_str(), "ntfs" | "exfat"))
    }

    /// The mount stage's note for fstab line E (at FILE, of type TY) on
    /// SRC, whose FS `left_empty` gives: not mounted, and what the backup
    /// has under FILE left out of the restore (`left_empty_globs`): put into
    /// the filesystem below, it would be hidden there once the partition
    /// holds a filesystem again, and took that filesystem's space, a Windows
    /// volume bigger than its free space ending the restore on ENOSPC (the
    /// VM's W2); a WARNING when the line would make the restored system's
    /// boot wait for it.  BELOW: a mount point of the restore under FILE,
    /// whose files the backup holds there too: then nothing is left out,
    /// and the files go into the filesystem below, as before.
    fn left_empty_note(
        &mut self,
        e: &Value,
        file: &str,
        ty: &str,
        src: &str,
        fs: &str,
        below: bool,
    ) {
        let opts = s(e, "options").unwrap_or_default();
        let waits = !opts
            .split(',')
            .any(|o| matches!(o, "nofail" | "noauto" | "x-systemd.automount"));
        let mut n = if below {
            format!(
                "fstab's {file} ({ty}) is on {src}, whose {fs} the format stage leaves empty: not mounted for the restore, so what the backup has under {file} is restored into the filesystem below, under that directory, and takes its space"
            )
        } else {
            format!(
                "fstab's {file} ({ty}) is on {src}, whose {fs} the format stage leaves empty: not mounted for the restore, and what the backup has under {file} is left out of the restore (the directory itself restored), so that it neither fills the filesystem below nor lies hidden there; the snapshot keeps it, for a restore by hand once {src} holds a filesystem again"
            )
        };
        if waits {
            n = format!(
                "WARNING: {n}; the line has no nofail, so the restored system's boot can wait for that {fs} and stop (systemd's emergency mode) until the partition is formatted or the line gets nofail"
            );
        }
        self.notes.push(n);
    }

    /// The restore's exclusions for `left_empty_paths`: what the backup has
    /// under each, its directory kept.
    pub(crate) fn left_empty_globs(&self) -> Vec<String> {
        self.left_empty_paths
            .iter()
            .map(|p| {
                format!(
                    "!{}/**",
                    super::shared::glob_literal(p.trim_end_matches('/'))
                )
            })
            .collect()
    }

    /// fstab's line at FILE mounts with the options OPTS, one of `view_options`
    /// among them.
    fn view_problem(&mut self, file: &str, opts: &str) {
        let view = view_options(opts);
        if !view.is_empty() {
            self.problems.push(format!(
                "fstab's {file} mounts with {}: a subdirectory or an ID-mapped view of its filesystem, which the restore's mount doesn't make (mount_options drops libmount's X-* options); the backup's files under {file} would go back at the filesystem's root or with other owners",
                view.join(",")
            ));
        }
    }

    /// Whether SRC, which E, fstab's line at FILE, resolves to, is one of a
    /// thin pool's own devices, which it refuses. A thin pool's own devices
    /// (its data and metadata LVs, its -tpool, the visible pool LV, their
    /// raid1, mirror or cache sub-LVs) show the LV written first into the pool,
    /// and a dump from before the b1 btrfs-thin rerun's fix (audit D2: the sub-
    /// LVs) counted them among the devices a UUID names, so udev's link could
    /// make one fstab's pick: there is no filesystem of its own to mount, and a
    /// mount of it would write into the pool's data under its thin LVs.
    fn pool_own_problem(&mut self, e: &Value, file: &str, src: &str) -> bool {
        if !self.is_pool_own(src) {
            return false;
        }
        let spec = s(e, "spec").unwrap_or_default();
        self.problems.push(format!(
            "fstab's {file} ({spec}) is on {src}, one of a thin pool's own devices, which show only what was written first into the pool and hold no filesystem of their own: nothing can be mounted from it (a dump from an older bko-holt, which counted a thin pool's own devices among those a UUID names; dump again)"
        ));
        true
    }

    fn is_pool_own(&self, dev: &str) -> bool {
        let mut dms = self.layout.arr(&["storage", "dm_devices"]).iter();
        dms.any(|x| {
            x.get_str("name") == Some(dev) && super::layout::thin_pool_own(&self.layout.v, x)
        })
    }

    /// Whether E, fstab's line at FILE, resolves to SRC, a raw volume (EMPTY:
    /// one that comes back empty), though load makes the btrfs it is of, which
    /// it refuses. A dump from before the b1 btrfs-thin rerun's fix took a
    /// mounted btrfs as mounted nowhere (its mount's device number is the
    /// filesystem's own), so of the btrfs on a thin origin and an idle thin
    /// snapshot of it (one UUID) fstab got the snapshot, a raw volume, by
    /// udev's link: what the backup has under FILE would be restored nowhere.
    /// Only that: a btrfs load makes that the source had mounted at FILE (in
    /// its mounts, or a backup source there).  An unmounted filesystem with a
    /// raw clone (an ext4 LV fstab mounts noauto and a dd copy of it the dump
    /// activated) has nothing of the backup under FILE: the note as before. (A
    /// thin pool's own devices, which show the LV written first into the pool,
    /// are no such device.)  Asked before --accept-empty is: that says the
    /// volume may come back empty, not that what the backup has under FILE may
    /// go nowhere. (By the mounts the dump found: `elsewhere::settle` takes
    /// some out.)
    fn raw_clone_problem(&mut self, e: &Value, file: &str, src: &str, empty: bool) -> bool {
        let at = file.trim_end_matches('/');
        let mounted_here = |d: &str| {
            let here = |x: &Value, k: &str| {
                x.get_str("device") == Some(d)
                    && x.get_str(k).is_some_and(|p| p.trim_end_matches('/') == at)
            };
            let has = |list: &str, k: &str| {
                let mut all = self.dumped.arr(&["storage", list]).iter();
                all.any(|x| here(x, k))
            };
            has("mounts", "target") || has("backup_sources", "path")
        };
        let btrfs = |d: &str| {
            let c = self.layout.content(d);
            c.and_then(|c| c.get_str("type")) == Some("btrfs")
        };
        let made: Vec<&str> = e
            .at(&["ambiguous", "devices"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|d| {
                *d != src
                    && !self.is_raw_volume(d)
                    && !self.is_pool_own(d)
                    && btrfs(d)
                    && mounted_here(d)
                    && self.names.dev(d).is_some()
            })
            .collect();
        if made.is_empty() {
            return false;
        }
        let spec = s(e, "spec").unwrap_or_default();
        let how = if empty {
            "that comes back empty (--accept-empty)"
        } else {
            "written back unmounted"
        };
        self.problems.push(format!(
            "fstab's {file} ({spec}) is on {src}, a raw volume {how}, though load makes {}, where the dump found that filesystem too: the backup's files under {file} would be restored nowhere (a dump from an older bko-holt, which didn't take a mounted btrfs as mounted; dump again)",
            made.join(" and ")
        ));
        true
    }

    /// The problems of E, a line of FSTAB at FILE, of type TY, that the restore
    /// doesn't mount, as it goes by what was read where (load/elsewhere.rs): the
    /// restored fstab has it all the same, so what refuses a line that is
    /// mounted refuses this one.  Not one that wouldn't be mounted anyway: of a
    /// device that isn't restored, or noauto and not mounted when the dump was
    /// made.
    fn skipped_line_problems(&mut self, fstab: &[Value], e: &Value, file: &str, ty: &str) {
        let opts = crate::mounts::unescape(&s(e, "options").unwrap_or_default());
        let has = |o: &str| opts.split(',').any(|x| x == o);
        let mounts = self.dumped.arr(&["storage", "mounts"]);
        let was_there = mounts.iter().any(|m| m.get_str("target") == Some(file));
        let named = s(e, "resolves_to");
        let fell_back = named.is_none();
        let src = named.or_else(|| self.mounted_device_at(self.dumped, fstab, file, ty, e));
        let Some(src) = src.filter(|d| !self.unmade.contains(d)) else {
            return;
        };
        if !fell_back && self.pool_own_problem(e, file, &src) || self.names.dev(&src).is_none() {
            return;
        }
        if self.is_raw_volume(&src) {
            let raw = self.raw_dms();
            let its = raw.iter().find(|d| d.get_str("name") == Some(&src));
            let lv = its.and_then(super::rawvol::raw_lv);
            let empty = lv.is_some_and(|f| self.accepted.contains(&f));
            if !fell_back && !self.is_raw_partition(&src) {
                self.raw_clone_problem(e, file, &src, empty);
            }
            return;
        }
        if has("noauto") && !has("x-systemd.automount") && !was_there {
            return;
        }
        self.view_problem(file, &opts);
        self.fstab_type_problem(file, ty, &src);
        self.mount_point_problem(file, &src);
    }

    fn mount(&mut self) -> Vec<Cmd> {
        let target = self.opts.target.clone();
        // (mount point in the restored system, command)
        let mut ms: Vec<(String, Cmd)> = Vec::new();
        let mut out_mkdir: Vec<String> = Vec::new();
        // Ubuntu Core's fstab is the base snap's binds and tmpfs, none of
        // them the backup's tree (load/snapcore.rs mounts that).
        let own_tree = if super::kdelinux::of(&self.layout.v).is_some() {
            Some(("KDE Linux", "the btrfs top level and the ESP"))
        } else if super::gnomeos::of(&self.layout.v).is_some() {
            Some(("GNOME OS", "the root's btrfs top level and the ESP"))
        } else if super::steamos::of(&self.layout.v).is_some() {
            Some(("SteamOS", "its eight partitions"))
        } else if super::zimaos::of(&self.layout.v).is_some() {
            Some(("ZimaOS", "p7 and p8 where ZimaOS mounts them"))
        } else {
            None
        };
        let own_fstab = own_tree.map(|(os, tree)| {
            let files = self
                .layout
                .arr(&["storage", "fstab"])
                .iter()
                .filter(|e| s(e, "type").as_deref() != Some("swap"))
                .filter(|e| !super::steamos::fstab_of_the_eight(&self.layout.v, e))
                .filter_map(|e| s(e, "file").filter(|f| f.starts_with('/')))
                .collect::<Vec<_>>();
            (os, tree, files)
        });
        // KDE Linux's tree is the btrfs top level and the ESP
        // (load/kdelinux.rs), not fstab's: a line the user added is
        // restored with /etc, and mounted by the restored system, but not
        // here (its paths would be the top level's, not @system's).
        // SteamOS's is its eight partitions (load/steamos.rs); fstab's own
        // lines of those (/efi, /esp, /home) are mounted, from the roles.
        if let Some((os, tree, files)) = own_fstab.as_ref().filter(|f| !f.2.is_empty()) {
            self.notes.push(format!(
                "{os}: fstab's {} {} not mounted for the restore: the tree is {tree}; the line comes back with /etc",
                files.join(", "),
                if files.len() == 1 { "is" } else { "are" }
            ));
        }
        let fstab = if super::snapcore::of(&self.layout.v).is_some()
            || super::tinyhat::of(&self.layout.v).is_some()
            || super::puppy::of(&self.layout.v).is_some()
            || super::easyos::of(&self.layout.v).is_some()
            || own_fstab.is_some()
        {
            &[][..]
        } else {
            self.layout.arr(&["storage", "fstab"])
        };
        // (fstab line, file, type, source, filesystem) of the lines on an
        // NTFS or exFAT left empty (`left_empty`), not mounted.
        let mut left_empty: Vec<(Value, String, String, String, String)> = Vec::new();
        for e in fstab {
            let file = s(e, "file").unwrap_or_default();
            let ty = s(e, "type").unwrap_or_default();
            if ty == "swap" || !file.starts_with('/') {
                continue;
            }
            if !safe_target_subpath(&file) {
                self.problems.push(format!(
                    "fstab's {file:?} isn't a safe mount path under the target"
                ));
                continue;
            }
            if super::elsewhere::skips(e) {
                self.skipped_line_problems(fstab, e, &file, &ty);
                continue;
            }
            // FreeBSD: mounted where the source had it, below a link's
            // target (fstab_real_mount_point).
            let file = self.fstab_real_mount_point(e, &file).unwrap_or(file);
            // A spec the dump couldn't resolve (a dump before OG4 H-2's fix
            // took PARTLABEL=data,\040"x" as `data, "x`), for a mount point
            // the source had a device mounted on when it was dumped: that
            // device.  The backup's files under it are that file system's;
            // restored into the one below, the restored system's own mount
            // of it would hide them.  Once (two such lines: the first).
            let fell_back = s(e, "resolves_to").is_none();
            let resolved = s(e, "resolves_to").or_else(|| {
                if ms.iter().any(|(f, _)| *f == file) {
                    return None;
                }
                self.mounted_device_at(self.layout, fstab, &file, &ty, e)
            });
            let Some(src) = resolved else {
                // A legacy ZFS dataset fstab mounts (TrueNAS's boot-pool/grub,
                // perhaps): load/zfs_be.rs's legacy mounts mount it, as the
                // source had it mounted there.
                let legacy_source = ty == "zfs"
                    && self
                        .layout
                        .arr(&["storage", "backup_sources"])
                        .iter()
                        .any(|b| {
                            s(b, "path").as_deref() == Some(file.as_str())
                                && s(b, "source") == s(e, "spec")
                        });
                let stand_in = (file.trim_end_matches('/') == "/boot/efi")
                    .then(|| self.tree_esp_for_boot_efi())
                    .flatten();
                if let Some((dev, _, _)) = stand_in {
                    self.notes.push(format!(
                        "fstab's {file} ({ty}) was on a disk missing from the backup: the ESP copy {dev} has its UUID now, and the boot stage mounts it there, with its own files (the missing disk's aren't in the backup)"
                    ));
                } else if !legacy_source {
                    self.notes.push(format!(
                        "fstab's {file} ({ty}) isn't on the layout's disks; not mounted"
                    ));
                }
                continue;
            };
            let src = crate::other::geli::fstab_src(self.layout, e, src);
            // Nothing recognised there and --accept-empty given: no
            // filesystem to mount (load/unrecognised.rs, which says so).
            if self.unmade.contains(&src) {
                continue;
            }
            if !fell_back && self.pool_own_problem(e, &file, &src) {
                continue;
            }
            let Some(dev) = self.names.dev(&src) else {
                self.notes
                    .push(format!("fstab's {file} is on {src}, which isn't restored"));
                continue;
            };
            // NTFS and exFAT: format leaves the partition empty, so there is
            // nothing to mount, and a mount of it would fail after the
            // disks were written, before the restore (audit r2stacks-2).
            // On a disk this run doesn't partition, a node that holds that
            // filesystem now (the source's own disk in place: a resume, an
            // `--only mount`) is mounted as found, as it always was, and the
            // backup's files under it go back into it
            // (`Mapping::windows_found`).
            let is_unmounted = self.unmounted_kind(e, &file, &src) == Some(false);
            if let Some(fs) = self.left_empty(&src) {
                if self.names.mapping.windows_found.contains(&src) {
                    // (`line_unmounted` says it of one that isn't mounted.)
                    if !is_unmounted {
                        self.notes.push(format!(
                            "fstab's {file} ({ty}) is on {src}, whose {fs} is on {dev} already, which this run doesn't partition: mounted for the restore as found, so what the backup has under {file} is restored into it"
                        ));
                    }
                } else {
                    // Said once the tree's mount points are all known.
                    left_empty.push((e.clone(), file.clone(), ty.clone(), src.clone(), fs));
                    continue;
                }
            }
            // A raw volume that comes back empty (`accepted`): its VG/LV.
            let empty = self
                .raw_dms()
                .iter()
                .find(|d| s(d, "name").as_deref() == Some(&src))
                .and_then(super::rawvol::raw_lv)
                .filter(|f| self.accepted.contains(f));
            // A raw partition (crate::rawpart) has no filesystem until the
            // restore stage writes its image, and is written unmounted.
            if self.is_raw_volume(&src) && !self.is_raw_partition(&src) {
                if !fell_back && self.raw_clone_problem(e, &file, &src, empty.is_some()) {
                    continue;
                }
                if let Some(lv) = empty {
                    self.notes.push(format!(
                        "fstab's {file} is on {src} ({lv}), which comes back empty (--accept-empty): not mounted for the restore; the restored fstab still names it, so make its filesystem, or take that line out, before starting the restored system"
                    ));
                    continue;
                }
                self.notes.push(format!(
                    "fstab's {file} is on {src}, a raw volume: written from its image by the restore stage, not mounted for the restore"
                ));
                continue;
            }
            if self.is_raw_partition(&src) {
                self.notes.push(format!(
                    "fstab's {file} is on {src}, a raw partition: written from its image by the restore stage, not mounted for the restore"
                ));
                continue;
            }
            // A line whose btrfs subvolume was gone, or at whose place nothing
            // was mounted when the source was dumped: the backup has the files
            // of what is below (load/unlisted.rs).
            if self.gone_line(e, &file, &src) || self.line_unmounted(e, &file, &src) {
                // (Whether it is mounted or not, a line that the dump misread
                // is refused.)
                let has = |o: &str| super::unlisted::has_option(e, o);
                if !has("noauto") || has("x-systemd.automount") {
                    let options = s(e, "options").unwrap_or_default();
                    self.view_problem(&file, &crate::mounts::unescape(&options));
                    self.fstab_type_problem(&file, &ty, &src);
                    self.mount_point_problem(&file, &src);
                }
                continue;
            }
            if fell_back {
                let back = if self.is_hidden_at(&file, &src) {
                    String::new()
                } else {
                    format!(", so that the backup's files under {file} go back on it")
                };
                self.notes.push(format!(
                    "fstab's {file} ({}, {ty}) names no device the dump could resolve; mounted from {src}, which the source had mounted there when it was dumped{back}",
                    s(e, "spec").unwrap_or_default()
                ));
            }
            let ty = self.fstab_none_type(e, &file, &src, ty);
            // The options as libmount gives them to the kernel on the
            // source: fstab(5)'s octal escapes decoded (`subvol=@VirtualBox\040VMs`
            // is the subvolume `@VirtualBox VMs`); `mount -o` on a command
            // line decodes nothing (audit records-2).  The dump keeps
            // fstab's spelling, which --reformat writes back.
            let raw = crate::mounts::unescape(&s(e, "options").unwrap_or_default());
            self.view_problem(&file, &raw);
            let mut opts = mount_options(&raw);
            // A transactional-update root names no subvolume: the default,
            // which during a pending update isn't the slot the backup's /
            // holds (load/transactional.rs).
            if let Some(b) = (file == "/" && may_mount_btrfs(e))
                .then(|| super::transactional::booted_root(&self.layout.v))
                .flatten()
            {
                if !opts
                    .split(',')
                    .any(|o| o.starts_with("subvol=") || o.starts_with("subvolid="))
                {
                    opts = if opts == "defaults" {
                        format!("subvol={b}")
                    } else {
                        format!("{opts},subvol={b}")
                    };
                }
            }
            // A HAMMER2 PFS (DragonFly's vbd0s1d@ROOT): the same PFS here.
            let dev =
                match s(e, "spec").and_then(|sp| sp.split_once('@').map(|(_, l)| l.to_string())) {
                    Some(l) if ty == "hammer2" => format!("{dev}@{l}"),
                    _ => dev,
                };
            // What the dump misread (load/misread.rs): a type that is a
            // piece of the mount point (A22), a mount point that isn't
            // UTF-8 (records-7).
            self.fstab_type_problem(&file, &ty, &src);
            self.mount_point_problem(&file, &src);
            let dir = format!("{target}{}", if file == "/" { "" } else { &file });
            // RedoxFS mounts through its FUSE driver (it goes to the
            // background once the tree is up).
            if ty == "redoxfs" {
                // Its daemon would hold load's output pipe open: its own log.
                let (qdev, qdir) = (shell_quote(&dev), shell_quote(&dir));
                let script = format!(
                    "redoxfs {qdev} {qdir} >{RUN_DIR}/redoxfs.log 2>&1 </dev/null; i=0; until mountpoint -q {qdir}; do i=$((i + 1)); [ $i -lt 60 ] || {{ cat {RUN_DIR}/redoxfs.log; exit 1; }}; sleep 1; done"
                );
                ms.push((file.clone(), Cmd::new(&["sh", "-c", &script])));
                out_mkdir.push(dir.clone());
                continue;
            }
            // Haiku's mount takes no option list worth giving.
            if self.fam == Some(crate::other::Family::Haiku) {
                ms.push((file.clone(), Cmd::new(&["mount", "-t", &ty, &dev, &dir])));
                continue;
            }
            // A btrfs whose compression nothing the restore sees gave
            // (btrfs_forces_zstd): written through compress-force=zstd.
            let force = may_mount_btrfs(e)
                && self
                    .btrfs_fs_on(&src)
                    .is_some_and(|fs| self.btrfs_forces_zstd(&fs));
            if force {
                opts = if opts == "defaults" {
                    "compress-force=zstd".to_string()
                } else {
                    format!("{opts},compress-force=zstd")
                };
            }
            // An ext whose superblock says panic (tune2fs -e panic, which
            // format keeps) and whose fstab names no errors=: mounted for
            // the restore with errors=remount-ro, so that an error there (a
            // failing or full target) fails the stage, settle seeing the
            // read-only superblock, instead of panicking the rescue system
            // mid-restore.  A mount option only: the superblock keeps the
            // source's.
            let calm = matches!(ty.as_str(), "ext2" | "ext3" | "ext4")
                && !opts.split(',').any(|o| o.starts_with("errors="))
                && self
                    .layout
                    .content(&src)
                    .and_then(|c| s(c, "errors_behavior"))
                    .is_some_and(|e| e == "panic");
            if calm {
                opts = if opts == "defaults" {
                    "errors=remount-ro".to_string()
                } else {
                    format!("{opts},errors=remount-ro")
                };
            }
            let c = Cmd::new(&["mount", "-t", &ty, "-o", &opts, &dev, &dir]);
            ms.push((
                file.clone(),
                if force {
                    c.why("compress-force=zstd: the source's btrfs is zstd-compressed, and no property or fstab option says so")
                } else if calm {
                    c.why("errors=remount-ro for the restore only: the source's ext superblock says panic on an error (kept), which here would panic the rescue system instead of failing the stage")
                } else {
                    c
                },
            ));
        }
        self.btrfs_fit_problems();
        let bootfs: Vec<String> = self
            .layout
            .v
            .at(&["storage", "zfs", "tools", "imported_pools"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|p| {
                p.at(&["properties", "bootfs"])
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .collect();
        // illumos: what the booted system's root is, and the boot
        // environments that aren't booted (none of either elsewhere).
        let illumos_root = self.illumos_root();
        let other_bes = self.illumos_other_bes();
        // Linux, FreeBSD: the dataset the source had at `/`.  Any other
        // with mountpoint=/ (a BE that isn't the booted one: the bootfs of
        // an activation awaiting its reboot, one mounted elsewhere at dump
        // time) and its descendants are left unmounted: mounted, it would
        // cover the booted one, take its files, and leave the bootfs empty
        // (audit zfs-1).  One restored through its sources is mounted
        // there (`be_mount_cmds`).
        let zfs_root = self.booted_zfs_root();
        let not_root: Vec<String> = match &zfs_root {
            None => Vec::new(),
            Some(r) => self
                .layout
                .arr(&["storage", "zfs", "tools", "datasets"])
                .iter()
                .filter(|d| {
                    s(d, "mountpoint").as_deref() == Some("/")
                        && s(d, "canmount").as_deref() != Some("off")
                })
                .filter_map(|d| s(d, "name"))
                .filter(|n| n != r && !r.starts_with(&format!("{n}/")))
                .collect(),
        };
        for ds in self
            .layout
            .v
            .at(&["storage", "zfs", "tools", "datasets"])
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            let name = s(&ds, "name").unwrap_or_default();
            let mp = s(&ds, "mountpoint").unwrap_or_default();
            let canmount = s(&ds, "canmount").unwrap_or("on".into());
            // A root dataset is canmount=noauto, mounted by the initramfs
            // (root=ZFS=...); it was mounted when the dump was made.
            let was_mounted = s(&ds, "mounted").as_deref() == Some("yes");
            // An inactive boot environment the dump has backup sources for
            // (crate::zfs_be): mounted below, at its sources' paths.
            if self.in_restored_be(&name) {
                continue;
            }
            // An illumos boot environment (POOL/ROOT/NAME, beadm's) that
            // isn't the booted one: not in the backup, so made but not
            // filled (docs/design/openindiana.md, decision 3).
            if self.fam == Some(crate::other::Family::Illumos)
                && s(&ds, "type").as_deref() != Some("volume")
                && (other_bes.iter().any(|b| b.dataset == name)
                    || !bootfs.contains(&name) && !was_mounted)
            {
                if let [_, "ROOT", be] = name.split('/').collect::<Vec<_>>()[..] {
                    self.notes.push(format!("boot environment {be} ({name}) isn't the booted one: it comes back as an empty plain dataset (only the booted BE is restored)"));
                }
            }
            // Whatever it was mounted for then (beadm mount, a backup), or
            // the bootfs of an activation awaiting its reboot: its own
            // mountpoints are the booted one's, `/` and /var, and it would
            // cover them and take their files.
            if other_bes.iter().any(|b| b.holds(&name))
                || (mp == "/" && illumos_root.as_ref().is_some_and(|r| *r != name))
            {
                continue;
            }
            if let Some(top) = not_root
                .iter()
                .find(|n| **n == name || name.starts_with(&format!("{n}/")))
            {
                if mp.starts_with('/')
                    && canmount != "off"
                    && (canmount != "noauto" || was_mounted)
                {
                    self.notes.push(format!(
                        "ZFS: {name} (mountpoint {mp}) isn't mounted for the restore: {top} isn't the booted root ({}), and its mountpoint is the booted one's; it comes back empty",
                        zfs_root.as_deref().unwrap_or_default()
                    ));
                }
                continue;
            }
            if !mp.starts_with('/')
                || canmount == "off"
                || (canmount == "noauto" && !bootfs.contains(&name) && !was_mounted)
            {
                continue;
            }
            // illumos won't mount over a directory that isn't empty (the
            // mount points the datasets' creation left): -O, overlaid.
            if self.fam == Some(crate::other::Family::Illumos) {
                ms.push((mp, Cmd::new(&["zfs", "mount", "-O", &self.zname(&name)])));
            } else {
                ms.push((mp, Cmd::new(&["zfs", "mount", &self.zname(&name)])));
            }
        }
        // A pool's boot dataset with mountpoint=legacy (OmniOS's cloud image:
        // the boot loader and the kernel mount it as /, fstab doesn't): mounted
        // as / with the system's mount, since zfs mount refuses legacy ones.
        if !ms.iter().any(|(p, _)| p == "/") {
            let ds = self
                .layout
                .v
                .at(&["storage", "zfs", "tools", "datasets"])
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let legacy: Vec<String> = ds
                .iter()
                .filter(|d| s(d, "mountpoint").as_deref() == Some("legacy"))
                .filter_map(|d| s(d, "name"))
                .collect();
            // (illumos: the booted one, which needn't be the bootfs.)
            if let Some(name) = legacy
                .iter()
                .find(|n| illumos_root.as_ref() == Some(n))
                .or_else(|| legacy.iter().find(|n| bootfs.contains(n)))
            {
                let fs_flag = if self.fam == Some(crate::other::Family::Illumos) {
                    "-F"
                } else {
                    "-t"
                };
                ms.push((
                    "/".into(),
                    Cmd::new(&["mount", fs_flag, "zfs", &self.zname(name), &target]),
                ));
            }
        }
        // Legacy datasets mounted at a backup source's path on the source
        // (TrueNAS's /boot/grub), and the inactive boot environments at
        // their sources' paths (load/zfs_be.rs).
        let have: Vec<String> = ms.iter().map(|(p, _)| p.clone()).collect();
        let extra = self.legacy_mounts(&have);
        ms.extend(extra);
        let extra = self.be_mount_cmds();
        // (illumos' aren't `mount`s: zfs-mount makes no directory.)
        out_mkdir.extend(extra.iter().map(|(p, _)| format!("{target}{p}")));
        ms.extend(extra);
        // ABRoot (load/abroot.rs): the init LV, the other root and /var,
        // which no fstab line mounts.
        if let Some(a) = super::abroot::of(&self.layout.v) {
            let have: Vec<String> = ms.iter().map(|(p, _)| p.clone()).collect();
            let extra = self.abroot_mounts(&a.clone(), &have);
            ms.extend(extra);
        }
        // KDE Linux (load/kdelinux.rs): no fstab; the btrfs top level at /
        // and the ESP at @system/boot, the backup's tree.
        if let Some(k) = super::kdelinux::of(&self.layout.v) {
            let extra = self.kdelinux_mounts(&k.clone());
            ms.extend(extra);
        }
        // GNOME OS (load/gnomeos.rs): no fstab; the root's btrfs top level
        // at / and the ESP where gpt-auto had it, the backup's tree.
        if let Some(g) = super::gnomeos::of(&self.layout.v) {
            let extra = self.gnomeos_mounts(&g.clone());
            ms.extend(extra);
        }
        // SteamOS (load/steamos.rs): not fstab's; its eight partitions, the
        // other slot as a chroot at /var/mnt.
        if let Some(st) = super::steamos::of(&self.layout.v) {
            let extra = self.steamos_mounts(&st.clone());
            ms.extend(extra);
        }
        // Ubuntu Core (load/snapcore.rs): the four partitions at
        // snap-bootstrap's mount points; it has no fstab and no `/`.
        let snapcore = super::snapcore::of(&self.layout.v).cloned();
        if let Some(sc) = &snapcore {
            let extra = self.snapcore_mounts(sc);
            ms.extend(extra);
        }
        // Tiny Hat (load/tinyhat.rs): the ESP, TINYHAT and THDATA at the
        // backup's tree; it has no fstab and no `/` either.
        let tinyhat = super::tinyhat::of(&self.layout.v).cloned();
        if let Some(th) = &tinyhat {
            let extra = self.tinyhat_mounts(th);
            ms.extend(extra);
        }
        // Puppy (load/puppy.rs): the frugal install's ext4 and the ESP at
        // the backup's tree; its fstab is empty and there is no `/`.
        let puppy = super::puppy::of(&self.layout.v).cloned();
        if let Some(pp) = &puppy {
            let extra = self.puppy_mounts(pp);
            ms.extend(extra);
        }
        // ZimaOS (load/zimaos.rs): p7 (live) and p8 at the backup's tree;
        // no fstab of its own here, and no `/` (a slot's squashfs, raw).
        if let Some(z) = super::zimaos::of(&self.layout.v).cloned() {
            let extra = self.zimaos_mounts(&z);
            ms.extend(extra);
        }
        // EasyOS (load/easyos.rs): the working partition and the FAT at the
        // backup's tree; no fstab of its own and no `/`.
        let easyos = super::easyos::of(&self.layout.v).cloned();
        if let Some(e) = &easyos {
            let extra = self.easyos_mounts(e);
            ms.extend(extra);
        }
        // Solus: the ESP at /boot, which fstab leaves out
        // (docs/design/solus.md): the restore puts its files back on it.
        if self.solus_cbm() && !ms.iter().any(|(p, _)| p == "/boot") {
            let extra = self.solus_esp_mount();
            ms.extend(extra);
        }
        // The ESPs the installed system never mounts (load/espdir.rs,
        // docs/design/stick-stacks.md D9): those a stick backup has under
        // /run/bko-esp, and gpt-auto's at /efi or /boot, which no fstab
        // line mounts.  Not where the system's own module has the tree.
        if own_fstab.is_none()
            && snapcore.is_none()
            && tinyhat.is_none()
            && puppy.is_none()
            && easyos.is_none()
        {
            let extra = self.tree_esp_mounts();
            ms.extend(extra);
            let have: Vec<String> = ms.iter().map(|(p, _)| p.clone()).collect();
            let extra = self.gpt_auto_esp_mounts(&have);
            ms.extend(extra);
        }
        // What the source had mounted where no fstab line mounts anything,
        // on a filesystem load makes again (load/unlisted.rs): mounted
        // there, so that its files go back on it.
        self.unlisted_mounts(&mut ms);
        self.mount_hidden_esps(&mut ms);
        // The NTFS and exFAT lines not mounted: what the backup has under
        // them left out of the restore, unless a mount point of the tree is
        // below one (its files are there in the backup too).
        for (_, file, ..) in &left_empty {
            let under = format!("{}/", file.trim_end_matches('/'));
            if !ms.iter().any(|(p, _)| p.starts_with(&under)) {
                self.left_empty_paths.push(file.clone());
            }
        }
        self.leave_seconds_out(&ms);
        self.moved_notes(&ms);
        self.line_notes(&ms);
        self.over_notes(&ms);
        ms.sort_by(|a, b| {
            let depth = |p: &str| if p == "/" { 0 } else { p.matches('/').count() };
            depth(&a.0).cmp(&depth(&b.0)).then(a.0.cmp(&b.0))
        });
        self.covered_notes(&ms);
        for (e, file, ty, src, fs) in left_empty {
            let below = !self.left_empty_paths.contains(&file);
            self.left_empty_note(&e, &file, &ty, &src, &fs, below);
        }
        if !ms.iter().any(|(p, _)| p == "/")
            && snapcore.is_none()
            && tinyhat.is_none()
            && puppy.is_none()
            && super::zimaos::of(&self.layout.v).is_none()
            && easyos.is_none()
        {
            self.problems
                .push("nothing in fstab or the ZFS datasets mounts /".into());
        }
        self.last.mounts.clone_from(&ms);
        // openKylin's mount points the physical root lacks (load/ostree.rs).
        let absent = if self.fam.is_none() {
            super::ostree::absent_mount_points(self.layout)
        } else {
            Vec::new()
        };
        let mut out = Vec::new();
        for (p, mut c) in ms {
            let dir = if p == "/" {
                target.clone()
            } else {
                format!("{target}{p}")
            };
            self.fat_time(&p, &mut c);
            self.mount_points.push(dir.clone());
            if c.argv[0] == "mount" && absent.contains(&p) {
                out.extend(self.ostree_absent_mount_cmds(&p, &dir, c));
                continue;
            }
            if c.argv[0] == "mount" || out_mkdir.contains(&dir) {
                out.push(Cmd::new(&["mkdir", "-p", &dir]));
            }
            match self.mount_if_made(&p, &c) {
                Some(if_made) => {
                    out.push(if_made);
                    self.mounted_later.push((dir.clone(), c));
                }
                None => out.push(c),
            }
            for d in self.moved_dirs.iter().filter(|d| d.on == p) {
                out.push(Cmd::new(&["mkdir", "-p", &format!("{target}{}", d.at)]).why("the place of a filesystem that was hidden there: the backup may have only what was seen there, not this directory"));
            }
            // Tiny Hat's TINYHAT: no reserve on this mount (load/tinyhat.rs).
            if tinyhat.is_some() && p == crate::tinyhat::BOOT_AT {
                out.push(super::tinyhat::no_reserve(&dir));
            }
            // EasyOS: mke2fs's lost+found, where the source had none.
            if let Some(c) = easyos.as_ref().and_then(|e| self.easyos_lost_found(e, &p)) {
                out.push(c);
            }
        }
        out
    }

    fn restore(&mut self) -> Vec<Cmd> {
        self.last.globs = self.tree_globs(&self.last.mounts);
        let Some(repo) = &self.opts.repo else {
            let mut v = vec![Cmd::note(format!(
                "no --repo: restore the backup into {} yourself, leaving out {} (the backup tool's own files: the machine's system.json, the disk opener's document and any kept LUKS2 headers' copies, key material), then run `bko-holt load ... --only boot`",
                self.opts.target,
                crate::luksfetch::BKO_DIR
            ))];
            v.extend(self.be_by_hand_note());
            v.extend(self.thin_by_hand_note());
            v.extend(self.rawpart_by_hand_note());
            v.extend(self.root_meta_by_hand_note());
            v.extend(
                self.puppy_restore_globs()
                    .iter()
                    .map(|g| Cmd::note(format!("Puppy: leave out {} too (its save folder's work/ restored empty: overlayfs's scratch)", g.trim_start_matches('!')))),
            );
            v.extend(self.zimaos_restore_globs().iter().map(|g| {
                Cmd::note(format!(
                    "ZimaOS: leave out {} too (p7's work_etc restored empty: overlayfs's scratch)",
                    g.trim_start_matches('!')
                ))
            }));
            v.extend(
                self.easyos_restore_globs()
                    .iter()
                    .map(|g| Cmd::note(format!("EasyOS: leave out {} too (its .session/tempwork restored empty: overlayfs's work directory)", g.trim_start_matches('!')))),
            );
            // A filesystem mounted at two paths (load/unlisted.rs): its
            // files restored at the one that holds them.
            let twice = self.unlisted_globs.iter();
            v.extend(twice.filter(|g| g.starts_with('!') || g.ends_with("/**")).map(|g| {
                Cmd::note(match g.strip_prefix('!') {
                    Some(g) => format!("leave out {g} too (a filesystem mounted at two paths, its files restored at the other: the plan's notes say which)"),
                    None => format!("but restore {g} (it isn't what that filesystem has at the other)"),
                })
            }));
            // What the backup has where one was hidden (load/elsewhere.rs).
            let moved = self.moved_globs.iter().filter(|g| g.ends_with("/**"));
            v.extend(moved.map(|g| {
                Cmd::note(match g.strip_prefix('!') {
                    Some(g) => format!("leave out {g} too (a filesystem was hidden there, whose files are restored at another place: the plan's notes say which)"),
                    None => format!("but restore {g} (what was mounted there goes back onto that)"),
                })
            }));
            return v;
        };
        // rustic-bko's empty profile (archprofile.rs), in every archiver
        // command of the stage: the restore, the shared snapshots', the raw
        // volumes' and partitions' dumps.
        let profile = super::archprofile::args(&self.opts.archiver);
        let mut a = vec![self.opts.archiver.clone()];
        a.extend(profile.iter().cloned());
        // An sftp repository is rustic-bko's opendal:sftp, its address and
        // key in variables every archiver step of the stage runs with
        // (crate::sftp, `with_repo_env`).  --repo-file's is in no argument:
        // the variable that names the file (crate::repofile).
        let (repo_args, mut repo_env) = crate::repofile::args(
            &self.opts.archiver,
            "--repository",
            repo,
            self.opts.repo_file.as_deref(),
            self.opts.ssh_key.as_deref(),
        );
        // The archiver's thread cap (archcap.rs, --archiver-threads): its
        // variables in every archiver step too; nothing without one.
        repo_env.extend(super::archcap::env(self.opts.archiver_threads));
        a.extend(repo_args);
        if let Some(p) = &self.opts.password_file {
            a.extend(["--password-file".into(), p.clone()]);
        }
        // The raw volumes' dumps (rawvol.rs) write the image on standard
        // output, so they never take --json-progress: their prefix keeps
        // --no-progress.  The restores do under --json (holt-json.md, "What
        // differs under --json" 1): rustic-bko's status lines for the
        // events' progress, once a second.
        let mut dump_prefix = a.clone();
        dump_prefix.push("--no-progress".into());
        if self.opts.json {
            a.extend([
                "--json-progress".into(),
                "--progress-interval".into(),
                "1s".into(),
            ]);
        } else {
            a.push("--no-progress".into());
        }
        let prefix = a.clone();
        a.extend(["restore".into(), "--numeric-id".into()]);
        // Aliases and shared snapshots left out of the main restore, the
        // pools --pools leaves untouched, and with --reformat, a reformatted
        // btrfs's aliases and snapshots.
        let mut globs: Vec<String> = self
            .btrfs
            .values()
            .flat_map(super::shared::Plan::globs)
            .collect();
        // The mount-point directories the aliases show, and what they hold
        // under the mounts, let through again (stick-stacks.md E4: the
        // source's times on openSUSE's /home, /var, ... under / rather than
        // the mount stage's mkdir's; MicroOS's slot's own /var and
        // /usr/local, which only the alias shows), right after the
        // aliases' exclusions, so that what --pools, --reformat and the
        // rest leave out after them stays out.
        let mount_points = self.tree_mount_points();
        let alias_mps: Vec<String> = self
            .btrfs
            .values()
            .flat_map(|p| p.alias_mount_point_globs(&mount_points))
            .collect();
        let alias_mps_any = !alias_mps.is_empty();
        // What the aliases' and shared snapshots' exclusions leave out below
        // those directories stays out, and a directory below that comes
        // through again: each glob after those of the paths above it.
        // Mount points below an alias let through again (Plan::globs), and
        // --reformat's likewise: positive globs too (audit meta-1).
        let mounts_let_through = self.btrfs.values().any(super::shared::Plan::lets_through)
            || self
                .layout
                .arr(&["load_reformat", "restore_globs"])
                .iter()
                .filter_map(Value::as_str)
                .any(|g| !g.starts_with('!'));
        let ordered = super::shared::let_through_in_order(&globs, alias_mps);
        globs.extend(ordered);
        let mut pool_globs = self.left_out_pool_globs();
        let pools_left_out = !pool_globs.is_empty();
        // What the backup has under an NTFS or exFAT left empty and not
        // mounted (`left_empty_note`): with the pools' exclusions, which it
        // is like (a path whose filesystem isn't restored).
        let empty_globs = self.left_empty_globs();
        let windows_left_out = !empty_globs.is_empty();
        pool_globs.extend(empty_globs);
        let reformat_globs: Vec<String> = self
            .layout
            .arr(&["load_reformat", "restore_globs"])
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let raw_globs = self.raw_globs();
        // Puppy (load/puppy.rs): the save folder's work/ restored empty;
        // EasyOS (load/easyos.rs): its .session/tempwork likewise.
        let easyos_globs = self.easyos_restore_globs();
        let easyos_scratch = !easyos_globs.is_empty();
        let mut puppy_globs = self.puppy_restore_globs();
        puppy_globs.extend(easyos_globs);
        // The backup tool's own files in the snapshot, never put in the
        // tree, whatever the layout given says: the copies of the LUKS2
        // headers a dump kept (luksfetch.rs: key material, fetched by
        // `bko-holt luks-headers`) with their directory, left out even when
        // this layout kept none (a stick's copy or a layout given by hand
        // may be another backup's than the snapshot's); the machine's
        // system.json, in every snapshot since open question 15
        // (snaplayout.rs); the opener's document a stick backup of stacked
        // disks keeps beside it (stick-stacks.md E3: a record of the backup,
        // left out even when /.bko-holt is restored); and /.bko-holt with
        // all that is under it when no raw volume is under it
        // (raw_globs leaves the raw partitions' directory out too):
        // the backup tool's staging, not the system's (a glob leaves out
        // the one path it names, `/**` only what is under it; rustic-bko
        // 0.12.0+backotter.4 checked, oq12 review and record-snaplayout.py),
        // so both, as for the headers' directory: a file a later backup run
        // puts there that no glob names comes back otherwise (approved
        // 2026-12-10, stick-backup.md B6).
        // A snapshot without them matches nothing.  When nothing else is
        // left out, they go on the command line (`--glob`), with no glob
        // file to write; else in the glob file with the rest.
        let mut bko_globs: Vec<String> = vec![
            format!("!{}/**", crate::luksfetch::REPO_DIR),
            format!("!{}", crate::luksfetch::REPO_DIR),
            format!("!{}", crate::snaplayout::SYSTEM_PATH),
            format!("!{}", crate::luksfetch::SOURCE_OPEN_PATH),
        ];
        if !self.has_raw_volumes() {
            bko_globs.push(format!("!{}/**", crate::luksfetch::BKO_DIR));
            bko_globs.push(format!("!{}", crate::luksfetch::BKO_DIR));
        }
        let be_globs = self.be_globs();
        let bes = !be_globs.is_empty();
        // A filesystem's second mount point (load/unlisted.rs), and what was
        // seen where one was hidden (load/elsewhere.rs).
        let twice_globs = [&self.unlisted_globs[..], &self.moved_globs].concat();
        let only_twice = !twice_globs.is_empty()
            && globs.is_empty()
            && pool_globs.is_empty()
            && reformat_globs.is_empty()
            && raw_globs.is_empty()
            && puppy_globs.is_empty();
        let only_bko = globs.is_empty()
            && pool_globs.is_empty()
            && reformat_globs.is_empty()
            && raw_globs.is_empty()
            && puppy_globs.is_empty()
            && twice_globs.is_empty();
        let only_puppy = globs.is_empty()
            && pool_globs.is_empty()
            && reformat_globs.is_empty()
            && raw_globs.is_empty()
            && !puppy_globs.is_empty();
        let args_only = only_bko;
        let only_raw = globs.is_empty()
            && pool_globs.is_empty()
            && reformat_globs.is_empty()
            && !raw_globs.is_empty();
        let only_pools = globs.is_empty() && !pool_globs.is_empty() && reformat_globs.is_empty();
        let only_reformat = globs.is_empty() && pool_globs.is_empty();
        let twice_any = !twice_globs.is_empty();
        globs.extend(pool_globs);
        globs.extend(reformat_globs);
        globs.extend(twice_globs);
        debug_assert_eq!(globs, self.last.globs, "load/landing.rs goes by these");
        globs.extend(raw_globs);
        globs.extend(puppy_globs);
        // ZimaOS (load/zimaos.rs), live: p7's work_etc restored empty.
        let zimaos_globs = self.zimaos_restore_globs();
        let zimaos_any = !zimaos_globs.is_empty();
        globs.extend(zimaos_globs);
        globs.extend(bko_globs);
        globs.splice(0..0, be_globs);
        // A glob without `!` lets only what some glob lets through: `**`
        // first, once (illumos' BE globs may have it already).
        let below_moved = self.moved_globs.iter().any(|g| !g.starts_with('!'));
        let below_twice = self.unlisted_globs.iter().any(|g| !g.starts_with('!'));
        if (alias_mps_any || mounts_let_through || below_moved || below_twice)
            && globs.first().is_none_or(|g| g != "**")
        {
            globs.insert(0, "**".into());
        }
        let aliases = self.btrfs.values().any(|p| !p.aliases.is_empty());
        let mut pre = Vec::new();
        // The empty profile, made before the stage's first archiver
        // command (a dry run makes it in exec.rs, which writes no step's
        // file).
        let mut run_dir_made = false;
        if !profile.is_empty() {
            pre.push(Cmd::new(&["mkdir", "-p", "-m", "700", RUN_DIR]));
            pre.push(
                Cmd::write_file(&super::archprofile::path(), String::new()).why("an empty profile for the archiver: rustic-bko reads this one alone, not the machine's (/etc/rustic, root's own), whose hooks and restore options would apply"),
            );
            run_dir_made = true;
        }
        // What the archiver must have: --exact for shared snapshots,
        // --target-metadata where an alias is left out.  The message names
        // 0.11.4+backotter.11: before it, --clone-from into a snapshot inside
        // the subvolume cloned from (CachyOS's and Fedora's @/.snapshots/N)
        // could empty a file there of the snapshot's size.
        let mut need = Vec::new();
        let made = |p: &super::shared::Plan| !p.shared.is_empty() || !p.filled.is_empty();
        if self.btrfs.values().any(made) {
            need.push("--exact");
        }
        if aliases {
            need.push("--target-metadata");
        }
        if !need.is_empty() {
            let arch = shell_quote(&self.opts.archiver);
            let checks: Vec<String> = need
                .iter()
                .map(|f| format!("grep -q -- '{f}' {RUN_DIR}/restore.help"))
                .collect();
            if !run_dir_made {
                pre.push(Cmd::new(&["mkdir", "-p", "-m", "700", RUN_DIR]));
                run_dir_made = true;
            }
            pre.push(
                Cmd::new(&[
                    "sh",
                    "-c",
                    &format!(
                        "{arch} restore --help > {RUN_DIR}/restore.help 2>&1; {} || {{ {} \"{} has no restore {}, which this layout's btrfs needs: use rustic-bko 0.11.4+backotter.11 or newer\" >&2; exit 1; }}",
                        checks.join(" && "),
                        echo_for(&[&self.opts.archiver]),
                        dq_escape(&self.opts.archiver),
                        need.join(" and ")
                    ),
                ])
                .why(format!("the archiver's restore {}, for the btrfs snapshots and aliases", need.join(" and ")))
                // It runs the archiver (holt-json.md: the plan's `archiver`).
                .archiver(),
            );
        }
        // The target's root gets the snapshot's root's metadata (owner,
        // mode, times, extended attributes, ACLs, flags), set last, whatever
        // is in it.  A fresh root (a new file system's, with only mount
        // points below it) got it without the flag; a restore run again on
        // a root it already filled (Go on after a reboot, J14, or Try again
        // after a failed restore) didn't, and kept the times its own writes
        // and listings gave it.  Also where a btrfs alias is left out, whose
        // root the backup holds only so.
        a.push("--target-metadata".into());
        if args_only {
            for g in &globs {
                a.extend(["--glob".into(), g.clone()]);
            }
        } else {
            let file = format!("{RUN_DIR}/restore.globs");
            if !run_dir_made {
                pre.push(Cmd::new(&["mkdir", "-p", "-m", "700", RUN_DIR]));
            }
            let mut bko_why = "the backup tool's own files: the machine's system.json and the disk opener's document (a stick's backup of stacked disks), records of the backup, not of the system, and any copies of LUKS2 headers a dump kept, which `bko-holt luks-headers` fetches for load to write back: key material, kept out of the tree, their directory with them".to_string();
            if bes {
                bko_why.push_str(
                    "; and what the backup has of boot environments that aren't mounted here",
                );
            }
            let why = if only_bko {
                format!("left out of the restore: {bko_why}")
            } else {
                let twice_why = if below_twice {
                    "what a filesystem mounted at two paths has at the one that doesn't hold its files (restored at the other), but not what is mounted below that, nor what the directory under it has"
                } else {
                    "what a filesystem mounted at two paths has at the one that doesn't hold its files (restored at the other)"
                };
                let moved_why = if below_moved {
                    "what the backup has where another mount hid a filesystem, whose files are restored at its other place, but not what is mounted below that again"
                } else {
                    "what the backup has where another mount hid a filesystem, whose files are restored at its other place"
                };
                let twice_why = match (self.unlisted_globs.is_empty(), self.moved_globs.is_empty())
                {
                    (_, true) => twice_why.to_string(),
                    (true, false) => moved_why.to_string(),
                    (false, false) => format!("{twice_why}; and {moved_why}"),
                };
                let only_these = format!("left out of the restore: {twice_why}");
                let base = if only_twice && self.moved_globs.is_empty() && !below_twice {
                    "left out of the restore: what a filesystem mounted at two paths has at the one that doesn't hold its files (restored at the other; this one stays an empty directory)"
                } else if only_twice {
                    &only_these
                } else if only_puppy && easyos_scratch {
                    "left out of the restore: what EasyOS's .session/tempwork has (overlayfs's work directory, which it wants empty at mount; the directory itself restored)"
                } else if only_puppy {
                    "left out of the restore: what Puppy's save folder has in work/ (overlayfs's scratch, which it wants empty at mount; the directory itself restored)"
                } else if only_raw {
                    match (
                        self.has_raw_volumes(),
                        crate::rawpart::of_layout(&self.layout.v).is_empty(),
                    ) {
                        (true, true) => {
                            "left out of the restore: the raw volumes' images, written to their LVs after it"
                        }
                        (true, false) => {
                            "left out of the restore: the raw volumes' and raw partitions' images, written to their LVs and partitions after it"
                        }
                        (false, _) => {
                            "left out of the restore: the raw partitions' images, written to their partitions after it"
                        }
                    }
                } else if only_pools && !windows_left_out {
                    "left out of the restore: the files of the pools --pools leaves untouched"
                } else if only_pools && !pools_left_out {
                    "left out of the restore: the files under the NTFS and exFAT mount points, whose partitions the format stage leaves empty"
                } else if only_pools {
                    "left out of the restore: the files of the pools --pools leaves untouched, and those under the NTFS and exFAT mount points, whose partitions the format stage leaves empty"
                } else if only_reformat {
                    "left out of the restore (--reformat): btrfs subvolumes mounted elsewhere, seen again (aliases), and btrfs snapshots, which the new type can't hold as snapshots"
                } else if alias_mps_any {
                    "left out of the restore: btrfs subvolumes mounted elsewhere, seen again (aliases), but for the mount-point directories they show, with what those hold under the mounts (which the backup holds only there), and the contents of the shared snapshots, made after it"
                } else {
                    "left out of the restore: btrfs subvolumes mounted elsewhere, seen again (aliases), and the contents of the shared snapshots, made after it"
                };
                let below = if mounts_let_through {
                    "; what is mounted below an alias (another filesystem, another subvolume) restored all the same, the backup holding it there"
                } else {
                    ""
                };
                let windows = if windows_left_out && !only_pools {
                    "; the files under the NTFS and exFAT mount points, whose partitions the format stage leaves empty"
                } else {
                    ""
                };
                if twice_any && !only_twice {
                    format!("{base}{below}{windows}; and {twice_why}; and {bko_why}")
                } else {
                    format!("{base}{below}{windows}; and {bko_why}")
                }
            };
            let why = if self.btrfs.values().any(|p| !p.filled.is_empty()) {
                format!("{why}; and what the mounted snapshots have that are filled after it")
            } else {
                why
            };
            let why = if zimaos_any {
                format!(
                    "{why}; and on ZimaOS what p7's work_etc has (overlayfs's scratch, which it wants empty at mount; the directory itself restored)"
                )
            } else {
                why
            };
            pre.push(
                Cmd::write_file(&file, globs.iter().map(|g| format!("{g}\n")).collect()).why(why),
            );
            a.extend(["--glob-file".into(), file]);
        }
        a.extend([self.opts.snapshot.clone(), self.opts.target.clone()]);
        self.note_restore_options(&a);
        // rustic-bko's --strict-exit, as its environment variable: the
        // restore exits 1 when it couldn't set metadata or make a special
        // file, as restic-bko does, where by default it only warns, and this
        // stage would pass.  An archiver that predates the option
        // (0.11.4+backotter.8) ignores the variable; the plan refuses one
        // (plan.rs `archiver_lacks`).
        let env = vec![("RUSTIC_STRICT_EXIT".to_string(), "true".to_string())];
        self.note_restore_options(&["--strict-exit".to_string()]);
        let why = Some(format!(
            "snapshot {} of {}, with BackOtter's restore flags",
            self.opts.snapshot,
            address::shown(repo)
        ));
        if self.fam.is_some() {
            // The boot stage there reads nothing of the restored tree.  The
            // glob file (--pools) is written first there too.
            // (illumos' inactive boot environments, before all.)
            let mut out = self.be_remount_cmds();
            out.extend(pre);
            out.extend(self.msdosfs_roots_spared(Cmd {
                argv: a,
                why,
                env,
                archiver: true,
                ..Cmd::default()
            }));
            out.extend(self.root_meta_cmds());
            return with_repo_env(out, &repo_env, repo);
        }
        // openKylin: the mount points the boot stage takes away, mounted
        // (load/ostree.rs).
        let mut out = self.ostree_absent_guards();
        out.extend(pre);
        out.extend(self.shared_ro_off());
        out.push(Cmd {
            argv: a,
            why,
            env,
            archiver: true,
            ..Cmd::default()
        });
        self.shared_snapshots(&prefix, &mut out);
        // Thin snapshots and raw volumes (load/rawvol.rs), once their
        // origins' content is restored.
        self.thin_restore(&dump_prefix, &mut out);
        // Raw GPT partitions (load/rawvol.rs, crate::rawpart).
        self.rawpart_restore(&dump_prefix, &mut out);
        // The root's own metadata, which a snapshot of / has no node for
        // (load/rootmeta.rs), before the atimes are listed: the boot
        // stage's reads of / move its atime back too.
        out.extend(self.root_meta_cmds());
        // EasyOS: this restore put the running flags back as the snapshot
        // has them, so no times a reset saved before it count
        // (load/easyos.rs, `flags_refs`).
        if let Some(c) = self.easyos_flags_clear() {
            out.push(c);
        }
        out.push(self.atimes_cmd(&self.opts.target, "before"));
        with_repo_env(out, &repo_env, repo)
    }

    /// The restore on a system whose msdosfs (FreeBSD's FAT: the ESP at
    /// /boot/efi) is mounted in the tree: msdosfs refuses every change to
    /// its root directory's owner, mode and times (EINVAL, even to what it
    /// has), which has no directory entry to keep them in, so the archiver's
    /// strict exit fails on those three alone.  Such a root shows what its
    /// mount options give it, the source's as well.  The restore passes when
    /// its only errors are those, and fails as before otherwise.
    fn msdosfs_roots_spared(&self, restore: Cmd) -> Vec<Cmd> {
        let roots: Vec<String> = self
            .layout
            .arr(&["storage", "fstab"])
            .iter()
            .filter(|e| s(e, "type").as_deref() == Some("msdosfs") && s(e, "resolves_to").is_some())
            .filter_map(|e| {
                let f = s(e, "file")?;
                Some(self.fstab_real_mount_point(e, &f).unwrap_or(f))
            })
            .filter(|f| f.starts_with('/') && f != "/")
            .map(|f| f.trim_matches('/').to_string())
            .collect();
        if roots.is_empty() {
            return vec![restore];
        }
        let allowed = format!("{RUN_DIR}/restore.fatroots");
        let lines: String = roots
            .iter()
            .flat_map(|r| {
                [
                    "setting UID/GID failed",
                    "setting User/Group failed",
                    "chmod failed",
                    "setting file times failed",
                ]
                .map(|w| format!("[WARN] restore {r}: {w}.\n"))
            })
            .collect();
        let err = format!("{RUN_DIR}/restore.err");
        let msg = shell_quote(&format!(
            "bko-holt: the restore set no owner, mode or times on the root of {}: msdosfs keeps none there",
            roots
                .iter()
                .map(|r| format!("/{r}"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
        let script = format!(
            "\"$@\" 2>{err}; s=$?; cat {err} >&2; [ $s -eq 1 ] || exit $s; e=$(printf '\\033'); sed -e \"s/$e\\[[0-9;]*m//g\" -e 's/[[:space:]]*$//' {err} > {err}.plain; \
             n=$(sed -n 's/^error: There were \\([0-9][0-9]*\\) errors.*/\\1/p' {err}.plain); k=$(grep -cxF -f {allowed} {err}.plain); \
             [ -n \"$n\" ] && [ \"$n\" = \"$k\" ] || exit 1; echo {msg} >&2"
        );
        let mut argv = vec!["sh".to_string(), "-c".into(), script, "sh".into()];
        argv.extend(restore.argv);
        vec![
            Cmd::new(&["mkdir", "-p", "-m", "700", RUN_DIR]),
            Cmd::write_file(&allowed, lines)
                .why("the restore errors msdosfs's mount roots give, and only those, let pass"),
            Cmd { argv, ..restore },
        ]
    }

    /// The target device of the btrfs UUID (FS its storage.btrfs entry):
    /// the first of its `devices` this load maps, else a leaf whose content
    /// is that btrfs (a dump without the btrfs tools lists no devices), else
    /// a layout problem and None, never an empty device argument.  For
    /// `shared_snapshots`, `boot_tail` and `transactional_boot`, which mount
    /// a btrfs `format` made from its own devices.
    pub(crate) fn btrfs_dev(&mut self, uuid: &str, fs: Option<&Value>) -> Option<String> {
        if let Some(dev) = fs
            .and_then(|f| f.get("devices"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|d| d.as_str().and_then(|n| self.names.dev(n)))
            .next()
        {
            return Some(dev);
        }
        if let Some(dev) = self
            .leaves()
            .into_iter()
            .find(|(_, c)| {
                s(c, "type").as_deref() == Some("btrfs")
                    && s(c, "uuid").is_some_and(|u| u.eq_ignore_ascii_case(uuid))
            })
            .and_then(|(src, _)| self.names.dev(&src))
        {
            return Some(dev);
        }
        self.problem_once(format!("btrfs {uuid}: no target device in this layout"));
        None
    }

    /// The read-only flags an earlier attempt of this stage set on the
    /// shared snapshots (and their children) it made, taken off before the
    /// main restore: that sets the owner, mode and times of each snapshot's
    /// own directory (only what is in it is left out), which a read-only
    /// subvolume refuses (EROFS), and the snapshot's exact restore writes in
    /// it.  The stage sets them again at its end.  Nothing is there on a
    /// first run; this is for Try again and Go on after a reboot (audit
    /// meta-3).  The top level is mounted for it, and unmounted again
    /// whatever happens.
    fn shared_ro_off(&mut self) -> Vec<Cmd> {
        let mut out = Vec::new();
        for fs in self.layout.arr(&["storage", "btrfs"]).to_vec() {
            let uuid = s(&fs, "uuid").unwrap_or_default();
            let Some(plan) = self
                .btrfs
                .get(&uuid)
                .cloned()
                .filter(|p| !p.shared.is_empty() || !p.filled.is_empty())
            else {
                continue;
            };
            let top = btrfs_top(&uuid);
            // (The boot stage sets those of the filled ones.)
            let filled = plan.filled.iter().filter(|f| f.readonly);
            let ro: Vec<String> = plan
                .shared
                .iter()
                .flat_map(|x| {
                    x.children
                        .iter()
                        .filter(|c| c.readonly)
                        .map(|c| c.path.clone())
                        .chain(x.readonly.then(|| x.path.clone()))
                })
                .chain(filled.map(|f| f.path.clone()))
                .map(|p| shell_quote(&format!("{top}/{p}")))
                .collect();
            if ro.is_empty() {
                continue;
            }
            let Some(dev) = self.btrfs_dev(&uuid, Some(&fs)) else {
                continue;
            };
            let qt = shell_quote(&top);
            let script = format!(
                "mkdir -p {qt} && mount -t btrfs -o subvolid=5,noatime {} {qt} || exit; s=0; for d in {}; do if [ -d \"$d\" ] && [ \"$(stat -c %i \"$d\")\" = 256 ]; then btrfs property set -ts \"$d\" ro false || s=1; fi; done; umount {qt} || exit; exit $s",
                shell_quote(&dev),
                ro.join(" ")
            );
            let script = Cmd::sh(&script, &mut out);
            out.push(
                script.why(format!(
                    "btrfs {uuid}: the read-only shared snapshots an earlier attempt of this stage made, writable for the restore again (none on a first run)"
                )),
            );
        }
        out
    }

    /// The long options of ARGV, an archiver `restore`, into
    /// `restore_options`, each once.
    fn note_restore_options(&mut self, argv: &[String]) {
        for a in argv.iter().filter(|a| a.starts_with("--")) {
            if !self.restore_options.contains(a) {
                self.restore_options.push(a.clone());
            }
        }
    }

    /// The mount stage's command for C, the mount at P, where that is a
    /// mounted snapshot's that the restore stage makes: only if it is there,
    /// as after a restart of the rescue system.  Its directory stays empty
    /// till then: the main restore leaves it out.
    fn mount_if_made(&mut self, p: &str, c: &Cmd) -> Option<Cmd> {
        let mut plans = self.btrfs.iter();
        let (uuid, path) =
            plans.find_map(|(u, b)| Some((u.clone(), b.made_later_at(p)?.path.clone())))?;
        let fss = self.layout.arr(&["storage", "btrfs"]).iter();
        let fs = fss
            .clone()
            .find(|f| s(f, "uuid").as_ref() == Some(&uuid))
            .cloned();
        let dev = self.btrfs_dev(&uuid, fs.as_ref())?;
        let mut args = vec![dev, btrfs_top(&uuid), path.clone(), RUN.to_string()];
        args.extend(c.argv.iter().cloned());
        Some(Cmd::script(MOUNT_IF_MADE, &args).why(format!(
            "{path}: made by the restore stage, which mounts it here then; mounted now only if an earlier restore stage made it"
        )))
    }

    /// The step that makes the contents of the snapshot X exact from the backup.
    fn fill(&mut self, prefix: &[String], top: &str, x: &Making<'_>) -> Cmd {
        let restore = ["restore", "--numeric-id", "--exact"];
        self.note_restore_options(&restore.map(str::to_string));
        let (id, src) = snapshot_path(&self.opts.snapshot, x.at);
        let mut args = x.step("fill", top);
        args.extend(["--from".into(), format!("{id}:{src}")]);
        let mut from = String::new();
        if let Some((at, sub)) = x.live {
            self.note_restore_options(&["--clone-from".to_string()]);
            let at = snapshot_path(&self.opts.snapshot, at).1;
            args.extend(["--clone-at".into(), at, "--clone-from".into(), sub.clone()]);
            from = format!(", cloning the files that {sub} has");
            // (A wrong source could be cloned: load/snapshots.rs `compares`.)
            if x.is_mounted || x.is_live {
                args.push("--read-back".into());
                from += ", then read back, unless the archiver compares them itself";
            }
        }
        args.extend(x.in_place.then(|| "--in-place".to_string()));
        args.push(RUN.to_string());
        args.extend(prefix.iter().cloned());
        let mut c = Cmd::new(&args)
            .why(format!(
                "{}: made exact from the backup's {}{from}",
                x.path, x.at
            ))
            .archiver()
            .warns();
        let strict = ("RUSTIC_STRICT_EXIT".to_string(), "true".to_string());
        c.env.push(strict);
        c
    }

    /// Each btrfs's snapshots, once the main restore is done: the mounted ones that
    /// keep their place (`Plan::filled`), which others may be made from, then the
    /// shared ones, in the source's order.  A shared one is made as a snapshot of
    /// its base in the top level, under a temporary name, with what is nested in
    /// it, then made exact from the backup (rustic-bko restore --exact), and only
    /// then put in its place, so that nothing takes one that isn't whole for a
    /// snapshot (load/snapshots.rs).  Then the read-only flags, the default
    /// subvolume if it's one, and quotas; and the mounts of those that have one.
    fn shared_snapshots(&mut self, prefix: &[String], out: &mut Vec<Cmd>) {
        for fs in self.layout.arr(&["storage", "btrfs"]).to_vec() {
            let uuid = s(&fs, "uuid").unwrap_or_default();
            let Some(plan) = self
                .btrfs
                .get(&uuid)
                .cloned()
                .filter(|p| !p.shared.is_empty() || !p.filled.is_empty())
            else {
                continue;
            };
            let Some(dev) = self.btrfs_dev(&uuid, Some(&fs)) else {
                continue;
            };
            let top = btrfs_top(&uuid);
            let mark = LateMarks {
                fs: &uuid,
                live: self.live_shared(&fs, &plan),
                plan: &plan,
            };
            let first = out.len();
            out.push(Cmd::new(&["mkdir", "-p", &top]));
            out.push(
                Cmd::new(&[
                    "mount",
                    "-t",
                    "btrfs",
                    "-o",
                    "subvolid=5,noatime",
                    &dev,
                    &top,
                ])
                .why(format!(
                    "btrfs {uuid}: its shared snapshots (noatime: reading them changes nothing)"
                )),
            );
            // (The temporary names change its times.)
            let times = format!("{RUN_DIR}/times.top");
            out.push(Cmd::new(&["touch", "-r", &top, &times]));
            let opening = first..out.len();
            let all = plan.filled.iter().map(Making::of_filled);
            let all = all.chain(plan.shared.iter().map(Making::of_shared));
            let all: Vec<Making<'_>> = all
                .map(|x| Making {
                    is_live: mark.live.contains(x.path),
                    is_by_id: plan.by_id.contains_key(x.path),
                    prefix: &plan.unfinished,
                    ..x
                })
                .collect();
            for (i, x) in all.iter().enumerate() {
                let from = out.len();
                if let Some(shared) = plan.get(x.path) {
                    self.shared_snapshot(&top, &plan, x, shared, out);
                }
                out.push(self.fill(prefix, &top, x));
                if !x.in_place {
                    out.push(
                        Cmd::new(&x.step("place", &top))
                            .why(format!("{}: whole, so in its place", x.path)),
                    );
                }
                let undo = x.aside(&top, &all, i);
                mark.makes(&mut out[from..], x, undo);
            }
            // Whatever the backup had of them, the system starts.  (A subvolume in one
            // of them can be made only while that isn't read-only.)
            let kids = plan.shared.iter().flat_map(|x| &x.children);
            let its = all.iter().map(|x| (x.path, x.new_id));
            let its = its.chain(kids.map(|c| (c.path.as_str(), c.new_id)));
            let its = its.filter_map(|(p, id)| {
                let line = plan.needed.get(p)?;
                Some([p.to_string(), id.to_string(), line.clone()])
            });
            let its: Vec<String> = its.flatten().collect();
            if !its.is_empty() {
                let mut args = Making::helper("ensure", &top);
                args.extend(its);
                out.push(
                    Cmd::new(&args)
                        .why("fstab mounts these without nofail or noauto: a subvolume is there, an empty one if the backup hasn't got it, or the system wouldn't start"),
                );
            }
            let quota = fs.get("quota_enabled").and_then(Value::as_bool) == Some(true);
            if quota && !plan.shared.is_empty() {
                let from = out.len();
                out.push(
                    Cmd::new(&["btrfs", "subvolume", "sync", &top])
                        .why("what was deleted is gone before quotas are on (no qgroups for it)"),
                );
                mark.set(&mut out[from..], None, Kind::Other);
            }
            // Read-only last: a child (a slot's /etc) is made and filled in
            // its slot first, and a child that is read-only itself comes
            // before its slot.
            for x in &plan.shared {
                let from = out.len();
                let kids = x.children.iter().rev().filter(|c| c.readonly);
                let its = kids.map(|c| &c.path).chain(x.readonly.then_some(&x.path));
                for p in its {
                    let d = format!("{top}/{p}");
                    out.push(Cmd::new(&[
                        "btrfs", "property", "set", "-ts", &d, "ro", "true",
                    ]));
                }
                mark.set(&mut out[from..], Some((&x.path, None)), Kind::ReadOnly);
            }
            if let Some(x) = plan
                .shared
                .iter()
                .find(|x| x.id == Some(default_subvolume(&fs)))
            {
                out.push(Cmd::new(&[
                    "btrfs",
                    "subvolume",
                    "set-default",
                    &format!("{top}/{}", x.path),
                ]));
            }
            // (With none of these, format's are on.)
            if quota && !plan.shared.is_empty() {
                self.btrfs_quota(&fs, &top, &plan, Some(&mark), out);
            }
            for x in all.iter().filter(|x| !x.in_place) {
                let Some((line, stops)) = plan.by_id.get(x.path) else {
                    continue;
                };
                let from = out.len();
                let mut args = Making::helper("id", &top);
                args.extend([x.path.to_string(), x.id.to_string(), line.clone()]);
                args.extend(stops.then(|| ["--fstab".to_string(), self.fstab()]).into_iter().flatten());
                out.push(Cmd::new(&args).why(format!(
                    "{}: whether it has the ID that {line} goes by",
                    x.path
                )));
                mark.set(&mut out[from..], Some((x.path, None)), Kind::Id);
            }
            let from = out.len();
            out.push(Cmd::new(&["touch", "-r", &times, &top]));
            out.push(Cmd::new(&["umount", &top]));
            mark.set(&mut out[from..], None, Kind::Other);
            // Only where nothing the system needs waits for it does the stage
            // go on without the top level.
            if out[opening.end..].iter().all(Cmd::is_late) {
                mark.set(&mut out[opening], None, Kind::Opens);
            }
            for x in plan.shared.iter().filter(|x| x.mounted) {
                let dir = format!("{}{}", self.opts.target, x.backup);
                let mut later = self.mounted_later.iter();
                let Some((_, c)) = later.find(|(d, _)| *d == dir) else {
                    continue;
                };
                let mut args = vec![dir, RUN.to_string()];
                args.extend(c.argv.iter().cloned());
                let from = out.len();
                out.push(Cmd::script(MOUNT_ONCE, &args).why(format!(
                    "{}: mounted where the source had it, now that it is made",
                    x.path
                )));
                let its = Some((x.path.as_str(), Some(x.backup.as_str())));
                mark.set(&mut out[from..], its, Kind::Mounts);
            }
        }
    }

    /// The steps that make the snapshot X, SHARED of PLAN, under its temporary
    /// name, and what is nested in it.
    fn shared_snapshot(
        &self,
        top: &str,
        plan: &super::shared::Plan,
        x: &Making<'_>,
        shared: &super::shared::Shared,
        out: &mut Vec<Cmd>,
    ) {
        let ids = |src: Option<u64>, id: u64| match src {
            Some(src) if src == id => format!("ID {id}, as on the source"),
            Some(src) => format!("ID {id}; {src} on the source"),
            None => format!("ID {id}"),
        };
        let bases = plan.bases(shared);
        let from = |args: &mut Vec<String>, all: &mut dyn Iterator<Item = String>| {
            args.extend(all.flat_map(|b| ["--base".to_string(), b]));
        };
        let new_id = |id: u64| ["--new-id".to_string(), id.to_string()];
        let mut args = x.step("make", top);
        args.extend(new_id(x.new_id));
        args.extend(x.is_by_id.then(|| "--by-id".to_string()));
        from(&mut args, &mut bases.iter().cloned());
        out.push(Cmd::new(&args).why(format!(
            "{}: a snapshot of {} ({}), under a temporary name until it is made exact",
            x.path,
            shared.base,
            ids(shared.id, x.new_id)
        )));
        // Its children (each slot's /etc on transactional-update): made in it
        // before its restore, which fills them too.
        for c in &shared.children {
            let mut args = Making::helper("nest", top);
            args.extend([x.path.to_string(), x.id.to_string(), c.rest.clone()]);
            args.extend(x.temporary());
            args.extend(new_id(c.new_id));
            let of = bases.iter().filter(|_| c.base.is_some());
            from(&mut args, &mut of.map(|b| format!("{b}/{}", c.rest)));
            let how = c.base.as_ref().map_or_else(
                || "made empty".to_string(),
                |b| format!("a snapshot of {b}"),
            );
            out.push(Cmd::new(&args).why(format!(
                "{}: nested in it before the restore ({how}, {})",
                c.path,
                ids(c.id, c.new_id)
            )));
        }
    }

    /// The subvolumes of the btrfs FS that the system may start next or go back to
    /// (`transactional::started_slots`), its default subvolume among them.
    fn started(&self, fs: &Value) -> BTreeSet<String> {
        let mut started = super::transactional::started_slots(&self.layout.v);
        let default = Some(default_subvolume(fs));
        let subs = fs.get("subvolumes").and_then(Value::as_array);
        let is_default = |v: &&Value| v.get("id").and_then(Value::as_u64) == default;
        let path = subs
            .and_then(|v| v.iter().find(is_default))
            .and_then(|v| s(v, "path"));
        started.extend(path.map(|p| p.trim_start_matches("<FS_TREE>/").to_string()));
        started
    }

    /// Of PLAN's snapshots, of the btrfs FS, those that are the live system's
    /// (docs/design/btrfs-snapshots.md, "What is live, and what may fail"): the
    /// default subvolume and what the boot loader's default entry starts; a
    /// transactional system's slots, but for old ones; one that fstab mounts without
    /// `nofail` or `noauto`, or that has such a one nested in it; one that may be
    /// mounted as a part of the system; and a writable copy that no tool for
    /// snapshots made.
    pub(crate) fn live_shared(&self, fs: &Value, plan: &super::shared::Plan) -> BTreeSet<String> {
        let mut started = self.started(fs);
        started.extend(plan.needed.keys().cloned());
        let shared = plan.shared.iter();
        let shared = shared.filter(|x| is_live(&started, &x.path, x.readonly));
        let filled = plan.filled.iter();
        let filled = filled.filter(|f| f.is_part || started.contains(&f.path));
        shared
            .map(|x| x.path.clone())
            .chain(filled.map(|f| f.path.clone()))
            .collect()
    }
}

/// Whether the subvolume PATH, which isn't mounted, is the live system's: what it
/// may start, STARTED, or has something of that nested in it; or a writable copy
/// that no tool for snapshots made.
fn is_live(started: &BTreeSet<String>, path: &str, readonly: bool) -> bool {
    use super::shared::{is_snappers, timeshift_name};
    let is_old = readonly || is_snappers(path) || timeshift_name(path).is_some();
    !is_old || started.iter().any(|s| is_in(s, path))
}

/// Whether the subvolume P is the subvolume PATH, or below it.
fn is_in(p: &str, path: &str) -> bool {
    let rest = p.strip_prefix(path);
    rest.is_some_and(|r| r.is_empty() || r.starts_with('/'))
}

/// Whether the system stops as it starts where it can't mount what the line L of
/// fstab names.
fn may_stop_the_start(l: &Value) -> bool {
    let o = crate::mounts::unescape(&s(l, "options").unwrap_or_default());
    let (all, _) = split_options(&o);
    !all.iter().any(|o| ["nofail", "noauto"].contains(o))
}

// ---- boot, close --------------------------------------------------------

/// A snapshot that the restore stage makes, or fills in its place.
struct Making<'a> {
    path: &'a str,
    /// The source's ID, by which it has its temporary name, and the one it gets.
    id: u64,
    new_id: u64,
    /// Where the backup has its files.
    at: &'a str,
    /// What it may clone from: where the backup has that, and its path.
    live: Option<&'a (String, String)>,
    is_live: bool,
    /// A line of fstab goes by its ID.
    is_by_id: bool,
    /// What the temporary names start with.
    prefix: &'a str,
    is_mounted: bool,
    in_place: bool,
    readonly: bool,
}

impl<'a> Making<'a> {
    fn of_filled(f: &'a super::shared::Own) -> Self {
        let id = f.id.unwrap_or_default();
        Self {
            path: &f.path,
            id,
            new_id: id,
            at: &f.at,
            live: Some(&f.live),
            is_live: false,
            is_by_id: false,
            prefix: snapshots::UNFINISHED,
            is_mounted: true,
            in_place: true,
            readonly: false, // (The boot stage's.)
        }
    }

    fn of_shared(x: &'a super::shared::Shared) -> Self {
        Self {
            path: &x.path,
            id: x.id.unwrap_or(x.new_id),
            new_id: x.new_id,
            at: &x.backup,
            live: x.clone_from.as_ref(),
            is_live: false,
            is_by_id: false,
            prefix: snapshots::UNFINISHED,
            is_mounted: x.mounted,
            in_place: false,
            readonly: x.readonly,
        }
    }

    /// bko-holt's VERB for a snapshot below TOP (load/snapshots.rs).
    fn helper(verb: &str, top: &str) -> Vec<String> {
        let exe = super::zfs_be::self_exe();
        [&exe, snapshots::VERB, verb, top]
            .map(String::from)
            .to_vec()
    }

    /// The same, for this one.
    fn step(&self, verb: &str, top: &str) -> Vec<String> {
        let mut args = Self::helper(verb, top);
        args.extend([self.path.to_string(), self.id.to_string()]);
        args.extend(self.temporary());
        args
    }

    /// What the step has to know of the temporary name.
    fn temporary(&self) -> Vec<String> {
        if self.prefix == snapshots::UNFINISHED {
            return Vec::new();
        }
        ["--unfinished", self.prefix].map(String::from).to_vec()
    }

    /// What puts it aside when it fails, the Ith of ALL, which are made in that
    /// order.  Where something mounts it, or it is the live system's, an empty
    /// subvolume stays in its place.  The files `beside` it go too, but not while
    /// they tell of another.
    fn aside(&self, top: &str, all: &[Self], i: usize) -> Cmd {
        let mut args = self.step("aside", top);
        args.extend(["--new-id".to_string(), self.new_id.to_string()]);
        args.extend(self.is_by_id.then(|| "--by-id".to_string()));
        let stays = self.is_mounted || self.is_live || self.is_by_id;
        args.extend(stays.then(|| "--stays".to_string()));
        args.extend(self.readonly.then(|| "--ro".to_string()));
        for f in beside(self.path).split_whitespace() {
            args.extend(["--beside".to_string(), f.to_string()]);
        }
        let dir = |p: &'a str| p.rsplit_once('/').map(|(d, _)| d);
        let has_name = super::shared::timeshift_name(self.path).is_some();
        for (j, x) in all.iter().enumerate().filter(|(j, _)| has_name && *j != i) {
            if dir(x.path) == dir(self.path) {
                let when = if j > i { "--later" } else { "--sibling" };
                args.extend([when.to_string(), x.path.to_string()]);
            }
        }
        Cmd::new(&args)
    }
}

/// The files beside the snapshot PATH that tell the tool that made it that it is
/// there.
fn beside(path: &str) -> &'static str {
    if super::shared::is_snappers(path) {
        "info.xml grub-snapshot.cfg"
    } else if super::shared::timeshift_name(path).is_some() {
        "info.json"
    } else {
        ""
    }
}

/// The ID of the default subvolume of FS, an entry of `storage.btrfs`.
fn default_subvolume(fs: &Value) -> u64 {
    fs.at(&["default_subvolume", "id"])
        .and_then(Value::as_u64)
        .unwrap_or(5)
}

/// Marks the steps of a btrfs's snapshots (`Cmd::late`), those of PLAN; LIVE
/// (`Builder::live_shared`) are the live system's.
struct LateMarks<'a> {
    fs: &'a str,
    live: BTreeSet<String>,
    plan: &'a super::shared::Plan,
}

impl LateMarks<'_> {
    /// CMDS, which do KIND, are OF's: a snapshot's path and its place in the
    /// restored tree, or all the snapshots'.
    fn set(&self, cmds: &mut [Cmd], of: Option<(&str, Option<&str>)>, kind: Kind) {
        let path = of.map(|(path, _)| path);
        let is_its = |p: &str| path.is_some_and(|x| is_in(p, x));
        let mut lines = self.plan.needed.iter();
        let line = lines.find(|(p, _)| is_its(p));
        let line = line.map(|(p, at)| (p.clone(), at.clone()));
        for c in cmds {
            c.late = Some(Late {
                fs: self.fs.to_string(),
                name: path.map(str::to_string),
                at: of.and_then(|(_, at)| at).map(str::to_string),
                is_live: path.is_some_and(|p| self.live.contains(p)),
                line: line.clone(),
                kind,
                ..Late::default()
            });
        }
    }

    /// CMDS make the snapshot X; UNDO puts it aside.
    fn makes(&self, cmds: &mut [Cmd], x: &Making<'_>, undo: Cmd) {
        // (For who runs the steps by hand.)
        if let Some(c) = cmds.first_mut() {
            let how = if x.is_live {
                format!("if the backup hasn't got it (exit status {EXIT_NOT_THERE}), go on, and once all are made: {STATE}={NOT_THERE}")
            } else {
                "if one of its steps fails, go on with the next one, and once all are made:".to_string()
            };
            let why = c.why.take().unwrap_or_default();
            c.why = Some(format!("{why}\n{how} {}", undo.shell().trim_end()));
        }
        self.set(cmds, Some((x.path, Some(x.at))), Kind::Makes);
        let undo = Some(Box::new(undo));
        for l in cmds.iter_mut().filter_map(|c| c.late.as_mut()) {
            l.mounted = x.is_mounted;
            l.ids = (x.id, x.new_id);
            l.is_by_id = x.is_by_id;
            l.bases = self.plan.get(x.path).map_or(Vec::new(), |s| self.plan.bases(s));
            l.clones = x.live.map(|(_, sub)| sub.clone());
            l.beside = self.plan.beside.get(x.path).cloned().unwrap_or_default();
            let top_at = self.plan.top_at.iter();
            let its = top_at.map(|t| format!("{t}{}", snapshots::unfinished(x.prefix, x.id)));
            l.kept_at = { its }.next();
            l.undo.clone_from(&undo);
        }
    }
}

/// `Builder::mount_if_made`: the btrfs's device, its top level's place, the
/// snapshot's path from there, and the command that mounts it.  (One without files
/// may be what a failure left there, and give way to the snapshot.)
const MOUNT_IF_MADE: &str = r#"dev=$1; top=$2; path=$3; shift 4
mkdir -p "$top" && mount -t btrfs -o subvolid=5,noatime "$dev" "$top" || exit
made=
[ ! -d "$top/$path" ] || [ "$(stat -c %i "$top/$path")" != 256 ] || [ -z "$(ls -A "$top/$path")" ] || made=y
umount "$top" || exit
if [ -n "$made" ]; then "$@"; else echo "$path: not made yet: the restore stage makes and mounts it"; fi"#;

/// A command for the quota group of a subvolume made by the restore stage: its
/// place, then the command, where `0/-` stands for the group of the ID it has
/// here.  What an earlier attempt made is there already.
const OF_ITS_GROUP: &str = r#"id=$(btrfs inspect-internal rootid "$1") || exit; shift 2
for w do shift; [ "$w" != 0/- ] || w=0/$id; set -- "$@" "$w"; done
o=$(LC_ALL=C "$@" 2>&1) && exit 0
case $o in *'File exists'*) exit 0 ;; esac
printf '%s\n' "$o" >&2; exit 1"#;

/// A mount, but where something is mounted already (an earlier attempt's).
const MOUNT_ONCE: &str = r#"dir=$1; shift 2; mountpoint -q "$dir" || "$@""#;

/// The snapshot `--snapshot` names, and `path` (a path of the restored
/// tree) as a path in it: below its own `ID:PATH`'s PATH, if it has one
/// (a backup of a source mounted elsewhere, /mnt/src).
fn snapshot_path(snapshot: &str, path: &str) -> (String, String) {
    match snapshot.split_once(':') {
        Some((id, sub)) if !sub.trim_end_matches('/').is_empty() => {
            let sub = sub.trim_end_matches('/');
            (
                id.to_string(),
                if path == "/" {
                    sub.to_string()
                } else {
                    format!("{sub}{path}")
                },
            )
        }
        Some((id, _)) => (id.to_string(), path.to_string()),
        None => (snapshot.to_string(), path.to_string()),
    }
}

/// Every path's atime under the target, T/dev and T/run listed apart (see
/// below), T/proc and T/sys left out: "before" lists them, compressed, to
/// `RUN_DIR/atimes.before.gz` (the restore stage, right after the archiver:
/// nothing has read the tree yet); "if-missing" does so unless it's done
/// (boot, after a restore made some other way); "restore" lists them again
/// and puts back each that changed with `bko-holt atimes-back`
/// (atimesback.rs: one utimensat a path, a symlink's own atime, what is gone
/// skipped, an immutable or append-only one's flags off for the moment),
/// which reads `comm`'s records of the paths whose atime moved.  What PRUNE
/// names is left out, with all below it.
///
/// The restored T/dev and T/run (the source's own, under the devtmpfs and
/// tmpfs a running system mounts there: Debian's dev/fd and dev/std*
/// symlinks, run/shm; F4, docs/design/stick-stacks.md) are listed apart,
/// each to its own `RUN_DIR/atimes.before.NAME.gz` (`atimes_apart`), and
/// only where the directory is on T's own file system (`find`'s `%D`, the
/// st_dev): never the boot stage's binds of the rescue system's /dev and
/// /run over them, nor a mount below them (`-xdev`, and no record of a
/// mount point itself: load's tree ESPs at run/bko-esp, `TrueNAS`'s boot
/// environments at run/bko-be).  "restore" puts one back only when its
/// list was made and its directory is T's again (a list made by an older
/// bko-holt, or while it wasn't, is no list, and the directory is then left
/// unread, as before); a list made whose directory isn't T's own now
/// (mounted over, or gone) is said on stderr, one line, and left.  T/proc
/// and T/sys are left out as they were.
///
/// The order of the reads: "before" lists the main tree first, then the
/// apart ones (T/run itself, with `RUN_KEEP`, is the main list's, recorded
/// before T/run's apart listing reads it); "restore" lists the apart ones
/// first, so that atimes-back sets none of T/run's records before every
/// listing that reads T/run is done (the main one's records go to
/// atimes-back only once its `sort` has all of them).
///
/// The lists are in RAM (`RUN_DIR`, a tmpfs that is 10 % of RAM on the Linux
/// rescue image) and a million-file tree's is some 200 MiB, so the before
/// list is kept `gzip -1`ed (some 12 times smaller; gzip is on every Linux
/// load runs on, busybox's too), and the after list is never a file: it goes
/// from `sort` straight into `comm` (bash's process substitution).  The
/// order of the reads is as with a file: `sort` writes nothing until `find`
/// is done, so every read of the after listing (its readdirs move directory
/// atimes) is over before `comm` has a record for atimes-back.
///
/// The before list is written to a `.part` file and renamed, under
/// `pipefail`, so a `sort` or `gzip` that fails (ENOSPC) fails the step and
/// leaves no list for "if-missing" to take as done (`find`'s own status is
/// ignored, as it always was: a btrfs loop it won't go into is an error to
/// it).  The apart lists are written before the main list is renamed, each
/// the same way, so the main list's being there says they are done too.
/// "if-missing" finds only a list of its own restore's: any other is gone
/// before the boot stage's first step (load/kept.rs).  Its own
/// stays after a boot stage that ended, for one run again: what read the
/// tree since (load's own look at it as the stage ended, for one) changed
/// atimes that a new list would take for the source's.
/// "restore" fails on a list missing, cut short or damaged (gzip's CRC); an
/// after list cut short only sends atimes-back more records, each set to
/// the atime the restore gave it.  "before" also removes the uncompressed
/// lists an older bko-holt left in `RUN_DIR`.  Every form needs bash
/// (`Builder::atimes_cmd`).
///
/// DIRS are directories listed by name, beside what `find` comes to from T:
/// the mount points a btrfs subvolume shows bare where it appears again
/// below itself (`Builder::atime_dirs`).  `find` doesn't go into such a
/// loop, but openSUSE's setfiles and grub2-mkconfig do, in this stage (Q40
/// leap16; the user's decision, 2026-12-14).
///
/// With `RUN_KEEP` (a directory of T/run), that directory is
/// listed, not pruned with the rest of T/run: Ubuntu Core's whole tree is
/// in run/mnt (load/snapcore.rs), Tiny Hat's ESP and TINYHAT in run/tinyhat
/// (load/tinyhat.rs).  The rest of T/run is listed apart, as without
/// (`-mindepth 1`: T/run itself and RUN_KEEP's directory are the main
/// list's).
pub(crate) fn atimes_cmd_in(
    t: &str,
    what: &str,
    prune: &[String],
    dirs: &[String],
    run_keep: Option<&str>,
) -> String {
    let exe = std::env::current_exe()
        .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
    atimes_script(RUN_DIR, &exe, t, what, prune, dirs, run_keep)
}

/// The `find` of `atimes_cmd_in`'s listing (one, or a group of two with
/// DIRS), unsorted.
fn atimes_find(t: &str, prune: &[String], dirs: &[String], run_keep: Option<&str>) -> String {
    let more: String = prune
        .iter()
        .map(|p| format!(" -o -path {}", shell_quote(p)))
        .collect();
    let qt = shell_quote(t);
    let run = if let Some(k) = run_keep {
        format!(
            "\\( -path {} ! -path {} ! -path {} \\)",
            shell_quote(&format!("{t}/run/*")),
            shell_quote(&format!("{t}/run/{k}")),
            shell_quote(&format!("{t}/run/{k}/*"))
        )
    } else {
        format!("-path {}", shell_quote(&format!("{t}/run")))
    };
    let mut find = format!(
        "find {qt} \\( -path {} -o -path {} -o -path {} -o {run}{more} \\) -prune -o -printf '%A@\\t%p\\0'",
        shell_quote(&format!("{t}/dev")),
        shell_quote(&format!("{t}/proc")),
        shell_quote(&format!("{t}/sys"))
    );
    if !dirs.is_empty() {
        let dirs: Vec<String> = dirs.iter().map(|d| shell_quote(d)).collect();
        find = format!(
            "{{ {find}; find {} -maxdepth 0 -printf '%A@\\t%p\\0'; }}",
            dirs.join(" ")
        );
    }
    find
}

/// `atimes_cmd_in`'s listing: every record, sorted for `comm`, on stdout.
pub(crate) fn atimes_list(
    t: &str,
    prune: &[String],
    dirs: &[String],
    run_keep: Option<&str>,
) -> String {
    format!("{} | LC_ALL=C sort -z", atimes_find(t, prune, dirs, run_keep))
}

/// The directories of T that `atimes_cmd_in` lists apart (F4), each as
/// (NAME, its path, what of it the main list has): dev, and run; with
/// RUN_KEEP, T/run/RUN_KEEP (and T/run itself) is the main list's.
fn atimes_apart(t: &str, run_keep: Option<&str>) -> Vec<(&'static str, String, Option<String>)> {
    vec![
        ("dev", format!("{t}/dev"), None),
        ("run", format!("{t}/run"), run_keep.map(|k| format!("{t}/run/{k}"))),
    ]
}

/// bash: whether the directory D (quoted) is on T's own file system, the
/// `$tdev` the script set: what the restore put there, not a mount over it.
fn atimes_apart_here(qd: &str) -> String {
    format!("{{ [ -n \"$tdev\" ] && [ \"$(find {qd} -maxdepth 0 -printf %D 2>/dev/null)\" = \"$tdev\" ]; }}")
}

/// bash: the records of D (quoted) and of all below it on T's file system,
/// unsorted: `-xdev` doesn't go into a mount, and the loop drops the record
/// of the mount point itself (its st_dev is the mount's).  With MAIN (what
/// of D the main list has), neither D itself nor MAIN and what is below it.
/// `find`'s status is ignored, as the main listing's is.
fn atimes_apart_find(qd: &str, main: Option<&str>) -> String {
    let skip = main.map_or_else(String::new, |m| {
        format!(" -mindepth 1 -path {} -prune -o", shell_quote(m))
    });
    format!(
        "{{ find {qd} -xdev{skip} -printf '%D\\t%A@\\t%p\\0'; true; }} | ( LC_ALL=C; while IFS= read -r -d '' r; do if [ \"${{r%%$'\\t'*}}\" = \"$tdev\" ]; then printf '%s\\0' \"${{r#*$'\\t'}}\"; fi; done )"
    )
}

/// `atimes_cmd_in` with the list in RUN (a directory of the tests' own) and
/// EXE run as atimes-back's command (a stand-in in the tests).
pub(crate) fn atimes_script(
    run: &str,
    exe: &str,
    t: &str,
    what: &str,
    prune: &[String],
    dirs: &[String],
    run_keep: Option<&str>,
) -> String {
    let r = shell_quote(run);
    let b = shell_quote(&format!("{run}/atimes.before.gz"));
    let part = shell_quote(&format!("{run}/atimes.before.gz.part"));
    let find = atimes_find(t, prune, dirs, run_keep);
    // T's st_dev, which an apart directory must be on to be listed.
    let tdev = format!(
        "tdev=$(find {} -maxdepth 0 -printf %D 2>/dev/null); ",
        shell_quote(t)
    );
    let apart = atimes_apart(t, run_keep);
    // Every apart list a "before" may find, RUN_KEEP or not.
    let mut gone = String::new();
    for name in ["dev", "run"] {
        gone.push_str(&format!(
            " {} {}",
            shell_quote(&format!("{run}/atimes.before.{name}.gz")),
            shell_quote(&format!("{run}/atimes.before.{name}.gz.part"))
        ));
    }
    let mut write_apart = String::new();
    let mut back_apart = String::new();
    for (name, d, main) in &apart {
        let qd = shell_quote(d);
        let (bd, pd) = (
            shell_quote(&format!("{run}/atimes.before.{name}.gz")),
            shell_quote(&format!("{run}/atimes.before.{name}.gz.part")),
        );
        let (here, list) = (atimes_apart_here(&qd), atimes_apart_find(&qd, main.as_deref()));
        let said = shell_quote(&format!(
            "atimes: {d}: its atimes not put back: it is not on the restored file system now"
        ));
        write_apart.push_str(&format!(
            "{{ ! {here} || {{ {list} | LC_ALL=C sort -z | gzip -1 > {pd} && mv -f {pd} {bd} || {{ rm -f {pd}; false; }}; }}; }} && "
        ));
        back_apart.push_str(&format!(
            "if [ ! -f {bd} ]; then :; elif {here}; then gzip -dc {bd} | LC_ALL=C comm -z -23 - <({list} | LC_ALL=C sort -z); else printf '%s\\n' {said} >&2; fi && "
        ));
    }
    let write = format!(
        "mkdir -p -m 700 {r} && rm -f {old} {oldafter} {b} {part}{gone} && {{ {{ {find}; true; }} | LC_ALL=C sort -z | gzip -1 > {part} && {write_apart}mv -f {part} {b} || {{ rm -f {part}; false; }}; }}",
        old = shell_quote(&format!("{run}/atimes.before")),
        oldafter = shell_quote(&format!("{run}/atimes.after")),
    );
    if what == "before" {
        format!("set -o pipefail; {tdev}{write}")
    } else if what == "if-missing" {
        format!("set -o pipefail; {tdev}[ -s {b} ] || {{ {write}; }}")
    } else {
        format!(
            "set -o pipefail; {tdev}{{ {back_apart}gzip -dc {b} | LC_ALL=C comm -z -23 - <({}); }} | {} atimes-back",
            atimes_list(t, prune, dirs, run_keep),
            shell_quote(exe)
        )
    }
}

/// For tests: every step of TEXT (`Cmd::shell`s) that names the atimes list
/// is run by bash (`Builder::atimes_cmd`: pipefail and the process
/// substitution are bash's), and there is one.
#[cfg(test)]
pub(crate) fn assert_atimes_by_bash(text: &str) {
    let steps: Vec<&str> = text
        .lines()
        .filter(|l| !l.starts_with('#') && l.contains("atimes.before"))
        .collect();
    assert!(!steps.is_empty(), "no atimes step: {text}");
    for l in steps {
        assert!(l.starts_with("bash -c "), "{l}");
    }
}

impl Builder<'_> {
    /// The boot stage: the inactive boot environments the restore filled
    /// unmounted first (`load/zfs_be.rs`), and the held-back readonly=on set
    /// last, whatever the system.
    ///
    /// The key steps (`Cmd::key_step`: the restored key files' keyslots,
    /// GELI's setkey, the ZFS key file checks) come first, after the
    /// stage's first note, then `Cmd::keys_wipe`, then the rest: every key
    /// file is gone before anything from the restored system runs
    /// (holt-json.md's open question 25, approved 2026-12-10 by the user).
    fn boot(&mut self) -> Vec<Cmd> {
        let stage = self.boot_stage();
        // A disk that boots by BIOS too, whose BIOS boot code this stage
        // doesn't write (load/biosboot.rs): a WARNING.
        if self.fam.is_none() {
            self.bios_core_note(&stage);
        }
        let (keys, mut out): (Vec<Cmd>, Vec<Cmd>) =
            stage.into_iter().partition(|c| c.key_step);
        let at = usize::from(out.first().is_some_and(Cmd::is_note));
        let mut first = keys;
        first.push(Cmd::keys_wipe());
        first.extend(self.be_activate_cmds());
        first.extend(self.be_unmount_cmds());
        first.extend(self.tree_esp_unmount_cmds());
        first.extend(self.tree_esp_boot_efi_mount());
        out.splice(at..at, first);
        out.extend(self.readonly_sets());
        out
    }

    fn boot_stage(&mut self) -> Vec<Cmd> {
        if let Some(fam) = self.fam {
            return self.other_boot(fam);
        }
        if let Some(d) = super::deepin::of(&self.layout.v) {
            return self.deepin_boot(&d.clone());
        }
        if let Some(n) = super::nitrux::of(&self.layout.v) {
            return self.nitrux_boot(&n.clone());
        }
        if let Some(o) = super::ostree::of(&self.layout.v) {
            return self.ostree_boot(&o.clone());
        }
        if let Some(a) = super::abroot::of(&self.layout.v) {
            return self.abroot_boot(&a.clone());
        }
        if let Some(sc) = super::snapcore::of(&self.layout.v) {
            return self.snapcore_boot(&sc.clone());
        }
        if let Some(th) = super::tinyhat::of(&self.layout.v) {
            return self.tinyhat_boot(&th.clone());
        }
        if let Some(pp) = super::puppy::of(&self.layout.v) {
            return self.puppy_boot(&pp.clone());
        }
        if let Some(e) = super::easyos::of(&self.layout.v) {
            return self.easyos_boot(&e.clone());
        }
        if let Some(x) = super::transactional::of(&self.layout.v) {
            return self.transactional_boot(&x.clone());
        }
        if let Some(k) = super::kdelinux::of(&self.layout.v) {
            return self.kdelinux_boot(&k.clone());
        }
        if let Some(g) = super::gnomeos::of(&self.layout.v) {
            return self.gnomeos_boot(&g.clone());
        }
        if let Some(st) = super::steamos::of(&self.layout.v) {
            return self.steamos_boot(&st.clone());
        }
        if let Some(z) = super::zimaos::of(&self.layout.v) {
            return self.zimaos_boot(&z.clone());
        }
        let t = self.opts.target.clone();
        let mut out = Vec::new();
        out.push(Cmd::note(format!("refuses to start unless {t}/etc/fstab is the restored system's (its / matches the layout's)")));
        out.extend(self.restored_key_files(&t));
        // A key file inside the restored tree must be the key the pool was
        // made with (load/zfsbootmenu.rs).
        out.extend(self.zfs_key_file_checks(&t).into_iter().map(Cmd::key_step));
        // Translate dataset pool prefixes through self.zname() so a renamed
        // target pool (when the rescue host already has a pool of the same
        // name) never touches the host pool's keylocation or cachefile.
        for ds in self
            .layout
            .v
            .at(&["storage", "zfs", "tools", "datasets"])
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            let name = s(&ds, "name").unwrap_or_default();
            let pool = name.split('/').next().unwrap_or("");
            if s(&ds, "encryptionroot").as_deref() != Some(name.as_str())
                || !self.pools.contains(&self.zname(pool))
            {
                continue;
            }
            let loc = s(&ds, "keylocation").unwrap_or("prompt".into());
            out.push(
                Cmd::new(&[
                    "zfs",
                    "set",
                    &format!("keylocation={loc}"),
                    &self.zname(&name),
                ])
                .why(format!("{name}: unlocks as the source did")),
            );
        }
        for p in self
            .layout
            .v
            .at(&["storage", "zfs", "tools", "imported_pools"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let here = self.zname(&s(p, "name").unwrap_or_default());
            if self.pools.contains(&here)
                && !self
                    .layout
                    .v
                    .at(&["storage", "zfs", "zpool_cache"])
                    .is_none_or(Value::is_null)
            {
                out.push(
                    Cmd::new(&[
                        "zpool",
                        "set",
                        &format!("cachefile={t}/etc/zfs/zpool.cache"),
                        &here,
                    ])
                    .why("the restored system's zpool.cache names the new pool"),
                );
            }
        }
        // The target is mounted with the source's own options (dracut
        // records the root's in the initramfs it makes), so what this stage
        // reads gets its atime bumped: each file's atime, as the restore
        // set it, is kept here and put back at the end.
        out.extend(self.root_atime_remount(&t));
        out.push(self.atimes_cmd(&t, "if-missing"));
        let kept_at = out.len();
        out.extend(self.rewrite_cmd(false));
        // LVM's devices file (RHEL, Fedora): LVM run in the chroot (by dracut)
        // would record the rescue system's names for the PVs in it; it's
        // put back as restored when the chroot's work is done.  Kept only
        // when no copy is kept yet (audit cmds2-5): a boot stage that
        // stopped or failed between the two leaves the chroot's rewrite in
        // the tree, and a run again keeps the first run's copy, not that.
        // The copy is made under .new names and renamed, the parent's
        // mtime last (it says the copy is whole).  The put-back removes
        // that first: a run again after a stop in between takes the file
        // from the tree, where it's back by then, never a copy half gone.
        // Another restore's copy is gone before this stage's first step
        // (load/kept.rs).
        let devdir = format!("{t}/etc/lvm/devices");
        let (qdevdir, qlvm) = (shell_quote(&devdir), shell_quote(&format!("{t}/etc/lvm")));
        let kept = format!("{RUN_DIR}/lvm-devices");
        out.push(Cmd::new(&["sh", "-c", &format!("[ ! -e {kept}.parent ] || exit 0; rm -rf {kept} {kept}.new {kept}.parent.new; [ ! -d {qdevdir} ] || {{ cp -a {qdevdir} {kept}.new && touch -r {qlvm} {kept}.parent.new && mv {kept}.new {kept} && mv {kept}.parent.new {kept}.parent; }}")]).why("the restored LVM devices file, kept (unless a boot stage that didn't end kept it)"));
        let lvm_devices_back =
            Cmd::new(&["sh", "-c", &format!("[ ! -d {kept} ] || {{ rm -rf {qdevdir} && cp -a {kept} {qdevdir} && touch -r {kept}.parent {qlvm} && rm -f {kept}.parent && rm -rf {kept}; }}")]).why("the restored LVM devices file, put back");
        for d in ["dev", "proc", "sys", "run"] {
            out.push(Cmd::new(&[
                "mount",
                "--rbind",
                "--make-rslave",
                &format!("/{d}"),
                &format!("{t}/{d}"),
            ]));
        }
        // NixOS and Guix System (crate::store): their notes and paths.
        let store = crate::store::system(self.layout.str_at(&["os", "id"]));
        let gentoo = self.layout.str_at(&["os", "id"]) == Some("gentoo");
        let slackware = self.layout.str_at(&["os", "id"]) == Some("slackware");
        let mageia = self.layout.str_at(&["os", "id"]) == Some("mageia");
        let pclinuxos = self.is_pclinuxos();
        let openmandriva = self.is_openmandriva();
        let solus = self.solus_cbm();
        let truenas = self.truenas().is_some();
        if let Some(why) = self.foreign_package_list() {
            self.problems.push(why);
        } else if truenas {
            // Each boot environment's initrd came back with it (the truenas
            // arm's note says so).
        } else if self.is_mocaccino() {
            // MocaccinoOS (load/mocaccino.rs): mocaccino-dracut's images.
            let cmds = self.mocaccino_initramfs(&t);
            out.extend(cmds);
        } else if gentoo {
            self.gentoo_out_of_scope();
            let cmds = self.gentoo_initramfs(&t);
            out.extend(cmds);
        } else if solus {
            // Solus: each kernel package ships its initrd, and
            // clr-boot-manager's copies came back with the ESP; one rebuilt
            // here would be host-only, and CBM would never copy it.
            self.notes.push("Solus: each kernel's initrd came prebuilt in its package (/usr/lib64/kernel/initrd-com.solus-project.*), and clr-boot-manager's copies of them came back with the ESP; nothing to rebuild".into());
        } else if slackware {
            self.slackware_device_names();
            let cmds = self.slackware_initramfs(&t);
            out.extend(cmds);
        } else if store.is_none() && self.mkinitrd_rh() {
            let cmds = self.mkinitrd_rh_initramfs(&t);
            out.extend(cmds);
        } else if store.is_none() && self.mkinitrd_rh_images_of_dracut() {
            let cmds = self.dracut_initrd_images(&t);
            out.extend(cmds);
        } else if let Some(why) = self.no_initramfs_generator().filter(|_| store.is_none()) {
            self.problems.push(why);
        } else {
            match self.initramfs(&t) {
                _ if store.is_some() && self.layout.uefi() => self.notes.push(store.map_or("", |s| s.initramfs_uefi).into()),
                _ if store.is_some() => self.notes.push(store.map_or("", |s| s.initramfs_bios).into()),
                Some(c) => out.push(c),
                None => self.notes.push("the initramfs came prebuilt with the kernel and was restored with it; nothing to rebuild".into()),
            }
        }
        let loader = self
            .layout
            .str_at(&["boot", "loader", "name"])
            .unwrap_or("unknown")
            .to_string();
        let uefi = self.layout.uefi();
        let via_shim = self
            .layout
            .v
            .at(&["boot", "loader", "via_shim"])
            .and_then(Value::as_bool)
            == Some(true);
        let secure_boot = self
            .layout
            .v
            .at(&["firmware", "secure_boot"])
            .and_then(Value::as_bool)
            == Some(true);
        match (loader.as_str(), uefi) {
            // Proxmox VE on ZFS root: proxmox-boot-tool owns the ESPs, which
            // nothing mounts and the archive doesn't hold; it rebuilds them
            // (docs/design/proxmox.md, decision 3), whatever the loader.
            // TrueNAS (load/truenas.rs): GRUB on every boot-pool disk, both
            // firmwares, each ESP, and the menu of every boot environment.
            _ if truenas => {
                let cmds = self.truenas_boot_cmds(&t);
                out.extend(cmds);
            }
            _ if self.proxmox_boot().is_some() => {
                let cmds = self.proxmox_boot_cmds(&t, via_shim);
                out.extend(cmds);
            }
            // ZFSBootMenu (load/zfsbootmenu.rs): no loader installed, its
            // images came back with the ESP; the initramfs step above and
            // efi_entries below are all it needs.
            ("zfsbootmenu", true) => {
                let cmds = self.zfsbootmenu_boot_cmds();
                out.extend(cmds);
            }
            // Gentoo through shim: grub-install would put an unsigned GRUB
            // where the signed one is.
            // Solus (docs/design/solus.md, decision 4): clr-boot-manager's
            // shim (bootloaderx64.efi), MokManager, systemd-boot (as
            // grubx64.efi), every kernel and initrd it copied, and the
            // entries came back with the ESP, at /boot; they hold no machine
            // identity beyond the UUIDs format keeps.  No bootctl install
            // (an unsigned systemd-boot over the shim), no clr-boot-manager:
            // only the boot entry is made (efi_entries, solus_entry).
            ("systemd-boot", true) if solus => {
                self.notes.push("Solus: clr-boot-manager's shim, MokManager, systemd-boot, kernels, initrds and loader entries are the restored ESP's; only the boot entry is made".into());
                self.notes.push("Solus: clr-boot-manager isn't run: in the rescue system LoaderDevicePartUUID names the rescue stick's ESP, and with --path it runs in image mode, which writes a plain systemd-boot over the shim at EFI/BOOT/BOOTX64.EFI; the restored system's next `eopkg up` runs `clr-boot-manager update` itself".into());
                self.notes.push("Solus: on other hardware with Secure Boot on, Solus's key must be enrolled again: solus-enroll-me.cer, at the ESP's root, from MokManager on the first boot".into());
            }
            (other, true) if solus => {
                self.problems.push(format!("Solus with clr-boot-manager: the dump found boot loader {other}, not its systemd-boot, so bko-holt load can't tell what to keep"));
            }
            // BIOS: clr-boot-manager's GRUB2 backend (docs/design/solus.md,
            // decision 2), which nothing here covers.
            (_, false) if solus => {
                self.problems.push("Solus on BIOS (clr-boot-manager's GRUB2 backend) isn't supported by bko-holt load; only UEFI Solus is".into());
            }
            (_, true) if gentoo && via_shim => {
                self.problems.push(format!("Gentoo through shim (Secure Boot, {loader}): bko-holt load would write an unsigned boot loader over the signed one, and doesn't support it"));
            }
            // Gentoo with Secure Boot on and no shim: the owner's own keys
            // (sbctl, installkernel's SECUREBOOT_SIGN_KEY) signed its
            // loader, and grub-install would put an unsigned one in its
            // place that the firmware won't start (GF1, D3).
            (_, true) if gentoo && secure_boot => {
                self.problems.push(format!("Gentoo with Secure Boot on and no shim ({loader} signed with the owner's own keys, as sbctl or SECUREBOOT_SIGN_KEY do): bko-holt load would write an unsigned boot loader that the firmware won't start under Secure Boot, and doesn't support it"));
            }
            // NixOS and Guix System: grub.cfg is written by
            // switch-to-configuration (guix system reconfigure), which would
            // install GRUB on the source's device names (here, the rescue
            // system's disks).  The restored grub.cfg names the filesystems
            // by UUID (or label), which the new ones keep: only the boot
            // code is installed.  NixOS's store keeps its GRUB, whose
            // grub-install does it, the newest in the store.  Guix's has
            // none (guix system init ran the installer's, and a
            // reconfigure's is garbage-collectable): the source's own
            // boot.img and core.img, which grub-install left in
            // /boot/grub/i386-pc and the restore brought back, are written
            // to each disk by the rescue system's grub-bios-setup, outside
            // the chroot, which patches their sector addresses for it.
            ("grub", false) if store.is_some() => {
                if let Some(st) = store {
                    let devs = self.grub_bios_devices();
                    if devs.is_empty() {
                        self.problems
                            .push("BIOS GRUB: no disk's MBR holds GRUB".into());
                    }
                    self.grub_mbr_left_out(&devs);
                    let qt = shell_quote(&t);
                    match st.grub_install {
                        Some(install) => {
                            let pick = st.bios_grub_pick(&t);
                            for d in devs {
                                let qd = shell_quote(&d);
                                out.push(Cmd::new(&["sh", "-c", &format!("{pick}; chroot {qt} \"$g/{install}\" --target=i386-pc --boot-directory=/boot {qd}")]).why(format!("{}'s GRUB; the restored grub.cfg stays", st.store_name)));
                            }
                        }
                        None => {
                            let dir = format!("{t}{}/i386-pc", self.grub_dir());
                            let missing: Vec<&str> = ["boot_img", "core_img"]
                                .into_iter()
                                .filter(|k| {
                                    self.layout
                                        .v
                                        .at(&["boot", "store", k])
                                        .and_then(Value::as_bool)
                                        == Some(false)
                                })
                                .collect();
                            if !missing.is_empty() {
                                self.problems.push(format!(
                                "{}: the source's {}/i386-pc has no {}, which grub-install leaves there and bko-holt load writes to the new disk's MBR and BIOS boot partition (its store has no GRUB to install with)",
                                st.name,
                                self.grub_dir(),
                                missing.iter().map(|k| k.replace('_', ".")).collect::<Vec<_>>().join(" or ")
                            ));
                            }
                            if let Some(why) = self.store_core_img_moved(st) {
                                self.problems.push(why);
                            }
                            let q = shell_quote(&dir);
                            for d in devs {
                                let (qd, ed) = (shell_quote(&d), dq_escape(&d));
                                out.push(
                                Cmd::new(&[
                                    "sh",
                                    "-c",
                                    &format!("d={q}; [ -f \"$d/boot.img\" ] && [ -f \"$d/core.img\" ] || {{ echo \"$d: no boot.img or core.img (the source's, restored with /boot/grub) to write to {ed}\" >&2; exit 1; }}; grub-bios-setup --directory=\"$d\" {qd}"),
                                ])
                                .why(format!("{}'s own boot.img and core.img, restored in {}/i386-pc; the rescue's grub-bios-setup writes them to the new disk", st.name, self.grub_dir())),
                            );
                            }
                        }
                    }
                    if let Some(n) = st.bios_grub {
                        self.notes.push(n.into());
                    }
                    self.check_store_grub_cfg(st);
                }
            }
            ("grub", false) => {
                let devs = self.grub_bios_devices();
                if devs.is_empty() {
                    self.problems.push("BIOS GRUB: no install device in debconf's grub-pc/install_devices or in any MBR".into());
                }
                self.grub_mbr_left_out(&devs);
                for d in devs {
                    out.push(self.grub_bios_install(&t, &d));
                }
                // Only where debconf holds the answer (Debian and its
                // derivatives: dpkg's grub-pc asked it).  Arch, Fedora,
                // Chimera, Void and the rest have no debconf to go stale.
                if self
                    .layout
                    .str_at(&["boot", "grub", "debconf", "grub-pc/install_devices"])
                    .is_some()
                {
                    self.notes.push("debconf's grub-pc/install_devices still names the source's disks; `dpkg-reconfigure grub-pc` on the restored system fixes it".into());
                }
                if mageia {
                    if let Some(d) = self.grub_bios_devices().first() {
                        out.push(drakx_install_sh(&t, d, "Mageia", "grub2-common"));
                        self.notes.push(format!("Mageia: /boot/grub2/install.sh, which grub2-common's update runs again, names the disk GRUB went on, {d} here, by its /dev/disk/by-id name (decision 11 of docs/design/mageia.md); a USB disk, or one with no such name, leaves it naming the source's disk, which needs editing if the restored machine names that disk otherwise"));
                    }
                }
                if pclinuxos {
                    if let Some(d) = self.grub_bios_devices().first() {
                        out.push(drakx_install_sh(&t, d, "PCLinuxOS", "grub2"));
                        self.notes.push(format!("PCLinuxOS: /boot/grub2/install.sh, which grub2's update runs again, names the disk GRUB went on, {d} here, by its /dev/disk/by-id name (docs/design/pclinuxos.md); a USB disk, or one with no such name, leaves it naming the source's disk, which needs editing if the restored machine names that disk otherwise"));
                    }
                }
                self.remake_grub_cfg(&t, &mut out);
            }
            // AnduinOS's own GRUB, signed on the machine with its MOK, behind
            // shim (docs/design/anduinos.md, decision 3): shim, MokManager
            // and the signed GRUB come back with the ESP.  Its grub-install
            // is plain GRUB's and would write an unsigned image over the
            // signed one, so only grub.cfg is remade.  Without shim or a
            // MOK (BIOS, a GRUB booted directly, Ubuntu's signed GRUB from
            // before 2.0.5) it's Ubuntu's, below.  Its erase-disk install
            // is a BIOS install too (a BIOS boot partition, and
            // grub-install --target=i386-pc): that's made again, since the
            // i386-pc target writes only the MBR, the BIOS boot partition
            // and /boot/grub/i386-pc, never the ESP.
            ("grub", true) if self.anduinos_signed_grub(via_shim) => {
                self.notes.push(self.anduinos_mok_note());
                for d in self.grub_core_partition_devices() {
                    out.push(Cmd::new(&["chroot", &t, "grub-install", "--target=i386-pc", &d]).why("the source's BIOS install beside the UEFI one: GRUB's core in the BIOS boot partition; the ESP isn't touched"));
                }
                self.remake_grub_cfg(&t, &mut out);
            }
            // Qubes OS (load/qubes.rs): GRUB 2 without shim, Xen's menu.
            ("grub", true) if self.is_qubes() => {
                let cmds = self.qubes_boot_cmds(&t, via_shim);
                out.extend(cmds);
            }
            // Peppermint OS (load/peppermint.rs): shim and GRUB at the
            // removable path only, as its installer put them, or a problem
            // when its GRUB can't be told from another system's on the ESP.
            ("grub", true) if self.peppermint_grub().is_some() => {
                let cmds = self.peppermint_grub_cmds(&t);
                out.extend(cmds);
            }
            // Not PCLinuxOS's, whatever via_shim says (docs/design/
            // pclinuxos.md): it has no shim, and via_shim says how the
            // source booted, not that shim is installed (a Fedora whose
            // entry boots grubx64.efi itself is false, and stays here).
            // Nor OpenMandriva's (docs/design/openmandriva.md), the same way:
            // no shim, its grubx64.efi grub2-install's own image.
            ("grub", true)
                if self.grub_dir() == "/boot/grub2"
                    && (via_shim || !mageia)
                    && !pclinuxos
                    && !openmandriva =>
            {
                // GRUB 2 through shim (Fedora, Rocky, openSUSE Tumbleweed
                // and Leap): grub2-install refuses EFI on Fedora (it can't
                // keep Secure Boot), and openSUSE's shim-install would
                // rewrite the signed files; shim, the signed GRUB and
                // MokManager come back with the ESP.
                self.notes.push("UEFI GRUB 2 through shim (Fedora, Rocky, openSUSE): the ESP's shim and GRUB are the restored ones; only grub.cfg is remade".into());
                self.remake_grub_cfg(&t, &mut out);
            }
            // NixOS and Guix System on UEFI: nothing runs in the chroot.
            // Their tools are in the store, found by PATH through
            // /run/current-system, which the chroot doesn't have (its /run
            // is the rescue system's).  Nor is anything needed:
            // switch-to-configuration (guix system reconfigure) wrote the
            // loader, its configuration and each generation's files, all
            // files on the ESP, /boot and (Guix's kernels) the store,
            // restored with them.  GRUB's EFI image finds /boot by its
            // filesystem's UUID, which the new one keeps (as BIOS GRUB's
            // grub.cfg does, above).  Only the boot entry is made
            // (efi_entries, below).
            ("grub", true) if store.is_some() => {
                if let Some(st) = store {
                    self.notes.push(st.uefi_grub.into());
                    let g = self.boot_names().grub;
                    let img = self
                        .esp_file(&format!("/{g}"))
                        .unwrap_or_else(|| format!("EFI/{}/{g}", self.bootloader_id()));
                    if st.efi_prefix_by_number {
                        out.extend(self.store_grub_prefix(&img));
                    }
                    out.extend(self.store_removable(&img));
                    self.check_store_grub_cfg(st);
                }
            }
            ("grub", true) => {
                // Gentoo with no ESP in the dump but one in fstab (/efi,
                // say, which the boot that dumped didn't mount): /boot/efi
                // would be the wrong place, and the backup has none of the
                // ESP's files (GF1).
                if gentoo && self.layout.str_at(&["boot", "esps", &self.grub_esp(), "mounted_at"]).is_none() {
                    if let Some(e) = self.layout.arr(&["storage", "fstab"]).iter().find(|e| {
                        s(e, "type").as_deref() == Some("vfat") && matches!(s(e, "file").as_deref(), Some("/efi" | "/boot/efi" | "/boot"))
                    }) {
                        let (file, spec) = (s(e, "file").unwrap_or_default(), s(e, "spec").unwrap_or_default());
                        self.problems.push(format!("Gentoo: fstab mounts a vfat {file} ({spec}), but the dump has no ESP (nothing was mounted there): the backup has none of its files, and grub-install would go to the wrong place; mount {file}, dump and back up again"));
                    }
                }
                let esp = self
                    .layout
                    .str_at(&["boot", "esps", &self.grub_esp(), "mounted_at"])
                    .filter(|m| safe_target_subpath(m))
                    .unwrap_or("/boot/efi")
                    .to_string();
                // The directory a boot entry or the ESP says, but this
                // system's own (OWNS's first) where a boot entry names one
                // that is positively another system's: the source was
                // started from Debian's GRUB menu, say (user, 2026-12-14;
                // docs/design/sparky.md).
                let picked = self.bootloader_id();
                let mut owns = self.own_efi_dirs(&picked);
                let passed_over = !owns[0].eq_ignore_ascii_case(&picked)
                    && self.entry_bootloader_id().is_some()
                    && self.others_vendor_dir(&picked);
                let id = if passed_over { owns[0].clone() } else { picked.clone() };
                // For `put_own_first`: ID, where GRUB is written, first.
                let first_owns: Vec<String> = if owns[0].eq_ignore_ascii_case(&id) {
                    owns.clone()
                } else {
                    std::iter::once(id.clone()).chain(owns.iter().cloned()).collect()
                };
                let n = self.boot_names();
                // Mageia's GRUB 2 (no shim; its grubx64.efi is grub2-install's
                // own image, whose prefix names /boot's partition by number,
                // docs/design/mageia.md, decision 5) comes here too, by its
                // grub2-* names.  --no-nvram: the entry is made below, and
                // install.sh's plain grub2-install, run again by
                // grub2-common's next update, makes it on the machine.
                if mageia {
                    self.notes.push(format!("Mageia: GRUB 2 without shim, so grub2-install writes EFI/{id}/{} again (the restored one's prefix names /boot's partition by its old number); the boot entry is made by efibootmgr", n.grub));
                }
                // PCLinuxOS's the same way: its grubx64.efi and its fallback
                // copy are grub2-install's, and install.sh's plain
                // grub2-install is run by grub2-efi's next update.
                if pclinuxos {
                    self.notes.push(format!("PCLinuxOS: GRUB 2 without shim, so grub2-install writes EFI/{id}/{} again (the restored one's prefix names /boot's partition by its old number), without making a boot entry", n.grub));
                    if via_shim {
                        self.notes.push(format!("PCLinuxOS: the source booted through shim, which PCLinuxOS doesn't have: grub2-install's EFI/{id}/{} is unsigned, so with Secure Boot on it must be signed again by hand", n.grub));
                    }
                }
                // OpenMandriva Lx ROME's the same way (docs/design/
                // openmandriva.md, "Boot"): Calamares's bootloader module ran
                // grub2-install with --bootloader-id=OpenMandriva_Lx_[GRUB]
                // (the brackets are the ID's; the argv takes them as they
                // are, the printed plan quotes them), and with /boot inside
                // the LUKS1 root its image holds `cryptomount -u` for that
                // container (checked after, `cryptomount_check`).  The entry
                // is made below by efibootmgr; the fallback copy
                // (installEFIFallback) is renewed only where the source had
                // it a copy of GRUB, as for any other.
                let cryptomount = if openmandriva {
                    self.notes.push(format!("OpenMandriva: GRUB 2 without shim, so grub2-install writes EFI/{id}/{} again (the restored one is the source's image, its prefix and any cryptomount as they were); the boot entry is made by efibootmgr", n.grub));
                    if via_shim {
                        self.notes.push(format!("OpenMandriva: the source booted through shim, which OpenMandriva doesn't have: grub2-install's EFI/{id}/{} is unsigned, so with Secure Boot on it must be signed again by hand", n.grub));
                    }
                    self.cryptomount_check(
                        &format!("{t}{esp}/EFI/{id}/{}", n.grub),
                        &format!("EFI/{id}/{}", n.grub),
                    )
                } else {
                    None
                };
                // via_shim says how the source was started: of an entry
                // passed over, not whether EFI/ID has a shim to copy.
                let via_shim = if passed_over {
                    dir_has(self.grub_esp_files(), &id, &format!("/{}", n.shim))
                } else {
                    via_shim
                };
                let a = vec![
                    "chroot".to_string(),
                    t.clone(),
                    self.grub_tool("install").into(),
                    format!("--target={}", n.grub_efi_target),
                    format!("--efi-directory={esp}"),
                    format!("--bootloader-id={id}"),
                    "--no-nvram".into(),
                ];
                // Debian's and Ubuntu's grub-install put shim (the signed
                // one shim-signed installs) beside the signed GRUB, by
                // default, where the source booted through it.  Only into
                // a directory of this system's own (`own_efi_dirs`).
                if owns.iter().any(|o| o.eq_ignore_ascii_case(&id)) {
                    self.grub_efi_written = Some((
                        esp.clone(),
                        id.clone(),
                        via_shim && self.grub_install_is_debians(),
                    ));
                }
                // --removable: Debian's grub-install writes the fallback
                // path itself (--force-extra-removable, a Debian patch), and
                // Ubuntu's 2.12 by default (its option is the opposite,
                // --no-extra-removable), which the restored grub-install's
                // --help says at load time (debian_grub_removable());
                // upstream GRUB's refuses Debian's option (Alpine's, Arch's,
                // Gentoo's), so its image is copied there after it
                // (BackShot2's fail-003).
                let debian = self.grub_install_is_debians();
                // A fallback loader that's a copy of this GRUB (Alpine's
                // setup-disk, Calamares's installEFIFallback) is GRUB as the
                // source's grub-install made it: its embedded prefix names
                // /boot's partition by its old number (BackShot2's
                // fail-002), and with --reformat it reads only the old type,
                // so firmware that falls back to it would stop in grub
                // rescue.  It's renewed with GRUB: when the dump's ESP
                // inventory says it's a copy, always; with --reformat, also
                // when the restored files compare equal.  (FAT finds EFI/BOOT
                // in any case.)
                let (fallback, loader) = (
                    format!("{t}{esp}/{}", n.fallback),
                    format!("{t}{esp}/EFI/{id}/{}", n.grub),
                );
                let (qfb, qld) = (shell_quote(&fallback), shell_quote(&loader));
                // Ubuntu's grub-install writes the fallback path without being
                // asked: over another system's loader too, the usual dual
                // boot's, whether or not this one has a boot entry.  That
                // one is kept (--no-extra-removable; user, 2026-12-14); one
                // that is this system's, or a copy of nothing found, is
                // written as ever.  This system's directory (OWN) is ID, or
                // the one its name says when ID, which a boot entry or the
                // fallback gave, is another (and was not passed over, above);
                // any other directory by one of its names may be its own
                // too, so a copy of a loader there is not positively
                // another's (`own_efi_dirs`).
                if !self.grub_install_is_ubuntus() {
                    owns = vec![id.clone()];
                }
                let own = owns[0].clone();
                let others = if self.opts.removable || !self.grub_install_is_ubuntus() {
                    None
                } else {
                    self.others_fallback(&owns)
                };
                // Nor is another system's renewed as a copy of ID's GRUB,
                // when ID is that system's directory.
                let copy =
                    !self.opts.removable && others.is_none() && self.fallback_is_grub_copy(&id);
                let renew = !self.opts.reformats.is_empty()
                    && !self.opts.removable
                    && others.is_none()
                    && !copy;
                let written = self.opts.removable
                    || copy
                    || (others.is_none() && self.grub_install_writes_fallback());
                let first = self.put_own_first(&first_owns, written, passed_over);
                if passed_over {
                    self.note_entry_passed_over(&picked, written);
                }
                self.notes.extend(first);
                // A booting fallback that is a copy of another directory's
                // loader (no boot entry, GRUB's directory not the one it
                // copies: the stale-directory cost, docs/design/sparky.md)
                // is left as restored, `renew` finding it unlike EFI/ID's
                // GRUB: on a shared ESP it can be the other system's.
                // Said; and when --reformat makes /boot's filesystem again,
                // a problem, since if it is this system's old GRUB it reads
                // only the old type.
                //
                // The problem only when the fallback is a copy of that
                // directory's GRUB image, as grub-install or an installer's
                // fallback copy makes it: a copy of its shim (Zorin's
                // beside a Debian) is that system's, which --reformat of
                // this one's filesystem doesn't break, and --removable
                // would overwrite.  Even a GRUB copy can be another
                // system's (the open item in docs/design/sparky.md).  No
                // problem for a copy of EFI/ID's own GRUB where ID is the
                // other system's directory (OWN isn't ID): the fallback
                // kept is that system's, and the note is enough.
                //
                // One that Ubuntu's grub-install writes after all, a copy
                // of a loader in a second directory by one of this system's
                // names, isn't left: the note and the problem say so (it
                // may still be another system's, a real Ubuntu's EFI/ubuntu
                // beside elementary's EFI/elementary).
                //
                // A fallback that is a copy of no found directory's loader
                // (nor Windows's) is left as restored too: a source whose
                // GRUB lived only there (grub-install --removable), its
                // pick a stale directory or none.  Under such a
                // --reformat, said.
                let reformat_grub = !self.opts.reformats.is_empty() && self.reformat_reaches_grub();
                if !self.opts.removable {
                    let fb = n.fallback;
                    if let Some(other) = &others {
                        if !own.eq_ignore_ascii_case(&id) {
                            let by = if self.entry_bootloader_id().is_some() {
                                "which a boot entry of the source names"
                            } else {
                                "picked with no boot entry to say"
                            };
                            self.notes.push(format!("GRUB is written to EFI/{id}, {by}, though EFI/{own} is this system's by its name: if EFI/{id} is another system's, its loader there is overwritten; only the fallback in EFI/BOOT, a copy of {other}, is left as restored"));
                        }
                        // The source's entry is what started this system.
                        if self.opts.no_nvram && self.entry_bootloader_id().is_some() {
                            self.notes.push(format!("--no-nvram: no boot entry is made, and the fallback {fb} is a copy of {other}, another system's, left as restored: firmware without the source's entries starts that loader, not this system's; make an entry for EFI/{id}'s loader (efibootmgr --create --loader), or give --removable (this system's loader at the fallback path, over the other's)"));
                        }
                    }
                    let overwritten = others.is_none() && self.grub_install_writes_fallback();
                    if let Some((other, grub_copy)) = self.unrenewed_fallback(&own) {
                        self.notes.push(if overwritten {
                            format!("the booting fallback {fb} is a copy of EFI/{other}'s loader, and is overwritten: GRUB is written to EFI/{id}, and this system's grub-install (Ubuntu's) writes EFI/{id}'s loader to the fallback path too, by default (on a shared ESP the old one can be another system's)")
                        } else {
                            format!("the booting fallback {fb} is a copy of EFI/{other}'s loader, not renewed: GRUB is written to EFI/{id}, and with no boot entry the firmware boots the fallback as restored (on a shared ESP it can be another system's)")
                        });
                        if grub_copy && reformat_grub && self.unrenewed_fallback(&id).is_some() {
                            self.problems.push(if overwritten {
                                format!("--reformat: the booting fallback {fb} is a copy of EFI/{other}'s GRUB, which this system's grub-install (Ubuntu's) overwrites with EFI/{id}'s loader by default: give --removable to say that it may (this system's loader at the fallback path, over EFI/{other}'s copy, then checked)")
                            } else {
                                format!("--reformat: the booting fallback {fb} is a copy of EFI/{other}'s GRUB, not renewed; if it is this system's GRUB as it was, it reads /boot only as the old filesystem type and the firmware stops in grub rescue: give --removable (this system's GRUB at the fallback path, over EFI/{other}'s copy) or leave out --reformat")
                            });
                        }
                    } else if reformat_grub
                        && !overwritten
                        && self.fallback_left_alone()
                    {
                        // Not said of a fallback Ubuntu's grub-install
                        // writes by default: that one isn't left.
                        self.notes.push(format!("--reformat: the booting fallback {fb} is no copy of EFI/{id}'s loader and is left as restored; if it is this system's GRUB it reads /boot only as the old filesystem type: give --removable to put this system's GRUB there"));
                    }
                }
                // A yes stays until the fallback is renewed (load/kept.rs):
                // after grub-install the two differ, so a stage run again
                // after a stop there couldn't tell.  A no isn't kept: it is
                // still right then, but wrong where the ESP wasn't mounted.
                let is_grub = super::kept::fallback_is_grub();
                if renew {
                    out.push(Cmd::new(&["sh", "-c", &format!("[ -e {is_grub} ] || [ ! -f {qfb} ] || ! cmp -s {qfb} {qld} || touch {is_grub}")]).why("--reformat: is the fallback loader a copy of GRUB? (it is where a boot stage that didn't end found so)"));
                }
                if self.opts.removable && debian {
                    out.push(self.debian_grub_removable(&a, &t, &esp, &id, via_shim));
                } else if let Some(other) = &others {
                    out.push(self.grub_keep_fallback(&a, &own, other));
                } else {
                    out.push(Cmd {
                        argv: a,
                        ..Cmd::default()
                    });
                }
                out.extend(cryptomount);
                if renew {
                    out.push(
                        Cmd::new(&[
                            "sh",
                            "-c",
                            &format!("[ ! -e {is_grub} ] || {{ cp {qld} {qfb} && rm -f {is_grub}; }}"),
                        ])
                        .why("--reformat: the fallback loader, a copy of GRUB, renewed with it"),
                    );
                }
                if copy {
                    out.push(Cmd::new(&["cp", &loader, &fallback]).why(format!("the fallback loader, {}, a copy of GRUB on the source, renewed with it: the old one names /boot's partition as it was", n.fallback)));
                }
                if self.opts.removable && !debian {
                    out.push(self.grub_removable_copy(&t, &esp, &id, via_shim));
                }
                self.remake_grub_cfg(&t, &mut out);
            }
            // Through shim (openSUSE's sdbootutil): the ESP's shim, its
            // signed systemd-boot and the fallback came back with the ESP.
            // bootctl install would put an unsigned systemd-boot where shim
            // is the fallback, EFI/BOOT/BOOTX64.EFI.
            ("systemd-boot", true)
                if self
                    .layout
                    .v
                    .at(&["boot", "loader", "via_shim"])
                    .and_then(Value::as_bool)
                    == Some(true) =>
            {
                self.notes.push("systemd-boot through shim: shim, systemd-boot and the loader entries are the restored ESP's; only the boot entries are made".into());
            }
            ("systemd-boot", true) if store.is_some_and(|s| s.systemd_boot.is_some()) => {
                self.notes.push(
                    store
                        .and_then(|s| s.systemd_boot)
                        .unwrap_or_default()
                        .into(),
                );
                let sd = self.boot_names().systemd_boot;
                let img = self
                    .esp_file(&format!("/{sd}"))
                    .unwrap_or_else(|| format!("EFI/systemd/{sd}"));
                out.extend(self.store_removable(&img));
            }
            ("systemd-boot", true) => {
                // Gentoo's bls and uki layouts keep /etc/kernel/entry-token
                // as the source had it (load/gentoo_bls.rs).
                let c = self.gentoo_bootctl(&t).unwrap_or_else(|| {
                    Cmd::new(&["chroot", &t, "bootctl", "install", "--no-variables"])
                });
                out.push(c);
                if let Some(c) = self.gen_systemd_boot(&t) {
                    out.push(c);
                }
            }
            // Limine on UEFI is files on the ESP (its EFI binary,
            // limine.conf), restored with it; only the boot entries are made.
            ("limine", true) => self.notes.push(
                "Limine: its EFI binary and limine.conf came back with the ESP; nothing to install"
                    .into(),
            ),
            // rEFInd through shim: PikaOS doesn't, and nothing here keeps
            // shim's MOK enrolment of rEFInd's key.
            ("refind", true) if via_shim => {
                self.problems.push("rEFInd through shim (Secure Boot): bko-holt load keeps only an unsigned rEFInd's files, and doesn't support it".into());
            }
            // rEFInd (PikaOS) is files too: its binary, drivers, theme and
            // refind.conf in EFI/refind and EFI/BOOT, restored with the ESP,
            // and refind_linux.conf with /boot.  refind-install isn't run: it
            // would rewrite refind.conf and make its own boot entry.
            ("refind", true) => {
                self.notes.push("rEFInd: its EFI files, drivers, theme and refind.conf came back with the ESP, and refind_linux.conf with /boot; nothing to install".into());
                self.check_refind_uuids();
            }
            // Slackware's LILO (docs/design/slackware.md): lilo writes the
            // MBR and its map file of the kernels' sectors, which the
            // restore moved, so it runs again after the initrd step;
            // `lilo -t` first, so a lilo.conf it can't use stops the stage
            // before the MBR is written.
            ("lilo", false) => {
                let cmds = self.lilo_cmds(&t);
                out.extend(cmds);
            }
            // Slackware's ELILO: elilo.efi, elilo.conf, the kernel and the
            // initrd are files on the ESP, restored with it; nothing is
            // installed.  A remade initrd is copied over the ESP's, as
            // eliloconfig copies it.
            ("elilo", true) => {
                let cmds = self.elilo_cmds(&t);
                out.extend(cmds);
            }
            (other, _) => self.coded(
                Problem::new(
                    ProblemCode::Unsupported,
                    format!(
                        "boot loader {other} ({}) isn't one bko-holt load can install",
                        if uefi { "UEFI" } else { "BIOS" }
                    ),
                )
                .with("what", other),
            ),
        }
        // BigLinux's installer ends with btrfs-fix: /boot and GRUB's files
        // rewritten uncompressed, which the restore and this stage wrote
        // through compress-force=zstd.  After the initramfs and grub.cfg.
        if self.layout.str_at(&["os", "id"]) == Some("biglinux")
            && self.fstab_type_of("/boot").as_deref() == Some("btrfs")
        {
            for d in ["/boot", "/usr/share/grub"]
                .into_iter()
                .filter(|d| self.fstab_type_of(d).as_deref() == Some("btrfs"))
            {
                out.push(
                    Cmd::new(&[
                        "btrfs",
                        "filesystem",
                        "defragment",
                        "--nocomp",
                        "-r",
                        &format!("{t}{d}"),
                    ])
                    .why(format!(
                        "{d} uncompressed, as BigLinux's installer leaves it (its btrfs-fix)"
                    )),
                );
            }
        }
        // AnduinOS's Disk Snapshots Manager (decision 6): a note only.
        if self.layout.str_at(&["os", "id"]) == Some("anduinos")
            && self
                .layout
                .str_at(&["boot", "packages", "anduinos-btrfs-snapshots-manager"])
                .is_some()
            && !self.layout.arr(&["storage", "btrfs"]).is_empty()
        {
            self.notes.push("AnduinOS: the Disk Snapshots Manager's records name each snapshot by its Btrfs subvolume UUID, which a restore can't keep (the subvolumes are made anew), so its snapshot list and Factory Reset may need re-pointing at the restored snapshots".into());
        }
        if uefi && !self.opts.no_nvram {
            out.extend(self.efi_entries());
            if slackware && loader == "elilo" {
                out.extend(self.elilo_entry());
            }
            if solus {
                out.extend(self.solus_entry());
            }
            if self.is_qubes() && loader == "grub" {
                out.extend(self.qubes_entry());
            }
        }
        out.extend(self.rewrite_cmd(true));
        out.push(
            log_copy(&t, &format!("{t}/var/log/bko-holt"))
                .why("this restore's log, on the restored system"),
        );
        if store.is_none() {
            // The restore kept every file's SELinux label; what this stage
            // wrote (initramfs images, grub.cfg, the log, bootctl's
            // /etc/kernel/entry-token) gets the policy's.
            out.push(
                Cmd::new(&[
                    "chroot",
                    &t,
                    "sh",
                    "-c",
                    "[ -f /etc/selinux/config ] || exit 0; . /etc/selinux/config; [ \"${SELINUX:-disabled}\" != disabled ] || exit 0; f=/etc/selinux/${SELINUXTYPE:-targeted}/contexts/files/file_contexts; [ ! -f \"$f\" ] || ! command -v setfiles >/dev/null || { [ ! -d /etc/kernel ] || set -- /etc/kernel; setfiles \"$f\" /boot /var/log/bko-holt \"$@\"; }",
                ])
                .why("SELinux labels for the files the boot stage wrote"),
            );
            out.extend(self.mount_point_labels());
        }
        for d in ["run", "sys", "proc", "dev"] {
            out.push(Cmd::new(&["umount", "--recursive", &format!("{t}/{d}")]));
        }
        out.push(lvm_devices_back);
        // What grub-install and grub-mkconfig made anew in GRUB's directory
        // gets back the restored files' metadata (load/grubmeta.rs): after
        // the SELinux labels above, before the atimes.
        self.grub_meta_around(&t, kept_at, &mut out);
        out.extend(self.boot_tail(&t));
        out
    }

    /// `SELinux` labels for the mount points the mount stage made (`BackShot1`,
    /// Leap 16): the backup reads through the mounts, so the directory
    /// under each one was mkdir'd bare and the restore never reached it,
    /// and early boot (systemd-modules-load, systemd-sysctl) hit AVC
    /// denials on the unlabeled /usr/local and /var before their subvolumes
    /// mounted.  Each filesystem holding mount points is bound, not
    /// recursively, at RUN_DIR/mount-points + its own path, so those directories
    /// show bare at their logical paths, and setfiles -r labels them from
    /// the policy as the installer had them (they're empty: nothing below
    /// them is touched).  Not under a filesystem without xattrs (an ESP),
    /// nor under /dev, /proc, /sys or /run.
    fn mount_point_labels(&self) -> Option<Cmd> {
        let t = self.opts.target.trim_end_matches('/');
        // Not under the chroot's own /dev, /proc, /sys and /run, which
        // hide the restored ones (and TrueNAS's other boot environments
        // at /run/bko-be: load's mounts, not the system's).
        let shows = |p: &str| {
            !["/dev", "/proc", "/sys", "/run"]
                .iter()
                .any(|d| p == *d || p.starts_with(&format!("{d}/")))
        };
        let mut mps: Vec<String> = self
            .mount_points
            .iter()
            .filter_map(|d| d.strip_prefix(t))
            .map(|p| {
                if p.is_empty() {
                    "/".to_string()
                } else {
                    p.to_string()
                }
            })
            .filter(|p| shows(p))
            .collect();
        mps.sort();
        mps.dedup();
        let under = |p: &str, m: &str| p != m && (p == "/" || m.starts_with(&format!("{p}/")));
        let on = mps.iter().filter(|m| *m != "/").filter_map(|m| {
            let p = mps.iter().filter(|p| under(p, m)).max_by_key(|p| p.len())?;
            Some((p, m))
        });
        // (filesystem's mount point, the mount points directly on it), shallowest first.
        let mut groups: Vec<(String, Vec<String>)> = Vec::new();
        // The places where others were hidden may be bare too.
        let moved = self.moved_dirs.iter().filter(|d| d.bare && shows(&d.at));
        for (p, m) in on.chain(moved.map(|d| (&d.on, &d.at))) {
            if self.fstab_type_of(p).is_some_and(|ty| {
                matches!(
                    ty.as_str(),
                    "vfat" | "msdos" | "exfat" | "ntfs" | "ntfs3" | "fuseblk"
                )
            }) {
                continue;
            }
            match groups.iter_mut().find(|(g, _)| g == p) {
                Some((_, v)) => v.push(m.clone()),
                None => groups.push((p.clone(), vec![m.clone()])),
            }
        }
        if groups.is_empty() {
            return None;
        }
        groups.sort_by_key(|(p, _)| if p == "/" { 0 } else { p.matches('/').count() });
        let mut script = format!("{SELINUX_SETFILES_GATE}r={RUN_DIR}/mount-points");
        for (p, ms) in &groups {
            let at = if p == "/" {
                "\"$r\"".to_string()
            } else {
                format!("\"$r\"{}", shell_quote(p))
            };
            let paths: Vec<String> = ms
                .iter()
                .map(|m| format!("\"$r\"{}", shell_quote(m)))
                .collect();
            script.push_str(&format!("; mkdir -p {at} && mount --bind {} {at} || exit 1; setfiles -r \"$r\" \"$f\" {}; s=$?; umount {at}; [ $s = 0 ] || exit $s", shell_quote(p), paths.join(" ")));
        }
        Some(Cmd::new(&["chroot", &self.opts.target, "sh", "-c", &script]).why("SELinux labels for the mount points load made, which the mounts hide from the restore"))
    }

    /// Keys: the restored key files (crypttab's) replace the temporary ones
    /// LUKS was made with, or join the key --key-file gave.
    pub(crate) fn restored_key_files(&mut self, t: &str) -> Vec<Cmd> {
        let mut out = Vec::new();
        for dm in self.layout.arr(&["storage", "dm_devices"]).to_vec() {
            if dm.at(&["dm", "target"]).and_then(Value::as_str) != Some("crypt") {
                continue;
            }
            let name = s(&dm, "name").unwrap_or_default();
            // Its key is random at every boot: no keyslot, nothing to add.
            if self.layout.random_key_crypt(&name).is_some() {
                continue;
            }
            let dm_name = dm
                .at(&["dm", "dm_name"])
                .and_then(Value::as_str)
                .unwrap_or(&name)
                .to_string();
            let tab = self
                .layout
                .crypttab_entry(
                    &dm_name,
                    dm.at(&["dm", "luks_uuid"]).and_then(Value::as_str),
                )
                .cloned();
            let open_as = tab
                .as_ref()
                .and_then(|e| s(e, "name"))
                .unwrap_or(dm_name);
            // crypttab's key file, else the one mkinitcpio's encrypt hook
            // opens it with (`hook`: pearOS's /crypto_keyfile.bin in FILES,
            // crypttab's key field `none`), as the format stage found it
            // (luks: there when the dump was made, a file in the restored
            // tree, a name a temporary key can be kept under).
            // Or one the source's dump found opening it though crypttab
            // doesn't name it (`content.key_files`, load/lukskeys.rs), back
            // in the source's key slot at its cost.
            let (k, hook, untabbed): (String, bool, Option<UntabbedKey>) = match tab
                .as_ref()
                .and_then(|e| s(e, "key_file"))
                .filter(|k| !matches!(k.as_str(), "none" | "-" | ""))
            {
                Some(k) => (k, false, None),
                None if tab.as_ref().is_some_and(|e| Self::keyctl_key(e).is_some())
                    || temp_key_name(&open_as).is_none() =>
                {
                    continue;
                }
                None => match self.untabbed_key(&name, &open_as) {
                    Some(Untabbed::Add(u)) => (u.path.clone(), true, Some(u)),
                    _ => continue,
                },
            };
            let under = self
                .layout
                .slaves(&name)
                .first()
                .and_then(|u| self.names.dev(u))
                .unwrap_or_default();
            // The recorded slot and cost (none for crypttab's key file, or
            // a hook's the dump didn't record: as before).
            let slot_opts = untabbed.as_ref().map(UntabbedKey::add_options).unwrap_or_default();
            // The key file is read as the restored system reads it: every
            // link on its path followed inside T, as a chroot at T would
            // (crate::keylink: `bko-holt key-path`), never in the rescue
            // system, whose own file cryptsetup would otherwise make a
            // keyslot of.  `$k` is the file that names.  One it can't read
            // fails the step before any keyslot changes (keylink::or_fail),
            // as a missing key file always did; with --key-file, one
            // refused with a link on its path gets no keyslot instead, once
            // --key-file's key opens the container, keyslot N with
            // crypttab's key-slot=N (`Kept::Given`).
            // A recorded key file is the one the dump tried: a regular
            // file in the restored tree, reached through no link
            // (`--expect` itself).  Anything else gets no key slot, and a
            // warning the terminal sees; the step goes on (the temporary
            // key is still removed, the new passphrase's slot stays):
            // crypttab doesn't name the file, and nothing at boot needs it.
            // So too dracut's install_items file, whose keyslot only the
            // dump's test gives (`dracut_key.opens`); mkinitcpio's FILES=
            // file the dump didn't record is the hook's, as before.
            let dracut_hook = self.hook_by_dracut();
            let recorded = untabbed.as_ref().is_some_and(|u| u.recorded || (u.hook && dracut_hook));
            let skipped = format!("{open_as}: the restored {k} is not a regular file in the restored tree reached through no link (above): no key slot of it is added");
            let e = tab.unwrap_or(Value::Null);
            // A kept header (luks_keep_header) has the source's keyslots,
            // its key file's among them: nothing to add.
            if self
                .layout
                .slaves(&name)
                .first()
                .is_some_and(|u| crate::luksheader::kept(&self.layout.v, u).is_some())
            {
                continue;
            }
            // Made with --key-file's key: that keyslot stays (it's how the
            // restore was opened, and BackShot1's typed passphrase), and the
            // restored key file gets one beside it, as the source had (Manjaro's
            // Calamares: the passphrase, and /crypto_keyfile.bin, which its
            // initramfs carries and opens / with).  Not when it already opens
            // the container (--key-file's bytes are the key file's): no second
            // keyslot of the same key.  A key in systemd's path:device form
            // (BackShot1's drive unlock) is on another device, and one under
            // /dev (a raw key device, a USB stick's by-id name), /proc, /sys
            // or /run isn't in the restored tree: nothing to add, as before.
            // crypttab's keyfile-offset= and keyfile-size= say which bytes of
            // the file are the key: the keyslot is made of those.
            let slice: Vec<(&str, String)> = e
                .get("options")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter_map(|o| o.split_once('='))
                .filter(|(n, _)| matches!(*n, "keyfile-offset" | "keyfile-size"))
                .map(|(n, v)| (n, v.to_string()))
                .collect();
            // crypttab's key-slot=N names the key file's keyslot (luks left
            // it free): made there, and tested there alone, since one in
            // another keyslot doesn't open it at boot.  Not the encrypt
            // hook's file, which crypttab doesn't name.
            let header = self
                .layout
                .slaves(&name)
                .first()
                .and_then(|u| self.layout.content(u))
                .cloned()
                .unwrap_or(Value::Null);
            let version = s(&header, "version").unwrap_or_else(|| "2".into());
            let pin = crypttab_key_slot(&e, &version).ok().flatten().filter(|_| !hook);
            // The keyslot costs what the source's did (key_file_keyslot_cost),
            // not what cryptsetup benchmarks here.  A key file the dump
            // found in its own keyslot has that keyslot's cost already
            // (`slot_opts`, load/lukskeys.rs): that one, not a guess; so
            // crypttab's, with its number, where the dump recorded it.
            let tabbed = if hook { None } else { self.tabbed_key(&name, &k, pin, self.opts.key_file(&open_as).is_some()) };
            let recorded_cost = untabbed.as_ref().is_some_and(|u| !u.cost.is_empty());
            let mut new_slice: String = (if recorded_cost {
                Vec::new()
            } else if let Some((_, cost)) = &tabbed {
                cost.clone()
            } else {
                key_file_keyslot_cost(&header, &version, pin)
            })
                .iter()
                .map(|a| format!(" {}", shell_quote(a)))
                .collect();
            new_slice.extend(
                slice
                    .iter()
                    .map(|(n, v)| format!(" --new-{n}={}", shell_quote(v))),
            );
            if let Some(n) = pin.or(tabbed.and_then(|(n, _)| n)) {
                new_slice.push_str(&format!(" --key-slot={n}"));
            }
            let key_test = |key: &str, u: &str, opens: &str, not: &str| match pin {
                Some(n) => luks_key_test_slot(key, n, u, opens, not),
                None => luks_key_test(key, u, opens, not),
            };
            let test_slice: String = slice
                .iter()
                .map(|(n, v)| format!(" --{n}={}", shell_quote(v)))
                .collect();
            let of_hook = match &untabbed {
                Some(u) => format!(" ({})", self.untabbed_origin(u)),
                None => String::new(),
            };
            if let Some(given) = self.opts.key_file(&open_as) {
                // Not a file in the restored tree (Debian's keyscript=
                // takes a name in the key field, decrypt_derived's or
                // decrypt_keyctl's): --key-file's keyslot is the one.
                if k.contains(':')
                    || !k.starts_with('/')
                    || ["/dev/", "/proc/", "/sys/", "/run/"]
                        .iter()
                        .any(|d| k.starts_with(d))
                {
                    continue;
                }
                if !safe_target_subpath(&k) {
                    self.problem_once(format!(
                        "{open_as}: crypttab key file {k:?} isn't a path under the target"
                    ));
                    continue;
                }
                // crypttab's key file behind a link the dump found the
                // restored boot can't read: no keyslot of it, as the plan's
                // note says (luks); --key-file's opens it.
                if untabbed.is_none() && key_file_link_refusal(&e, &k).is_some() {
                    continue;
                }
                let (r, g, u) = (keylink::VAR, shell_quote(given), shell_quote(&under));
                let tmp = temp_key_name(&open_as).map(|n| format!("{RUN_DIR}/keys/{n}"));
                // A luksAddKey that fails ends the step there, with its
                // status: nothing after it (the temporary key's removal)
                // runs on a keyslot that isn't there (given_add_failed).
                let add_failed = given_add_failed(given, &under, &open_as, &k, tmp.as_deref());
                let add = key_test(&format!("{r}{test_slice}"), &u, ":", &format!("cryptsetup luksAddKey --key-file={g}{new_slice}{slot_opts} {u} {r} || {add_failed}"));
                // A format stage without --key-file made the container
                // with a temporary key (luks): once the key file's keyslot
                // is in place (it opens UNDER, in keyslot N with crypttab's
                // key-slot=N), that key's keyslot is removed, as the
                // boot stage without --key-file does, so the restored
                // container has the source's keyslots, not one more of a
                // random key nobody has (given_temp_key_removal: only
                // while the key is there; none at all after a format
                // stage with --key-file).  A recorded key file's keyslot
                // is the dump's, not crypttab's N: any keyslot it opens.
                let keep_slot = pin
                    .filter(|_| untabbed.is_none())
                    .map(|n| format!(" --key-slot={n}"))
                    .unwrap_or_default();
                let keep_test = format!("cryptsetup open --test-passphrase{keep_slot} --key-file={r}{test_slice} {u}");
                let body = match &tmp {
                    Some(x) => format!(
                        "{add}; {}",
                        given_temp_key_removal(x, &g, &under, &open_as, &format!("the restored key file {k}"), &keep_test, true, true)
                    ),
                    None => add,
                };
                // A recorded key file refused (no keyslot of it): the
                // temporary key goes once --key-file's key opens UNDER
                // (any keyslot: a recorded key's isn't crypttab's N), as
                // with crypttab's key file refused for a link (or_fail);
                // --key-file's key not opening it, a `warning:` that the
                // temporary key's keyslot stays.  Only while the run has
                // the temporary key: no cryptsetup command else.
                let refused = tmp
                    .as_ref()
                    .map(|x| {
                        given_temp_key_removal(
                            x,
                            &g,
                            &under,
                            &open_as,
                            "--key-file's key",
                            &format!("cryptsetup open --test-passphrase --key-file={g} {u}"),
                            false,
                            false,
                        )
                    })
                    .unwrap_or_default();
                // A recorded key file it can't read: no keyslot, a
                // warning (another keyslot opens it: --key-file's, or with
                // the temporary key the new passphrase the format stage
                // asked for beside it, luks's `ask`).  Crypttab's or the
                // hook's: the step fails, as a missing key file always
                // did, before any keyslot changes; one behind a link
                // instead warns and adds none, once --key-file's key opens
                // it (keylink::Kept::Given), as the plan's note does for a
                // link the dump found.  With crypttab's key-slot=N it must
                // open keyslot N, the only one the restored boot tries: the
                // format stage, which saw no link, left N free for the key
                // file and put --key-file's key elsewhere, so the step
                // fails instead, nothing changed.
                // The temporary key goes once a key the user keeps is
                // shown to open UNDER: after the key file's keyslot, or,
                // the key file refused with a link, once --key-file's key
                // opens it (or_fail), or, a recorded key file refused,
                // once --key-file's key opens it (`refused`).
                let step = if recorded {
                    Cmd::new(&["sh", "-c", &keylink::or_warn_else(t, &k, &open_as, true, &skipped, &body, &refused)]).warns()
                } else {
                    Cmd::new(&["sh", "-c", &keylink::or_fail(t, &k, &open_as, &under, keylink::Kept::Given(&g, pin, tmp.as_deref()), &body)]).warns()
                };
                out.push(
                    step.why(format!("{open_as}: the restored key file {k}{of_hook}, a keyslot beside --key-file's, unless it opens {under} already; a temporary key a format stage without --key-file left is then removed while this run has it (after a reboot since the format stage, check cryptsetup luksDump {under} for a keyslot of it left)"))
                        .key_step()
                        // (given_temp_key_removal warns.)
                        .may_lack(&["cmp"]),
                );
                continue;
            }
            // The format stage made the container with a temporary key and
            // refused these already (luks): said again in case its crypttab
            // lookup differs, never skipped with the temporary key the only one.
            if !restorable_key_file(&k) {
                self.problem_once_coded(needs_key_file(&open_as, &k));
                continue;
            }
            if let Some(why) = untabbed.is_none().then(|| key_file_link_refusal(&e, &k)).flatten() {
                self.problem_once_coded(needs_key_file_link(&open_as, &k, &why));
                continue;
            }
            let Some(safe_open) = temp_key_name(&open_as) else {
                self.problem_once_coded(Problem::new(ProblemCode::KeyNameUnusable, format!("{open_as}: a LUKS name bko-holt can't keep a temporary key under: give --key-file {open_as}=FILE")).with("name", &open_as));
                continue;
            };
            let tmp = format!("{RUN_DIR}/keys/{safe_open}");
            // GRUB reads /boot through it, or the key file is the encrypt
            // hook's: assemble gave it a passphrase of its own beside the
            // temporary key (luks).  Should the temporary key be gone by
            // now (a reboot cleared RUN_DIR, and the container was opened
            // with that passphrase), cryptsetup asks for the passphrase
            // instead of failing without it.
            if hook || (Self::keyctl_key(&e).is_none() && self.grub_reads_boot_through(&name)) {
                let beside = if hook {
                    "the new passphrase"
                } else {
                    "the passphrase GRUB asks for"
                };
                let (r, x, u) = (keylink::VAR, shell_quote(&tmp), shell_quote(&under));
                // Run again (a boot stage tried again before its key
                // steps all ran) it adds no second keyslot of the same key
                // and removes the temporary one only while it still opens.
                let add = key_test(&format!("{r}{test_slice}"), &u, ":", &format!("if [ -e {x} ]; then cryptsetup luksAddKey --key-file={x}{new_slice}{slot_opts} {u} {r}; else cryptsetup luksAddKey{new_slice}{slot_opts} {u} {r}; fi || exit"));
                // With the temporary key gone, a `warning:` that a
                // keyslot of it may be left (temp_key_removal): the step
                // `warns` for it.
                let remove = temp_key_removal(&tmp, &open_as, &under, t, &k, &test_slice);
                // A recorded key file it can't read: no keyslot, a
                // warning, the temporary key removed still.  Crypttab's
                // (GRUB's cryptodisk) or the hook's: the step fails before
                // the temporary key is removed.
                let script = if recorded {
                    format!("{}; {remove}", keylink::or_warn(t, &k, &open_as, true, &skipped, &add))
                } else {
                    keylink::or_fail(t, &k, &open_as, &under, keylink::Kept::TempOr(beside, pin), &format!("{add}; {remove}"))
                };
                let step = Cmd::new(&["sh", "-c", &script])
                    .why(format!("{open_as}: the restored key file {k}{of_hook}, a keyslot beside {beside} (unless it opens {under} already), added with the temporary key, which is then removed (or, with it gone, with that passphrase, asked for)"))
                    .key_step();
                out.push(step.warns());
                continue;
            }
            // Each step can run again (a boot stage tried again before its
            // key steps all ran): no second keyslot of the same key, and
            // the temporary key removed only while it still opens.
            // The first fails, before any keyslot is added, on a key file
            // the restored system couldn't read (crate::keylink): the
            // second then never runs, and the temporary key stays.
            let (r, x, u) = (keylink::VAR, shell_quote(&tmp), shell_quote(&under));
            out.push(
                Cmd::new(&["sh", "-c", &keylink::or_fail(t, &k, &open_as, &under, keylink::Kept::Temp(pin), &key_test(&format!("{r}{test_slice}"), &u, ":", &format!("cryptsetup luksAddKey --key-file={x}{new_slice} {u} {r}")))])
                    .why(format!("{open_as}: the restored key file {k}, unless it opens {under} already"))
                    .key_step(),
            );
            // With the temporary key gone (the step before added no
            // keyslot of it then: the restored key file opened UNDER
            // already), a `warning:` that a keyslot of it may be left
            // (temp_key_removal).
            out.push(
                Cmd::new(&["sh", "-c", &temp_key_removal(&tmp, &open_as, &under, t, &k, &test_slice)])
                    .why(format!("{open_as}: the temporary key, removed while it still opens {under}"))
                    .key_step()
                    .warns(),
            );
        }
        out
    }

    /// `bko-holt rewrite` for --reformat (rewrite.rs): first the restored
    /// files that name the old filesystems, before the initramfs and the
    /// loader are made from them; with CHECK, at the end, the initramfs read
    /// back for the new type's module, and what's left of the old type listed.
    fn rewrite_cmd(&self, check: bool) -> Option<Cmd> {
        if self.opts.reformats.is_empty() {
            return None;
        }
        let exe = std::env::current_exe()
            .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
        let mut a = vec![
            exe,
            "rewrite".into(),
            self.opts.layout.clone(),
            self.opts.target.clone(),
        ];
        if check {
            a.push("--check".into());
        }
        for (m, ty) in &self.opts.reformats {
            a.push("--reformat".into());
            a.push(format!("{m}={ty}"));
        }
        let why = if check {
            "--reformat: the initramfs has the new type's module; what's left of the old type, listed"
        } else {
            "--reformat: fstab and the kernel command lines for the new filesystem"
        };
        Some(Cmd {
            argv: a,
            why: Some(why.into()),
            ..Cmd::default()
        })
    }

    /// `atimes_cmd_in` for this layout (Ubuntu Core's tree is under T/run/mnt,
    /// Tiny Hat's ESP and TINYHAT under T/run/tinyhat, Puppy's ESP under
    /// T/run/puppy).
    pub(crate) fn atimes(&self, t: &str, what: &str) -> String {
        let keep = if super::snapcore::of(&self.layout.v).is_some() {
            Some("mnt")
        } else if super::tinyhat::of(&self.layout.v).is_some() {
            Some("tinyhat")
        } else if super::puppy::of(&self.layout.v).is_some() {
            Some("puppy")
        } else if super::easyos::of(&self.layout.v).is_some() {
            Some("easyos")
        } else {
            None
        };
        atimes_cmd_in(t, what, &self.ro_shared(), &self.atime_dirs(), keep)
    }

    /// The step of `atimes` WHAT ("before", "if-missing" or "restore"), run
    /// with bash (pipefail, and the after list's process substitution).
    pub(crate) fn atimes_cmd(&self, t: &str, what: &str) -> Cmd {
        let why = match what {
            "before" => "the atimes the restore set, for boot to put back after its reads",
            "if-missing" => "the restored atimes (the restore stage lists them), to put back after this stage's reads",
            _ => "the atimes this stage's reads changed, put back",
        };
        Cmd::new(&["bash", "-c", &self.atimes(t, what)]).why(why)
    }

    /// The dump's `storage.btrfs` entry of the filesystem on source device
    /// DEV.
    pub(crate) fn btrfs_fs_on(&self, dev: &str) -> Option<Value> {
        self.layout
            .arr(&["storage", "btrfs"])
            .iter()
            .find(|fs| {
                fs.get("devices")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .any(|d| d.as_str() == Some(dev))
            })
            .cloned()
    }

    /// Whether some fstab line mounting the btrfs FS gives a `compress`
    /// option (compress=, compress-force=).
    pub(crate) fn btrfs_fstab_compresses(&self, fs: &Value) -> bool {
        let devs: Vec<&str> = fs
            .get("devices")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        self.layout.arr(&["storage", "fstab"]).iter().any(|e| {
            may_mount_btrfs(e)
                && s(e, "resolves_to").is_some_and(|d| devs.contains(&d.as_str()))
                && s(e, "options").is_some_and(|o| {
                    o.split(',').any(|x| {
                        x == "compress"
                            || x.starts_with("compress=")
                            || x.starts_with("compress-force")
                    })
                })
        })
    }

    /// Whether the btrfs FS, or a subvolume of it, has a compression
    /// property (`btrfs property get -t i`'s, its root directory's).
    pub(crate) fn btrfs_has_compression_property(fs: &Value) -> bool {
        let has = |v: Option<&Value>| {
            v.and_then(|p| p.get("compression"))
                .and_then(Value::as_str)
                .is_some_and(|c| !c.is_empty() && c != "none")
        };
        has(fs.at(&["top_level", "properties"]))
            || fs
                .get("subvolumes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .any(|v| has(v.get("properties")))
    }

    /// The superblock content (probe's) of the btrfs FS: its first device's.
    pub(crate) fn btrfs_super(&self, fs: &Value) -> Option<Value> {
        let uuid = s(fs, "uuid")?;
        self.leaves().into_iter().map(|(_, c)| c).find(|c| {
            s(c, "type").as_deref() == Some("btrfs")
                && s(c, "uuid").is_some_and(|u| u.eq_ignore_ascii_case(&uuid))
        })
    }

    /// Whether the restore writes the btrfs FS through `compress-force=zstd`
    /// (docs/design/steamos.md, "The read-only top level and compression"):
    /// its superblock has `compress_zstd`, and neither a compression
    /// property nor an fstab `compress` option says how it got there, so
    /// something mounted it compressed that the restore can't see.  Without
    /// it the files would come back uncompressed and may not fit.  `SteamOS`'s
    /// two rootfs always are (`steamos_mounts`), whose top level has a
    /// property (`compression=zstd`).  A filesystem whose
    /// fstab says compress (every corpus dump with `compress_zstd`) keeps
    /// fstab's options as they are.
    pub(crate) fn btrfs_forces_zstd(&self, fs: &Value) -> bool {
        let feature = |c: Option<&Value>| {
            c.and_then(|c| c.get("features"))
                .and_then(Value::as_array)
                .is_some_and(|f| f.iter().any(|x| x.as_str() == Some("compress_zstd")))
        };
        if super::steamos::is_rootfs(&self.layout.v, fs) {
            return true;
        }
        (feature(self.btrfs_super(fs).as_ref()) || feature(Some(fs)))
            && !Self::btrfs_has_compression_property(fs)
            && !self.btrfs_fstab_compresses(fs)
    }

    /// Two btrfs of one fsid (a cloned partition or disk: storage.btrfs
    /// lists each for itself): load finds a btrfs by its fsid, so it can't
    /// make both.  `SteamOS`'s two rootfs have a problem of their own.  One
    /// on raw devices alone isn't made (its bytes come back as they were),
    /// so it is no twin of the other: `Layout::from_json` leaves such a
    /// one out beside a btrfs load makes (audit b1 rerun, U1), and two of
    /// them are made by neither.
    fn btrfs_twin_problems(&mut self) {
        let fss = self.layout.arr(&["storage", "btrfs"]).to_vec();
        let raw = super::layout::raw_device_names(&self.layout.v);
        let made = |f: &Value| !super::layout::btrfs_all_raw(f, &raw);
        let on = |f: &Value| {
            f.get("devices")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        };
        let rootfs = |f: &Value| super::steamos::is_rootfs(&self.layout.v, f);
        let mut found = Vec::new();
        for (i, a) in fss.iter().enumerate() {
            let Some(uuid) = s(a, "uuid") else { continue };
            for b in &fss[i + 1..] {
                if s(b, "uuid").is_some_and(|u| u.eq_ignore_ascii_case(&uuid))
                    && !(rootfs(a) && rootfs(b))
                    && made(a)
                    && made(b)
                {
                    found.push(format!("btrfs {uuid}: two separate filesystems have this fsid ({} and {}), and a restore finds a btrfs by its fsid; dump the source again with --exclude-disk naming a clone's disk, or give one a new fsid on the source (btrfstune -u) and dump again", on(a), on(b)));
                }
            }
        }
        for p in found {
            self.problem_once(p);
        }
    }

    /// What the dump couldn't read of each btrfs, for a tool that failed:
    /// a note for what the restore goes on without (the user, 2026-12-22),
    /// and for a default subvolume taken from the source's mounts; a problem
    /// for one that isn't known where fstab mounts it, and for a name that load
    /// can't make a subvolume by.
    fn btrfs_unread(&mut self) {
        use super::layout::{ASSUMED, default_unread, mounts_of_the_default, name_problems};
        use crate::report::{COMPRESSION_UNREAD, some_of};
        for p in name_problems(&self.layout.v) {
            self.problem_once(p);
        }
        for fs in self.layout.arr(&["storage", "btrfs"]).to_vec() {
            let uuid = s(&fs, "uuid").unwrap_or_default();
            let top = fs.get("top_level");
            let named = |f: &dyn Fn(&Value) -> bool, top_too: bool| -> Vec<String> {
                fs.get("subvolumes")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter(|v| f(v) && self.not_made_kind(&fs, v).is_none()) // not made
                    .filter_map(|v| {
                        s(v, "path").map(|p| p.trim_start_matches("<FS_TREE>/").to_string())
                    })
                    .chain(
                        top.filter(|t| top_too && f(t))
                            .map(|_| "the top level".to_string()),
                    )
                    .collect()
            };
            // SteamOS's rootfs has a problem of its own.
            let ro = named(
                &|v| v.get("readonly") == Some(&Value::Null),
                !super::steamos::is_rootfs(&self.layout.v, &fs),
            );
            let compression = named(
                &|v| v.get(COMPRESSION_UNREAD) == Some(&Value::Bool(true)),
                true,
            );
            let slots = named(&|v| v.get(ASSUMED).is_some(), false);
            if !ro.is_empty() {
                self.notes.push(format!("btrfs {uuid}: WARNING: the dump couldn't read whether {} was read-only: restored writable (`btrfs property set -ts PATH ro true` makes one read-only)", some_of(&ro)));
            }
            if !slots.is_empty() {
                self.notes.push(format!("btrfs {uuid}: WARNING: the dump couldn't read whether {} was read-only: restored read-only, as transactional-update keeps every slot", some_of(&slots)));
            }
            if !compression.is_empty() {
                self.notes.push(format!("btrfs {uuid}: WARNING: the dump couldn't read the compression property of {}: restored without one (`btrfs property set PATH compression TYPE` sets it)", some_of(&compression)));
            }
            if fs.at(&["qgroups", "error"]).is_some() {
                self.notes.push(format!("btrfs {uuid}: WARNING: the dump couldn't read its quota groups and limits: quotas are on, without them (`btrfs qgroup limit` sets one)"));
            }
            let default = fs.get("default_subvolume");
            if default.is_some_and(|d| d.get(ASSUMED).is_some()) {
                let path = default.and_then(|d| s(d, "path")).unwrap_or_default();
                let what = if path.is_empty() {
                    "the top level".to_string()
                } else {
                    path
                };
                self.notes.push(format!("btrfs {uuid}: WARNING: the dump couldn't read its default subvolume: taken is {what}, which the source had mounted"));
            } else if default_unread(&fs) {
                match mounts_of_the_default(&self.layout.v, &fs).first() {
                    Some(at) => self.problem_once(format!("btrfs {uuid}: the dump couldn't read its default subvolume, which fstab mounts at {at}, and the subvolume mounted there isn't in the dump's list: dump again")),
                    None => self.notes.push(format!("btrfs {uuid}: WARNING: the dump couldn't read its default subvolume: it's left the top level")),
                }
            }
        }
        if self.layout.v.at(&["boot", "initramfs", ASSUMED]).is_some() {
            self.notes.push("WARNING: the backup's package list is empty: the initramfs is made again with dracut, this system's own tool; if the source had no dracut, the boot stage fails".into());
        }
    }

    /// The plan problem for a btrfs whose top level's files can't fit the
    /// filesystem as the restore writes them: uncompressed (the dump's
    /// `top_level.uncompressed_bytes`) where nothing compresses them, else
    /// at the source's ratio (its superblock's `bytes_used`), against the
    /// smaller of its device's `total_bytes` and the partition holding it.
    /// Before anything is partitioned: it's a plan problem.  Of a dump that
    /// measured the live system, load/space.rs says it instead; and with
    /// --no-space-check it is a warning.
    fn btrfs_fit_problems(&mut self) {
        for fs in self.layout.arr(&["storage", "btrfs"]).to_vec() {
            let live = fs.at(&["space", "live_bytes"]);
            if live.and_then(Value::as_u64).is_some() {
                continue;
            }
            let Some(unc) = fs
                .at(&["top_level", "uncompressed_bytes"])
                .and_then(Value::as_u64)
            else {
                continue;
            };
            let Some(sb) = self.btrfs_super(&fs) else {
                continue;
            };
            let devs: Vec<String> = fs
                .get("devices")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
            let first = devs.first().cloned().unwrap_or_default();
            // bytes_used is the whole filesystem's: against all its devices
            // (the superblock's own total_bytes, and every partition), not
            // the first one's alone.
            let parts: Vec<u64> = devs
                .iter()
                .filter_map(|n| {
                    self.layout
                        .disks
                        .iter()
                        .flat_map(|d| d.parts.iter().map(move |p| (p, d.sector_size.max(512))))
                        .find(|(p, _)| &p.name == n)
                        .map(|(p, ss)| p.sectors * ss)
                })
                .collect();
            let part =
                (parts.len() == devs.len() && !parts.is_empty()).then(|| parts.iter().sum::<u64>());
            let fs_total = if devs.len() > 1 {
                sb.get("total_bytes").and_then(Value::as_u64)
            } else {
                sb.at(&["device", "total_bytes"]).and_then(Value::as_u64)
            };
            let size = [fs_total, part]
                .into_iter()
                .flatten()
                .filter(|&n| n > 0)
                .min();
            let Some(size) = size else { continue };
            let compressed = self.btrfs_forces_zstd(&fs)
                || Self::btrfs_has_compression_property(&fs)
                || self.btrfs_fstab_compresses(&fs);
            let need = if compressed {
                sb.get("bytes_used").and_then(Value::as_u64).unwrap_or(0)
            } else {
                unc
            };
            if need > size {
                let uuid = s(&fs, "uuid").unwrap_or_default();
                let text = format!(
                    "btrfs {uuid}: its top level's files take {} {}, more than its {} ({}): the restore can't fit them",
                    crate::report::human(need),
                    if compressed { "at the source's compression ratio" } else { "uncompressed, and nothing would compress them" },
                    crate::report::human(size),
                    first
                );
                if self.opts.no_space_check {
                    self.notes.push(format!("WARNING: {text}; it goes on, as --no-space-check was given"));
                } else {
                    self.problem_once(text);
                }
            }
        }
    }

    /// How every Linux boot stage ends (ostree's too, load/ostree.rs): the
    /// atimes put back, then the read-only btrfs subvolumes made so.
    pub(crate) fn boot_tail(&mut self, t: &str) -> Vec<Cmd> {
        let mut out = Vec::new();
        // Last but for read-only flags: nothing may read the tree after this.
        out.push(self.atimes_cmd(t, "restore"));
        // Read-only btrfs subvolumes: set now that the restore filled them,
        // and after the atimes are put back (touch can't on a read-only one).
        for fs in self.layout.arr(&["storage", "btrfs"]).to_vec() {
            let uuid = s(&fs, "uuid").unwrap_or_default();
            let plan = self.btrfs.get(&uuid).cloned().unwrap_or_default();
            let ro: Vec<String> = fs
                .get("subvolumes")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter(|v| v.get("readonly").and_then(Value::as_bool) == Some(true))
                .filter(|v| self.not_made_kind(&fs, v).is_none()) // not made
                .filter_map(|v| {
                    s(v, "path").map(|p| p.trim_start_matches("<FS_TREE>/").to_string())
                })
                .filter(|p| !plan.is_shared(p)) // the restore stage did those
                .collect();
            // The top level's own ro (docs/design/steamos.md, S3): last, once
            // the subvolumes under it are done.
            let top_ro = fs.at(&["top_level", "readonly"]).and_then(Value::as_bool) == Some(true);
            if ro.is_empty() && !top_ro {
                continue;
            }
            let Some(dev) = self.btrfs_dev(&uuid, Some(&fs)) else {
                continue;
            };
            let top = btrfs_top(&uuid);
            // The format stage makes TOP only for a btrfs with subvolumes
            // (SteamOS's rootfs has none), and a fresh rescue boot before
            // --only boot has none of it.
            if top_ro {
                out.push(Cmd::new(&["mkdir", "-p", &top]));
            }
            out.push(Cmd::new(&[
                "mount",
                "-t",
                "btrfs",
                "-o",
                "subvolid=5",
                &dev,
                &top,
            ]));
            for p in ro {
                out.push(Cmd::new(&[
                    "btrfs",
                    "property",
                    "set",
                    "-ts",
                    &format!("{top}/{p}"),
                    "ro",
                    "true",
                ]));
            }
            if top_ro {
                out.push(
                    Cmd::new(&["btrfs", "property", "set", "-ts", &top, "ro", "true"])
                        .why("the top level (subvolume 5) read-only, as the source's was"),
                );
            }
            out.push(Cmd::new(&["umount", &top]));
        }
        out
    }

    /// grub.cfg remade, with the LANG the source's was made with: it
    /// decides whether grub.cfg loads gettext and sets lang.  Debian and its
    /// derivatives have update-grub; Arch and Fedora run grub-mkconfig.
    fn update_grub(&self, t: &str) -> Cmd {
        let lang = match self.layout.str_at(&["boot", "grub", "grub_cfg", "lang"]) {
            Some(l) if !l.is_empty() => format!("LANG={l}.UTF-8"),
            _ => "LANG=C".to_string(),
        };
        if matches!(self.layout.str_at(&["os", "id"]), Some(id) if DEBIAN_GRUB_IDS.contains(&id)) {
            return Cmd::new(&["chroot", t, "env", &lang, "update-grub"]);
        }
        let cfg = format!("{}/grub.cfg", self.grub_dir());
        Cmd::new(&[
            "chroot",
            t,
            "env",
            &lang,
            self.grub_tool("mkconfig"),
            "-o",
            &cfg,
        ])
    }

    /// grub.cfg remade with os-prober out of the way: in the rescue system
    /// it would find the rescue system's own disks and list them.
    pub(crate) fn remake_grub_cfg(&self, t: &str, out: &mut Vec<Cmd>) {
        let (off, on) = super::qubes::os_prober_off(t, self.is_pclinuxos());
        out.push(
            Cmd::new(&["sh", "-c", &off])
                .why("os-prober off: it would list the rescue system's disks"),
        );
        out.push(self.update_grub(t));
        out.push(Cmd::new(&["sh", "-c", &on]));
    }

    /// The type of the filesystem fstab mounts `dir` (an absolute path) on:
    /// its deepest mount at or above it.  As the line has it (`auto` too), but
    /// for a btrfs's.
    fn fstab_type_of(&self, dir: &str) -> Option<String> {
        self.layout
            .arr(&["storage", "fstab"])
            .iter()
            .filter(|e| !self.is_gone(e))
            .filter_map(|e| {
                let is_btrfs = mounts_btrfs(&self.layout.v, e);
                let ty = is_btrfs.then(|| "btrfs".to_string());
                Some((s(e, "file")?, ty.or_else(|| s(e, "type"))?))
            })
            .filter(|(f, ty)| {
                ty != "swap"
                    && (f == "/"
                        || dir == f
                        || dir.starts_with(&format!("{}/", f.trim_end_matches('/'))))
            })
            .max_by_key(|(f, _)| f.len())
            .map(|(_, ty)| ty)
    }

    /// `AnduinOS` with its own GRUB on the ESP, signed with the machine's MOK:
    /// the dump found the MOK beside anduinos-grub (boot.loader.mok), or the
    /// firmware booted shim and anduinos-grub is installed.
    /// Solus's ESP mounted at /boot in the target, as it was when the dump
    /// was made (boot.esps' `mounted_at` /boot, `in_fstab` false), with its
    /// mount's options; fstab has no line for it.
    fn solus_esp_mount(&mut self) -> Vec<(String, Cmd)> {
        let target = self.opts.target.clone();
        let esp = self
            .layout
            .arr(&["boot", "esps"])
            .iter()
            .find(|e| s(e, "mounted_at").as_deref() == Some("/boot"))
            .and_then(|e| s(e, "device"));
        let Some(src) = esp else {
            self.problems.push("Solus: no ESP was mounted at /boot when the dump was made, so the restore has nowhere to put the kernels and the loader".into());
            return Vec::new();
        };
        let Some(dev) = self.names.dev(&src) else {
            self.problems
                .push(format!("Solus: its ESP {src} (at /boot) isn't restored"));
            return Vec::new();
        };
        let opts = self
            .layout
            .arr(&["storage", "mounts"])
            .iter()
            .find(|m| s(m, "target").as_deref() == Some("/boot"))
            .and_then(|m| s(m, "options"))
            .map_or_else(|| "defaults".into(), |o| mount_options(&o));
        self.notes.push(format!("Solus: its ESP {src} is mounted at /boot for the restore, though fstab has no line for it (clr-boot-manager mounts it when it needs it)"));
        vec![(
            "/boot".into(),
            Cmd::new(&[
                "mount",
                "-t",
                "vfat",
                "-o",
                &opts,
                &dev,
                &format!("{target}/boot"),
            ]),
        )]
    }

    fn solus_cbm(&self) -> bool {
        self.layout.str_at(&["os", "id"]) == Some("solus")
            && self.layout.str_at(&["boot", "loader", "manager"]) == Some(crate::boot::CBM)
    }

    /// Solus's boot entry, as clr-boot-manager makes it ("Solus Linux
    /// Bootloader", its shim \EFI\com.solus-project\bootloaderx64.efi on
    /// the ESP that holds it), when `efi_entries` made none for that shim: a
    /// source booted from the fallback path (blank NVRAM) has none.  Last,
    /// so that it comes first in `BootOrder`.
    fn solus_entry(&mut self) -> Vec<Cmd> {
        let shim = crate::boot::CBM_SHIM;
        let loader = format!("\\{}", shim.replace('/', "\\"));
        let order: Vec<String> = self
            .layout
            .v
            .at(&["boot", "efi", "boot_order"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect();
        let on_layout = |part: &str| {
            self.layout
                .disks
                .iter()
                .any(|d| d.parts.iter().any(|p| p.name == part))
        };
        let made = self
            .layout
            .arr(&["boot", "efi", "entries"])
            .iter()
            .any(|e| {
                s(e, "number").is_some_and(|n| order.contains(&n))
                    && s(e, "file").is_some_and(|f| {
                        f.replace('/', "\\")
                            .trim_start_matches('\\')
                            .eq_ignore_ascii_case(&loader[1..])
                    })
                    && e.at(&["partition", "device"])
                        .and_then(Value::as_str)
                        .is_some_and(on_layout)
            });
        if made {
            return Vec::new();
        }
        let holds = |esp: &Value| {
            esp.at(&["contents", "files"])
                .and_then(Value::as_array)
                .is_some_and(|f| {
                    f.iter().any(|f| {
                        f.get("path")
                            .and_then(Value::as_str)
                            .is_some_and(|p| p.eq_ignore_ascii_case(shim))
                    })
                })
        };
        let Some(part) = self
            .layout
            .arr(&["boot", "esps"])
            .iter()
            .find(|e| holds(e))
            .and_then(|e| s(e, "device"))
        else {
            self.problems.push(format!("Solus: no ESP in the dump holds clr-boot-manager's shim, {shim}, so there's nothing to boot"));
            return Vec::new();
        };
        let Some((disk, num)) = self.layout.disks.iter().find_map(|d| {
            d.parts
                .iter()
                .find(|p| p.name == part)
                .map(|p| (d.name.clone(), p.number))
        }) else {
            self.notes.push(format!(
                "Solus: its ESP {part} isn't on the layout's disks; no boot entry made"
            ));
            return Vec::new();
        };
        let Some(tgt) = self.names.mapping.target_of(&disk) else {
            return Vec::new();
        };
        vec![
            efi_dedupe(&format!("/dev/{tgt}"), num, &loader),
            Cmd::new(&["efibootmgr", "--quiet", "--create", "--disk", &format!("/dev/{tgt}"), "--part", &num.to_string(), "--label", crate::boot::CBM_ENTRY, "--loader", &loader])
                .why("Solus: the boot entry clr-boot-manager makes (the source's NVRAM had none for its shim)"),
        ]
    }

    fn anduinos_signed_grub(&self, via_shim: bool) -> bool {
        self.layout.str_at(&["os", "id"]) == Some("anduinos")
            && (self
                .layout
                .v
                .at(&["boot", "loader", "mok"])
                .is_some_and(|m| !m.is_null())
                || (via_shim
                    && self
                        .layout
                        .str_at(&["boot", "packages", "anduinos-grub"])
                        .is_some()))
    }

    /// What the restored machine's firmware needs to boot `AnduinOS`'s
    /// MOK-signed GRUB: the same MOK, which only the source's machine has.
    fn anduinos_mok_note(&self) -> String {
        let cert = self
            .layout
            .str_at(&["boot", "loader", "mok", "cert"])
            .unwrap_or(crate::boot::ANDUINOS_MOK);
        let key = match self.layout.str_at(&["boot", "loader", "mok", "sha256"]) {
            Some(fp) => format!("the MOK {cert} (SHA-256 {fp})"),
            None => format!("the MOK {cert} (its fingerprint not in the dump)"),
        };
        let target = self.boot_names().grub_efi_target;
        format!(
            "AnduinOS: shim, MokManager and AnduinOS's GRUB, signed with {key}, are the restored ESP's; grub-install --target={target} isn't run (AnduinOS's is plain GRUB and would write an unsigned image), only grub.cfg is remade.  On the same machine its firmware holds the key; on other hardware with Secure Boot on, enroll it again (`mokutil --import {cert}`, then confirm it at MokManager on the next boot) or turn Secure Boot off"
        )
    }

    /// /boot/grub, or Fedora's /boot/grub2.
    pub(crate) fn grub_dir(&self) -> &str {
        self.layout
            .str_at(&["boot", "grub", "dir"])
            .unwrap_or("/boot/grub")
    }

    /// BIOS GRUB's grub-install onto DISK, in the target T; when the layout
    /// has NILFS2, through `GRUB_BIOS_NILFS2`, which makes it hide a NILFS2
    /// superblock at the disk's end from GRUB's look at the whole disk.
    fn grub_bios_install(&self, t: &str, disk: &str) -> Cmd {
        let install = [
            "chroot",
            t,
            self.grub_tool("install"),
            "--target=i386-pc",
            disk,
        ];
        if !self
            .leaves()
            .iter()
            .any(|(_, c)| s(c, "type").as_deref() == Some("nilfs2"))
        {
            return Cmd::new(&install);
        }
        let mut a = vec!["sh", "-c", GRUB_BIOS_NILFS2, "sh", disk];
        a.extend(install);
        Cmd::new(&a).why(format!("{disk}: GRUB would take a NILFS2 partition's secondary superblock, when it's the disk's last 4 KiB, for a filesystem on the whole disk, and refuse to embed core.img; while grub-install runs, that superblock's magic is cleared, then put back"))
    }

    /// grub-install / grub-mkconfig, or Fedora's grub2-*.
    pub(crate) fn grub_tool(&self, what: &str) -> &'static str {
        match (self.grub_dir() == "/boot/grub2", what) {
            (true, "install") => "grub2-install",
            (true, _) => "grub2-mkconfig",
            (false, "install") => "grub-install",
            (false, _) => "grub-mkconfig",
        }
    }

    /// The target's / remounted with the atime options the source's / was
    /// mounted with (the dump's storage.mounts), before dracut runs in the
    /// chroot.  Host-only dracut writes the root's mount options as it
    /// finds them (findmnt's OPTIONS for /) into the image's
    /// etc/cmdline.d/20-root-dev.conf as rootflags=, and the restored
    /// machine's initramfs then mounts / with them: whatever changed the
    /// rescue system's mount since the mount stage would last on the
    /// restored machine.  `BackShot1`'s diff remounts the target noatime and
    /// puts it back with remount,relatime, which a ZFS dataset ignores (it
    /// stays noatime, atime=off temporary): the Thinkpad's Ubuntu 26.10 on
    /// ZFS came back with rootflags=...,noatime,... and / noatime (run
    /// ubuntu-26.10-20261119-050205).  So `atime` with relatime or
    /// strictatime, which a ZFS dataset takes too; only the atime options:
    /// the rest of the root's options come from the same fstab line or
    /// dataset properties as the source's.  Only for dracut: no other
    /// generator records the root's options.
    fn root_atime_remount(&self, t: &str) -> Option<Cmd> {
        if self.layout.str_at(&["boot", "initramfs", "generator"]) != Some("dracut") {
            return None;
        }
        let m = self
            .layout
            .arr(&["storage", "mounts"])
            .iter()
            .find(|m| s(m, "target").as_deref() == Some("/"))?;
        let o = s(m, "options")?;
        let has = |x: &str| o.split(',').any(|y| y == x);
        let mut a = if has("noatime") {
            "noatime"
        } else if has("relatime") {
            "atime,relatime"
        } else {
            "atime,strictatime"
        }
        .to_string();
        if has("nodiratime") {
            a.push_str(",nodiratime");
        }
        Some(
            Cmd::new(&["mount", "-o", &format!("remount,{a}"), t]).why(format!(
                "/ with the source's atime options ({o}), for host-only dracut's rootflags="
            )),
        )
    }

    /// Why an old dump's package list can't be the source's (r2bugreport-4):
    /// before `boot.package_db`, dump read dpkg's database whenever there was
    /// one, then pacman's, before rpm's, so a Fedora, openSUSE or Mageia
    /// with dpkg or pacman installed recorded that list, without its
    /// kernel, initramfs generator and boot packages, and the boot stage
    /// would remake the wrong initramfs or none.  Such a list is known by
    /// what it lacks: every name an rpm database of the family records
    /// (`RPM_FAMILY_PACKAGES`), its GRUB 2, shim, SELinux policy, dracut and
    /// kernels alike; an rpm list has some of them even where its kernel
    /// flavour is one an old dump didn't record (openSUSE's
    /// kernel-default-base, EL's kernel-64k-core, Mageia's
    /// kernel-linus-latest).  Left out: PCLinuxOS and Qubes OS, a dump that
    /// has `boot.package_db`, and an empty list load gave dracut (layout.rs,
    /// `dracut_for_an_empty_list`; the user, 2026-12-22): that one names no
    /// other package manager's packages and is planned, with a note.  Nor is
    /// one meant that isn't there: a dump that couldn't read rpm's database
    /// has none, and found the generator by its program.  ostree and
    /// transactional-update systems take their own boot stage, which remakes
    /// no initramfs.
    fn foreign_package_list(&self) -> Option<String> {
        use super::layout::ASSUMED;
        if self.layout.v.at(&["boot", "package_db"]).is_some()
            || self.layout.v.at(&["boot", "initramfs", ASSUMED]).is_some()
        {
            return None;
        }
        let id = self.layout.str_at(&["os", "id"])?;
        if !matches!(
            id,
            "fedora"
                | "ultramarine"
                | "nobara"
                | "rocky"
                | "almalinux"
                | "centos"
                | "rhel"
                | "opensuse-tumbleweed"
                | "opensuse-microos"
                | "opensuse-leap"
                | "aeon"
                | "mageia"
        ) {
            return None;
        }
        let packages = self.layout.v.at(&["boot", "packages"])?;
        if crate::boot::RPM_FAMILY_PACKAGES
            .iter()
            .any(|k| packages.get(k).is_some())
        {
            return None;
        }
        Some(format!(
            "the dump's package list (boot.packages) has none of the packages an rpm database of {id} lists (GRUB 2's, shim's, selinux-policy-targeted, dracut, a kernel): an older bko-holt's dump read it from another package manager's database (dpkg's or pacman's, installed beside rpm's), so the boot stage can't tell how to remake the initramfs; dump the source again with this bko-holt"
        ))
    }

    /// Why no initramfs is remade, when the dump names no generator
    /// bko-holt load knows: update-initramfs runs only where the source has
    /// it (initramfs-tools, or the dump's `update_initramfs`), never as a
    /// guess that fails half-way through the boot stage.
    fn no_initramfs_generator(&self) -> Option<String> {
        let i = self
            .layout
            .v
            .at(&["boot", "initramfs"])
            .filter(|i| i.get("generator").is_some())?;
        let generator = s(i, "generator");
        let known = match generator.as_deref() {
            Some(
                "prebuilt" | "mkinitcpio" | "dracut" | "mkinitfs" | "booster" | "initramfs-tools",
            ) => true,
            None | Some("tiny-initramfs") => i.get("update_initramfs") == Some(&Value::Bool(true)),
            Some(_) => false,
        };
        (!known).then(|| {
            format!(
                "no initramfs generator bko-holt load knows ({}), and the source has no update-initramfs: the initramfs can't be made again, so the restored images would stay as the source's",
                match (generator, self.layout.v.at(&["boot", "packages"])) {
                    (Some(g), _) => format!("the dump says {g}"),
                    (None, Some(Value::Obj(p))) if p.is_empty() => "the dump's package list is empty".to_string(),
                    _ => match self.layout.str_at(&["boot", "packages_error"]) {
                        Some(why) => format!("the dump couldn't read the package list: {why}"),
                        None => "the dump found none".to_string(),
                    },
                }
            )
        })
    }

    /// The mkinitfs features the disks restored onto need (load/mkinitfs.rs).
    fn mkinitfs_features(&self) -> Vec<&'static str> {
        super::mkinitfs::features_of(
            self.layout
                .disks
                .iter()
                .filter_map(|d| self.names.mapping.target_of(&d.name)),
        )
    }

    /// Every initramfs remade by the source's own generator; None for one
    /// that came prebuilt with its kernel (`AerynOS`).
    fn initramfs(&self, t: &str) -> Option<Cmd> {
        Some(
            match self.layout.str_at(&["boot", "initramfs", "generator"]) {
                Some("prebuilt") => return None,
                // KaOS: linux's pacman hook remakes both images Limine boots
                // (KAOS_DRACUT); it picks dracut or mkinitcpio itself, as on
                // the source.
                Some("dracut" | "mkinitcpio")
                    if self.layout.str_at(&["os", "id"]) == Some("kaos") =>
                {
                    Cmd::new(&["chroot", t, "sh", "-c", KAOS_DRACUT])
                }
                // openmamba: host-only, each kernel's image named, as its
                // installer and kernel package run dracut
                // (OPENMAMBA_DRACUT_EACH_KERNEL).
                Some("dracut") if self.layout.str_at(&["os", "id"]) == Some("openmamba") => {
                    if self.has_crypttab() {
                        Cmd::new(&["chroot", t, "sh", "-c", OPENMAMBA_DRACUT_EACH_KERNEL_TAB])
                            .warns()
                    } else {
                        Cmd::new(&["chroot", t, "sh", "-c", OPENMAMBA_DRACUT_EACH_KERNEL])
                    }
                }
                Some("mkinitcpio") => Cmd::new(&["chroot", t, "mkinitcpio", "-P"]),
                // EndeavourOS with GRUB (eos-dracut) and Garuda
                // (garuda-dracut-support) both name each initramfs after its
                // kernel's package (/boot/initramfs-linux.img,
                // initramfs-linux-garuda.img), which dracut's own choice of path
                // would miss; their dracut-rebuild builds them, with fallbacks.
                // With a swap device, the resume module kept (DRACUT_REBUILD_RESUME).
                Some("dracut")
                    if ["eos-dracut", "garuda-dracut-support"]
                        .iter()
                        .any(|p| self.layout.str_at(&["boot", "packages", *p]).is_some()) =>
                {
                    match self.swap_device() {
                        true => Cmd::new(&["chroot", t, "sh", "-c", DRACUT_REBUILD_RESUME]),
                        false => Cmd::new(&["chroot", t, "dracut-rebuild"]),
                    }
                }
                // OpenMandriva: lsinitrd can't read its images (bsdcpio).
                Some("dracut") if self.is_openmandriva() => {
                    Cmd::new(&["chroot", t, "sh", "-c", DRACUT_EACH_KERNEL_BSDTAR])
                }
                Some("dracut") if self.has_crypttab() => {
                    Cmd::new(&["chroot", t, "sh", "-c", DRACUT_EACH_KERNEL_TAB]).warns()
                }
                Some("dracut") => Cmd::new(&["chroot", t, "sh", "-c", DRACUT_EACH_KERNEL]),
                // Alpine (load/mkinitfs.rs): with the disk driver a target needs.
                Some("mkinitfs") => super::mkinitfs::initramfs(t, &self.mkinitfs_features()),
                // PikaOS: what booster's own update-initramfs runs for each
                // kernel, without its dpkg-trigger and backup paths; host-only
                // as booster.yaml says, from the chroot's /sys (this machine's).
                // The same guard as dracut's loop.
                Some("booster") => Cmd::new(&[
                    "chroot",
                    t,
                    "sh",
                    "-c",
                    "n=0; for k in /lib/modules/*; do [ -d \"$k/kernel\" ] || continue; k=${k##*/}; booster build --force --kernel-version \"$k\" \"/boot/booster.img-$k\" || exit; n=$((n + 1)); done; [ \"$n\" -gt 0 ]",
                ]),
                // initramfs-tools picked the resume device itself (RESUME unset
                // or auto, a swap device to pick): UPDATE_INITRAMFS_RESUME.
                Some("initramfs-tools")
                    if self.swap_device()
                        && self
                            .layout
                            .str_at(&["boot", "initramfs", "resume"])
                            .is_none_or(|r| r == "auto") =>
                {
                    self.crypt_swaps_view(
                        t,
                        Cmd::new(&["chroot", t, "sh", "-c", UPDATE_INITRAMFS_RESUME]),
                    )
                }
                // A LUKS swap in crypttab: its line in the images kept too
                // (CRYPT_SWAPS_VIEW); none, update-initramfs as it is.
                Some("initramfs-tools") => self.crypt_swaps_view(
                    t,
                    Cmd::new(&["chroot", t, "update-initramfs", "-u", "-k", "all"]),
                ),
                _ => Cmd::new(&["chroot", t, "update-initramfs", "-u", "-k", "all"]),
            },
        )
    }

    /// initramfs-tools' command INNER, run inside `CRYPT_SWAPS_VIEW` when
    /// the source has a LUKS swap in crypttab (`luks_swaps`): the
    /// restored images' line for it stays in the remade ones.  Without
    /// one, INNER as it is.  The script looks for a name device-mapper
    /// escapes by the name its node has (`dm_escaped`).
    fn crypt_swaps_view(&self, t: &str, inner: Cmd) -> Cmd {
        let names = self.luks_swaps();
        if names.is_empty() {
            return inner;
        }
        let nodes = names
            .iter()
            .map(|n| (n, crate::sys::dm_escaped(n)))
            .filter(|(n, node)| *n != node)
            .map(|(n, node)| format!("({}) x={};; ", shell_quote(n), shell_quote(&node)))
            .collect::<Vec<_>>()
            .concat();
        let mut view = CRYPT_SWAPS_VIEW.to_string();
        if !nodes.is_empty() {
            view = view.replace(
                "$(readlink -f \"/dev/mapper/$x\")",
                &format!("$(case $x in {nodes}esac; readlink -f \"/dev/mapper/$x\")"),
            );
        }
        let mut argv: Vec<String> = ["sh", "-c", &view, "sh", t]
            .iter()
            .map(ToString::to_string)
            .collect();
        argv.extend(names.iter().cloned());
        argv.push("--".into());
        argv.extend(inner.argv);
        Cmd {
            argv,
            why: Some(format!(
                "initramfs-tools: {} (LUKS, a swap, in crypttab): cryptsetup's hook gives an image the resume device's line in cryptroot/crypttab, \
                 from RESUME, else from /proc/swaps, where the source had its swap on and this chroot has none\n\
                 so the restored images are read first (unmkinitramfs), and each of these whose line they have is shown in the chroot's /proc/swaps \
                 (a file of the rescue's bound over it) while the initramfs is remade, then taken away; nothing is turned on or written on the target\n\
                 a remade image set without that line is a warning",
                names.join(", ")
            )),
            warns: true,
            ..inner
        }
    }

    /// The crypttab names of the source's LUKS containers that hold a swap
    /// directly (Calamares's encrypted swap, `luks-UUID`): what an
    /// initramfs-tools image may unlock as its resume device.  Each is
    /// opened under that name by assemble.  A swap LV in a volume group
    /// on LUKS isn't one: its container is the PV's.
    fn luks_swaps(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for d in self.layout.arr(&["storage", "dm_devices"]) {
            let luks = d.at(&["dm", "target"]).and_then(Value::as_str) == Some("crypt")
                && d.at(&["dm", "crypt_type"])
                    .and_then(Value::as_str)
                    .is_some_and(|c| c.starts_with("LUKS"));
            if !luks || d.at(&["content", "type"]).and_then(Value::as_str) != Some("swap") {
                continue;
            }
            let Some(dm_name) = d.at(&["dm", "dm_name"]).and_then(Value::as_str) else {
                continue;
            };
            let Some(name) = self
                .layout
                .crypttab_entry(dm_name, d.at(&["dm", "luks_uuid"]).and_then(Value::as_str))
                .and_then(|e| s(e, "name"))
            else {
                continue;
            };
            if crate::sys::safe_dev_name(&name)
                && !name.starts_with('-')
                && !name.chars().any(char::is_whitespace)
                && !out.contains(&name)
            {
                out.push(name);
            }
        }
        out
    }

    /// Whether the source's crypttab has a line.
    pub(crate) fn has_crypttab(&self) -> bool {
        !self.layout.arr(&["storage", "crypttab"]).is_empty()
    }

    /// The dracut for one kernel and one image: PLAIN's script, or TAB's for
    /// a source with a crypttab, whose warnings the terminal gets too
    /// (`dracut_tab_warn`!).
    pub(crate) fn dracut_one(&self, t: &str, plain: &str, tab: &str, k: &str, image: &str) -> Cmd {
        let one = |script: &str| Cmd::new(&["chroot", t, "sh", "-c", script, "sh", k, image]);
        if self.has_crypttab() {
            one(tab).warns()
        } else {
            one(plain)
        }
    }

    /// Whether the source's fstab swaps on a device (not a swap file: what
    /// initramfs-tools' resume hook and dracut's resume module look for).
    fn swap_device(&self) -> bool {
        self.layout.arr(&["storage", "fstab"]).iter().any(|e| {
            s(e, "type").as_deref() == Some("swap")
                && s(e, "spec").is_some_and(|sp| !sp.starts_with('/') || sp.starts_with("/dev/"))
        })
    }

    /// A source that hibernates into a swap file (`resume_offset`= on its
    /// kernel command line, a swap file in `storage.swaps`): the restore
    /// writes the file anew, at another physical offset, and the command
    /// line comes back as it was, so the restored system refuses to
    /// hibernate (systemd finds no swap at that offset; the kernel neither)
    /// until it is set to the new one.  Said, not rewritten (audit
    /// rewrite-5): nothing is lost, hibernation just stops working.
    fn resume_offset_note(&mut self) {
        let Some(off) = self
            .layout
            .v
            .at(&["boot", "cmdline", "storage", "resume_offset"])
            .filter(|x| !x.is_null())
            // Older holt kept /proc/cmdline's newline on the last word.
            .map(|x| x.as_str().map_or_else(|| x.compact(), |v| v.trim().to_string()))
        else {
            return;
        };
        let files: Vec<String> = self
            .layout
            .arr(&["storage", "swaps"])
            .iter()
            .filter(|sw| s(sw, "type").as_deref() == Some("file"))
            .filter_map(|sw| s(sw, "file"))
            .collect();
        if files.is_empty() {
            return;
        }
        let f = &files[0];
        self.notes.push(format!(
            "hibernation: the source hibernates into its swap file ({}; resume_offset={off} on its kernel command line), which the restore writes anew at another offset, so the restored system won't hibernate until resume_offset= is set to the new one: `btrfs inspect-internal map-swapfile -r {f}` on btrfs, or the first physical_offset `filefrag -v {f}` gives on ext4 or XFS, then in the boot loader's command line (and the initramfs's own resume configuration, if it has one)",
            files.join(", ")
        ));
    }

    /// What Gentoo's support leaves out, said at plan time rather than at
    /// run time or not at all (docs/design/gentoo-finish.md, GF1 and D4): a
    /// ZFS root (dracut and the generic ZFS path, untested) and split-usr
    /// (`boot.gentoo.split_usr`; the boot stage's os-prober bind fails on
    /// it) are refused; a musl CHOST is noted as untested.
    fn gentoo_out_of_scope(&mut self) {
        if self
            .layout
            .arr(&["storage", "mounts"])
            .iter()
            .any(|m| s(m, "target").as_deref() == Some("/") && s(m, "fstype").as_deref() == Some("zfs"))
        {
            self.problems.push("Gentoo on a ZFS root isn't supported by bko-holt load (its plan would be dracut and the generic ZFS path, which no Gentoo has been tested on)".into());
        }
        if self.layout.v.at(&["boot", "gentoo", "split_usr"]).and_then(Value::as_bool) == Some(true) {
            self.problems.push("Gentoo with split /usr (/bin isn't a link into /usr) isn't supported by bko-holt load: only merged-usr, the 23.0 profiles' layout".into());
        }
        if let Some(c) = self.layout.str_at(&["boot", "gentoo", "chost"]).filter(|c| c.contains("-linux-musl")) {
            self.notes.push(format!("Gentoo on musl (CHOST {c}): untested; bko-holt load plans it as it plans a glibc Gentoo"));
        }
    }

    /// Gentoo's initramfs step (docs/design/gentoo.md, decisions 2, 3 and
    /// 6): installkernel's generator as the dump read it, with bko-holt's
    /// own commands and no Portage or Python in the chroot.  dracut makes
    /// each kernel's image under the name installkernel gives it
    /// (/boot/initramfs-K.img), named on the command line: left to itself,
    /// dracut 112 could pick /efi/MACHINE-ID/K/initrd or
    /// /lib/modules/K/initrd.  Its host-only image keeps what the restored
    /// one had and the rescue system's chroot can't show it (the modules,
    /// the resume module and resume=; and its mode and owner, which dracut's
    /// umask would make 0600: `DRACUT_ONE_IMAGE_KEEP_MODE`).  `none` makes nothing.  ugrd
    /// remakes its own (load/ugrd.rs, GF7).  Everything else is
    /// refused by name: genkernel, a unified kernel image, an
    /// installkernel layout other than grub or compat, an image at
    /// /lib/modules/K/initrd.  installkernel's .old copies come back with
    /// /boot as they were.
    fn gentoo_initramfs(&mut self, t: &str) -> Vec<Cmd> {
        let mut out = Vec::new();
        let ik = self
            .layout
            .v
            .at(&["boot", "initramfs", "installkernel"])
            .filter(|v| !v.is_null())
            .cloned();
        if let Some(ik) = &ik {
            let conf = s(ik, "conf").unwrap_or_else(|| "install.conf".into());
            match s(ik, "uki_generator").as_deref() {
                None | Some("" | "none") => {}
                Some(u) => self.problems.push(format!("Gentoo: {conf} says uki_generator={u}; bko-holt load doesn't make unified kernel images")),
            }
            match s(ik, "layout").as_deref() {
                // bls and uki: systemd-boot's (load/gentoo_bls.rs, GF5, GF8).
                Some("grub" | "compat" | "bls" | "uki") => {}
                Some(l) => self.problems.push(format!("Gentoo: {conf} says layout={l}; bko-holt load supports only installkernel's grub and compat layouts (the kernels and their images in /boot), and its bls and uki layouts with systemd-boot")),
                None => self.problems.push(format!("Gentoo: {conf} names no layout; bko-holt load supports only installkernel's grub and compat layouts (the kernels and their images in /boot), and its bls and uki layouts with systemd-boot")),
            }
        }
        for k in self
            .layout
            .arr(&["boot", "initramfs", "lib_modules_initrd"])
            .to_vec()
        {
            let k = k.as_str().unwrap_or_default();
            self.problems.push(format!("Gentoo: kernel {k} has its initramfs at /lib/modules/{k}/initrd, where bko-holt load doesn't make one"));
        }
        // systemd-boot's layouts, bls and uki: the kernels on the ESP, not
        // in /boot (load/gentoo_bls.rs; the prebuilt generic-uki is the
        // one unified kernel image kept, GF8).
        if let Some(l @ ("bls" | "uki")) = ik.as_ref().and_then(|ik| s(ik, "layout")).as_deref() {
            out.extend(self.gentoo_sd_layouts(t, l));
            return out;
        }
        // A dump without the field (no boot.initramfs.generator) recorded
        // nothing about /boot or dracut: said as that, not as "unknown".
        let generator = self
            .layout
            .str_at(&["boot", "initramfs", "generator"])
            .map(str::to_string);
        match generator.as_deref() {
            None => self.problems.push("Gentoo: the dump records no initramfs generator (no boot.initramfs.generator): bko-holt load can't tell whether the kernels have an initramfs or what made it, and remakes only dracut's (or none); dump the source again with this bko-holt".into()),
            Some("dracut") => {
                // Kernels with an initramfs in /boot, remade or not: one whose
                // modules are missing keeps its restored image, with a note.
                let mut with_image = 0;
                for k in self.layout.arr(&["boot", "kernels", "installed"]).to_vec() {
                    let Some(v) = s(&k, "version") else { continue };
                    if k.get("dir").is_some_and(|d| !d.is_null()) || k.get("initrd_bytes").is_none_or(Value::is_null) {
                        continue;
                    }
                    with_image += 1;
                    if k.get("modules_installed").and_then(Value::as_bool) != Some(true) {
                        self.notes.push(format!("Gentoo: kernel {v} has no /lib/modules/{v}, so dracut can't remake its initramfs; the restored one stays"));
                        continue;
                    }
                    let image = format!("/boot/initramfs-{v}.img");
                    out.push(self.dracut_one(t, DRACUT_ONE_IMAGE_KEEP_MODE, DRACUT_ONE_IMAGE_KEEP_MODE_TAB, &v, &image)
                        .why(format!("kernel {v}'s initramfs, by the name installkernel gives it, with the restored image's modules, resume, mode and owner")));
                }
                if with_image == 0 {
                    self.problems.push("Gentoo: the initramfs generator is dracut, but no kernel in /boot has an initramfs to remake".into());
                }
            }
            Some("none") => {
                // Kernels with an image in /boot anyway (installkernel's
                // initrd_generator=none, the images another tool's): said
                // as seen, not "they boot without one" (GF1).
                let with_image: Vec<String> = self
                    .layout
                    .arr(&["boot", "kernels", "installed"])
                    .iter()
                    .filter(|k| k.get("dir").is_none_or(Value::is_null) && k.get("initrd_bytes").is_some_and(|b| !b.is_null()))
                    .filter_map(|k| s(k, "version"))
                    .collect();
                if with_image.is_empty() {
                    self.notes.push("Gentoo: no initramfs generator (installkernel's initrd_generator=none, or no initramfs in /boot): nothing is made, and the kernels boot without one, as on the source".into());
                } else {
                    self.notes.push(format!("Gentoo: installkernel's initrd_generator=none, but /boot still has an initramfs for {}: nothing is made, and the restored images stay as they were (grub-mkconfig still lists them)", with_image.join(", ")));
                }
            }
            Some("ugrd") => out.extend(self.gentoo_ugrd(t)),
            Some("genkernel") => self.problems.push("Gentoo: the initramfs is genkernel's; bko-holt load remakes only dracut's (or none)".into()),
            // The dump's fallback when /boot has images, no install.conf
            // names their generator, and neither genkernel nor dracut is
            // installed (GF1): a dracut image in their place would be
            // another thing, and there is no dracut to make it.
            Some("unknown") => self.problems.push("Gentoo: /boot has initramfs images, but no installkernel install.conf names their generator and neither dracut nor genkernel is installed: bko-holt load can't tell what made them (a hand-made cpio, better-initramfs, ugrd without installkernel?) and remakes only dracut's (or none)".into()),
            Some(other) => self.problems.push(format!("Gentoo: initramfs generator {other} isn't one bko-holt load can run (only dracut, or none)")),
        }
        let old: Vec<String> = self
            .layout
            .arr(&["boot", "kernels", "old_copies"])
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect();
        if !old.is_empty() {
            self.notes.push(format!("Gentoo: installkernel's .old copies in /boot ({}) came back as they were: grub-mkconfig lists them, and this stage doesn't remake them", old.join(", ")));
        }
        out
    }

    /// `boot.proxmox_boot`, when the source's ESPs are proxmox-boot-tool's.
    fn proxmox_boot(&self) -> Option<&Value> {
        self.layout
            .v
            .at(&["boot", "proxmox_boot"])
            .filter(|v| !v.is_null())
    }

    /// The source devices of the ESPs that proxmox-boot-tool keeps in
    /// systemd-boot mode: `init` runs bootctl install on each, which makes
    /// its own boot entry for it.
    fn proxmox_systemd_boot_esps(&self) -> Vec<String> {
        let Some(pb) = self.proxmox_boot() else {
            return Vec::new();
        };
        pb.get("esps")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|e| s(e, "mode").as_deref() == Some("systemd-boot"))
            .filter_map(|e| s(e, "device"))
            .collect()
    }

    /// Proxmox VE's ESPs, rebuilt by their owner (docs/design/proxmox.md,
    /// decisions 3-5): format made each with its volume ID, so
    /// /etc/kernel/proxmox-boot-uuids is still true; in the chroot,
    /// `proxmox-boot-tool init` on each in the list's order, by the
    /// source's mode (not by this machine's firmware, as `reinit` would),
    /// then one `refresh` (every kernel, initrd and loader entry on every
    /// ESP, the pin and manual kernels honoured), then the list written back
    /// as it was.  Only Proxmox VE 9 and systemd-boot mode are supported:
    /// GRUB's modes (BIOS, or EFI, through shim or not) are written but
    /// refused, not tested.
    fn proxmox_boot_cmds(&mut self, t: &str, via_shim: bool) -> Vec<Cmd> {
        let pb = self.proxmox_boot().cloned().unwrap_or(Value::Null);
        let mut out = Vec::new();
        match self.layout.str_at(&["os", "product"]) {
            Some(p) if p.strip_prefix("Proxmox VE ").and_then(|v| v.split('.').next()) == Some("9") => {}
            Some(p) => self.problems.push(format!("Proxmox: the source is {p}; bko-holt load rebuilds proxmox-boot-tool's ESPs on Proxmox VE 9 only")),
            None => self.problems.push("Proxmox: proxmox-boot-tool keeps the source's ESPs, but the dump names no Proxmox VE release (pve-manager isn't installed); bko-holt load rebuilds them on Proxmox VE 9 only".into()),
        }
        if via_shim {
            self.problems.push("Proxmox through shim (Secure Boot, signed GRUB on each ESP): bko-holt load doesn't support it (not tested)".into());
        }
        let uuids: Vec<String> = pb
            .get("uuids")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|u| u.as_str().map(str::to_string))
            .collect();
        if uuids.is_empty() {
            self.problems.push(format!("Proxmox: {} lists no ESP, so proxmox-boot-tool has nothing to rebuild and the restored system wouldn't boot", crate::boot::PROXMOX_BOOT_UUIDS));
        }
        let esps = pb
            .get("esps")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut modes: Vec<String> = Vec::new();
        for u in &uuids {
            let e = esps
                .iter()
                .find(|e| s(e, "uuid").as_deref() == Some(u.as_str()));
            let Some(dev) = e.and_then(|e| s(e, "device")) else {
                self.problems.push(format!("Proxmox: {} lists ESP {u}, which no partition on the source has; proxmox-boot-tool couldn't rebuild it", crate::boot::PROXMOX_BOOT_UUIDS));
                continue;
            };
            if self.names.dev(&dev).is_none() {
                self.problems.push(format!("Proxmox: ESP {u} is {dev}, which this layout doesn't make; proxmox-boot-tool couldn't rebuild it"));
                continue;
            }
            let mode = e.and_then(|e| s(e, "mode"));
            let mut a = vec![
                "proxmox-boot-tool".to_string(),
                "init".into(),
                format!("/dev/disk/by-uuid/{u}"),
            ];
            match mode.as_deref() {
                Some("systemd-boot") => {}
                Some(m @ ("grub-efi" | "grub-bios")) => {
                    a.push("grub".into());
                    self.problems.push(format!("Proxmox: ESP {u} ({dev}) is in proxmox-boot-tool's GRUB mode ({m}); bko-holt load supports only its systemd-boot mode (GRUB's isn't tested)"));
                }
                _ => {
                    self.problems.push(format!("Proxmox: the dump doesn't say ESP {u} ({dev})'s proxmox-boot-tool mode (its files couldn't be read)"));
                    continue;
                }
            }
            let m = mode.unwrap_or_default();
            if !modes.contains(&m) {
                modes.push(m.clone());
            }
            let why = format!(
                "ESP {u} ({dev}): made again by proxmox-boot-tool, in its {m} mode as on the source"
            );
            // --no-nvram: bootctl install (in init) would make its boot
            // entry.  With efivarfs merely unmounted, systemd 257's bootctl
            // --graceful still fails ("Failed to create EFI Boot variable
            // entry: No such file or directory", HoltTest1 pve6-1..4), so
            // init runs over an empty tmpfs in efivarfs' place, in a mount
            // namespace of its own: its writes land there and are thrown
            // away, the machine's NVRAM untouched.  If the tmpfs can't be
            // mounted, init doesn't run (it would write the real NVRAM).
            out.push(if self.opts.no_nvram {
                let cmd = format!("mount -t tmpfs -o mode=0755 bko-novars {}/sys/firmware/efi/efivars && exec chroot {} {}", shell_quote(t), shell_quote(t), a.iter().map(|x| shell_quote(x)).collect::<Vec<_>>().join(" "));
                Cmd::new(&["unshare", "--mount", "--propagation", "private", "sh", "-c", &cmd]).why(format!("{why}; --no-nvram: over an empty tmpfs in place of the EFI variables, in a mount namespace of its own"))
            } else {
                let mut argv = vec!["chroot".to_string(), t.to_string()];
                argv.extend(a);
                Cmd { argv, why: Some(why), ..Cmd::default() }
            });
        }
        out.push(
            Cmd::new(&["chroot", t, "proxmox-boot-tool", "refresh"]).why(
                "every kernel, initrd and loader entry onto every ESP, as a kernel update does",
            ),
        );
        let list: String = uuids.iter().map(|u| format!("{u}\n")).collect();
        out.push(
            Cmd::write_file(&format!("{t}{}", crate::boot::PROXMOX_BOOT_UUIDS), list)
                .why("proxmox-boot-tool's list of ESPs as the source had it (init adds to it)"),
        );
        let n = out.len() - 2;
        self.notes.push(format!(
            "Proxmox: proxmox-boot-tool rebuilt {n} ESP{} ({}); their old content isn't in the archive",
            if n == 1 { "" } else { "s" },
            if modes.is_empty() { "none".to_string() } else { modes.join(", ") }
        ));
        out
    }

    /// Chimera's systemd-boot entries, remade as its kernel hook
    /// (/usr/lib/kernel.d/99-gen-systemd-boot.sh) remakes them: one per
    /// kernel in /boot and a recovery one, named by /etc/kernel/entry-token.
    /// The command line is /etc/default/systemd-boot's and
    /// systemd-boot-cmdline's, restored; root= is theirs when they have one,
    /// else kernel-root-detect's, from what / is mounted from in the chroot
    /// (the target's root, by PARTUUID, /dev/mapper name or UUID), never the
    /// rescue system's /proc/cmdline.  Its exit status 1 is "made nothing"
    /// (disabled, or bootctl says systemd-boot isn't installed), which the
    /// hook doesn't count as failing: the restored ESP's entries stay.
    /// Other systems with systemd-boot write their entries with
    /// kernel-install or their own tools, and they came back with the ESP.
    fn gen_systemd_boot(&self, t: &str) -> Option<Cmd> {
        if self.layout.str_at(&["os", "id"]) != Some("chimera")
            || self
                .layout
                .str_at(&["boot", "packages", "systemd-boot"])
                .is_none()
        {
            return None;
        }
        Some(
            Cmd::new(&[
                "chroot",
                t,
                "sh",
                "-c",
                "gen-systemd-boot; r=$?; [ \"$r\" -ne 1 ] || { echo 'gen-systemd-boot: warning: it made no entries (disabled, or bootctl says systemd-boot is not installed); the restored ones stay' >&2; r=0; }; exit \"$r\"",
            ])
            .why("the boot entries, for the restored kernels and root (Chimera's gen-systemd-boot, as its kernel hook runs it)")
            .warns(),
        )
    }

    /// The source machine's boot names (`crate::arch)`: grubx64.efi or
    /// grubaa64.efi, x86_64-efi or arm64-efi, BOOTX64.EFI or BOOTAA64.EFI.
    pub(crate) fn boot_names(&self) -> &'static crate::arch::Names {
        crate::arch::names_of_dump(&self.layout.v)
    }

    /// The index in boot.esps of the ESP GRUB's boot stage installs on:
    /// the one at /boot/efi when the source mounted one there (its
    /// grub-install's default --efi-directory, which the distribution's
    /// package hooks run it with), else the first that isn't a D9 copy
    /// under `TREE_ESP_DIR`.  The dump lists ESPs in
    /// the source's mount order, which its boot decides: a second ESP (a
    /// copy at /boot/efi2, for the other disk) may come first.
    pub(crate) fn grub_esp(&self) -> String {
        let esps = self.layout.arr(&["boot", "esps"]);
        // Not an ESP copy under TREE_ESP_DIR (D9): the boot stage unmounts
        // and removes those first.  With only those, none (as a running
        // dump of the same system, which lists no ESP).
        esps.iter()
            .position(|e| s(e, "mounted_at").as_deref() == Some("/boot/efi"))
            .or_else(|| {
                esps.iter().position(|e| {
                    !s(e, "mounted_at").is_some_and(|m| super::espdir::is_tree_esp_path(&m))
                })
            })
            .unwrap_or(if esps.is_empty() { 0 } else { esps.len() })
            .to_string()
    }

    /// The files of GRUB's ESP (`grub_esp`), as the dump listed them.
    fn grub_esp_files(&self) -> &[Value] {
        self.layout
            .arr(&["boot", "esps", &self.grub_esp(), "contents", "files"])
    }

    /// The path on GRUB's ESP (`grub_esp`), as the dump listed it, of the
    /// file whose name ends in `suffix` (any case), outside EFI/BOOT.
    fn esp_file(&self, suffix: &str) -> Option<String> {
        self.grub_esp_files().iter().filter_map(|f| s(f, "path")).find(|p| {
            p.to_ascii_lowercase().ends_with(suffix)
                && !p.to_ascii_lowercase().starts_with("efi/boot/")
        })
    }

    /// Whether the source's grub-install is Debian's, which has
    /// --force-extra-removable (a Debian patch; upstream GRUB has no such
    /// option): Debian's GRUB comes in grub-common and its UEFI packages
    /// are grub-efi-ARCH(-signed); or the system is one of Debian's family.
    fn grub_install_is_debians(&self) -> bool {
        self.layout
            .str_at(&["boot", "packages", "grub-common"])
            .is_some()
            || self
                .layout
                .str_at(&["boot", "loader", "package"])
                .is_some_and(|p| p.starts_with("grub-efi-"))
            || matches!(self.layout.str_at(&["os", "id"]), Some(id) if DEBIAN_GRUB_IDS.contains(&id))
    }

    /// The version of the package the source's grub-install comes in:
    /// grub2-common's, else grub-common's (the same source package).
    fn grub_install_version(&self) -> Option<&str> {
        ["grub2-common", "grub-common"]
            .iter()
            .find_map(|p| self.layout.str_at(&["boot", "packages", p]))
    }

    /// Whether the source's grub-install is Ubuntu's, by its package's
    /// version ("2.12-1ubuntu7.3", also on TUXEDO OS, Mint, elementary,
    /// Zorin), or, where the dump has none, by the os-release ID.  Whether
    /// it has --no-extra-removable its --help says, at load time
    /// (`GRUB_KEEP_FALLBACK`).
    fn grub_install_is_ubuntus(&self) -> bool {
        match self.grub_install_version() {
            Some(v) => v.contains("ubuntu"),
            None => {
                matches!(self.layout.str_at(&["os", "id"]), Some(id) if UBUNTU_GRUB_IDS.contains(&id))
            }
        }
    }

    /// Whether the source's grub-install writes the fallback path by default
    /// (shim, or GRUB without it; `debian_grub_removable`): Ubuntu's since
    /// 2.12, by `grub_install_version`.  For the plan's messages only: what
    /// is run doesn't depend on it.
    fn grub_install_writes_fallback(&self) -> bool {
        self.grub_install_version().is_some_and(|v| {
            v.contains("ubuntu")
                && super::reformat::package_version(v).is_some_and(|n| n >= (2, 12))
        })
    }

    /// The loader, as the dump's ESP inventory spells its path, of another
    /// system that the fallback loader (EFI/BOOT/BOOTX64.EFI) of GRUB's ESP
    /// (`grub_esp`, which grub-install writes) is a byte copy of: an EFI
    /// binary in a directory under EFI/ other than BOOT and OWNS, this
    /// system's (`own_efi_dirs`): EFI/debian's shim, Windows's
    /// EFI/Microsoft/Boot/bootmgfw.efi.  None when the fallback is (also) a
    /// copy of a shim or GRUB in one of OWNS; when it is a copy of nothing
    /// found, whose is not known; and when there is none.  Boot entries
    /// don't matter: they say what the firmware tries first, not whose the
    /// fallback is.
    fn others_fallback(&self, owns: &[String]) -> Option<String> {
        let n = self.boot_names();
        let esp = self.grub_esp();
        let files = self
            .layout
            .arr(&["boot", "esps", &esp, "contents", "files"]);
        let fb = files
            .iter()
            .find(|f| s(f, "path").is_some_and(|p| p.eq_ignore_ascii_case(n.fallback)))?;
        let (shim, grub) = (format!("/{}", n.shim), format!("/{}", n.grub));
        let mut other = None;
        for f in files.iter().filter(|f| esp_entries_same(f, fb)) {
            let Some(path) = s(f, "path") else { continue };
            let Some(dir) = efi_dir_of(&path) else {
                continue;
            };
            let low = path.to_ascii_lowercase();
            if !owns.iter().any(|o| o.eq_ignore_ascii_case(&dir)) {
                if low.ends_with(".efi") && other.is_none() {
                    other = Some(path);
                }
            } else if low.ends_with(&shim) || low.ends_with(&grub) {
                return None;
            }
        }
        other
    }

    /// This system's own directories under EFI/ on GRUB's ESP, to pass over
    /// a boot entry's that is another system's (`others_vendor_dir`), and,
    /// for a source whose GRUB is Ubuntu's, to tell its fallback from
    /// another system's (`others_fallback`).  The first is ID, the one
    /// `bootloader_id` picked, unless it is none of this system's names and
    /// the directory of one of them is there with a shim or GRUB: then that
    /// one (of several, the one a boot entry names, in `entry_efi_dirs`'s
    /// order, else in the names' order), and ID is not among them.  ID can
    /// be another system's: the boot entry that started the source can be
    /// the other's, whose GRUB menu lists this one, and with no entry the
    /// fallback's directory is picked when no name tells (elementary's,
    /// `esp_bootloader_id`).  The names, in its order: Calamares's label,
    /// the os-release ID, `GRUB_DISTRIBUTOR`'s first word; and "ubuntu" for
    /// `EFI_UBUNTU_IDS`.  After it, the names
    /// themselves, there or not: the installer's directory and the one
    /// grub-install makes of `GRUB_DISTRIBUTOR` can differ (elementary's
    /// EFI/ubuntu and EFI/elementary, Linux Lite's EFI/Linux_Lite and
    /// EFI/linux), and the fallback can be a copy of either's loader.
    fn own_efi_dirs(&self, id: &str) -> Vec<String> {
        let os = self.layout.str_at(&["os", "id"]);
        let distributor = self
            .layout
            .str_at(&["boot", "grub", "default_grub", "GRUB_DISTRIBUTOR"])
            .filter(|d| !d.contains(['$', '`']));
        let names: Vec<String> = [
            distributor
                .filter(|d| d.contains([' ', '/', '(', ')']))
                .map(calamares_efi_label),
            os.map(str::to_string),
            distributor
                .and_then(|d| d.split_whitespace().next())
                .map(str::to_string),
            os.filter(|i| EFI_UBUNTU_IDS.contains(i))
                .map(|_| "ubuntu".to_string()),
        ]
        .into_iter()
        .flatten()
        .collect();
        if names.iter().any(|n| n.eq_ignore_ascii_case(id)) {
            return std::iter::once(id.to_string()).chain(names).collect();
        }
        let n = self.boot_names();
        let (shim, grub) = (format!("/{}", n.shim), format!("/{}", n.grub));
        let dirs: Vec<String> = self
            .layout
            .arr(&["boot", "esps", &self.grub_esp(), "contents", "files"])
            .iter()
            .filter_map(|f| s(f, "path"))
            .filter(|p| {
                let low = p.to_ascii_lowercase();
                low.ends_with(&shim) || low.ends_with(&grub)
            })
            .filter_map(|p| efi_dir_of(&p))
            .collect();
        let named = |d: &String| names.iter().any(|n| n.eq_ignore_ascii_case(d));
        let own = self
            .entry_efi_dirs()
            .iter()
            .filter(|d| named(d))
            .chain(&names)
            .find_map(|n| dirs.iter().find(|d| d.eq_ignore_ascii_case(n)))
            .cloned();
        match own {
            Some(d) => std::iter::once(d).chain(names).collect(),
            None => vec![id.to_string()],
        }
    }

    /// Whether DIR, a directory under EFI/ by none of this system's names
    /// (`own_efi_dirs`), is positively another system's: an installer's name
    /// for its own system (Debian's EFI/debian, Windows's EFI/Microsoft).  A
    /// neutral or chosen name isn't (Arch in its live EFI/GRUB beside a
    /// stale EFI/arch).  Nor is the directory of this system's parent
    /// distribution: some derivatives install there, so a directory by
    /// their own name beside it can be a stale one (and securebootfix's
    /// EFI/debian on `SparkyLinux` is a copy of Sparky's own).
    fn others_vendor_dir(&self, dir: &str) -> bool {
        let parents: &[&str] = match self.layout.str_at(&["os", "id"]) {
            Some("biglinux") => &["arch", "manjaro"],
            Some("artix" | "cachyos" | "endeavouros" | "garuda" | "manjaro") => &["arch"],
            _ if self.grub_install_is_ubuntus() => &["ubuntu"],
            _ if self.grub_install_is_debians() => &["debian"],
            _ => &[],
        };
        let is = |n: &&str| n.eq_ignore_ascii_case(dir);
        !parents.iter().any(is)
            && (VENDOR_EFI_DIRS.iter().any(is)
                || crate::osrel::SUPPORTED.iter().any(|(id, ..)| is(id)))
    }

    /// Whose loader the boot entry E starts on the restored machine, by its
    /// partition and path.  OWNS: this system's directories
    /// (`own_efi_dirs`); load writes GRUB to the first, on GRUB's ESP, and,
    /// if WRITTEN, to the fallback there.  Any other file goes by the list of
    /// the entry's own ESP: by its directory, or for one in EFI/BOOT by the
    /// directories that have a byte copy of it.  None: the entry's ESP
    /// doesn't have the file, so the firmware goes on to the next; load
    /// doesn't make the entry again (its partition is on no disk); or a disk
    /// that holds something has no target (the plan is refused), so what is
    /// restored, another system's menu too, isn't known yet.
    fn loader_of(&self, e: &Value, owns: &[String], written: bool) -> Option<Loader<'_>> {
        let norm = super::efidedupe::norm_path;
        let path = norm(&s(e, "file")?);
        let part = e.at(&["partition", "device"])?.as_str()?;
        let disks = &self.layout.disks;
        let unmapped = |d: &Disk| d.used && self.names.mapping.target_of(&d.name).is_none();
        let holds = |d: &Disk| d.parts.iter().any(|p| p.name == part);
        if disks.iter().any(unmapped) || !disks.iter().any(holds) {
            return None;
        }
        // (An md array's ESP has its entries on the members.)
        let on = |e: &Value| s(e, "device").is_some_and(|d| d == part || self.sits_on(&d, part, 0));
        let esps = self.layout.arr(&["boot", "esps"]);
        let i = esps.iter().position(on);
        if i.is_some_and(|i| i.to_string() == self.grub_esp())
            && (efi_dir_of(&path).is_some_and(|d| d.eq_ignore_ascii_case(&owns[0]))
                || (written && path == norm(self.boot_names().fallback)))
        {
            return Some(Loader::Own);
        }
        let Some(files) = i.and_then(|i| esps[i].at(&["contents", "files"])?.as_array()) else {
            return Some(Loader::Unknown);
        };
        let dir = |f: &Value| s(f, "path").and_then(|p| efi_dir_of(&p));
        let Some(file) = files.iter().find(|f| s(f, "path").is_some_and(|p| norm(&p) == path)) else {
            // (The list is of EFI/, not of the ESP's other directories.)
            return (!path.starts_with("efi\\")).then_some(Loader::Unknown);
        };
        let mut dirs: Vec<String> = match dir(file) {
            Some(d) => vec![d],
            None => files.iter().filter(|f| esp_entries_same(f, file)).filter_map(dir).collect(),
        };
        dirs.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
        let own = |d: &String| owns.iter().any(|o| o.eq_ignore_ascii_case(d));
        Some(match &dirs[..] {
            [_, ..] if dirs.iter().all(own) => Loader::Own,
            [d] if self.others_vendor_dir(d) => Loader::Other(d.clone(), &esps[i?]),
            _ => Loader::Unknown,
        })
    }

    /// The plan's notes where GRUB goes to this system's own directory and
    /// not to EFI/OTHER, which the first boot entry that names a directory
    /// names and which is another system's (`others_vendor_dir`): what is
    /// known to start this system when no entry names its directory; with a
    /// --reformat of GRUB's filesystem, what the menu that started the
    /// source can't be counted on for; and what the first entry that starts
    /// something starts (`loader_of`, WRITTEN as there), when that is another
    /// system's loader whose menu isn't in the backup (`menu_not_restored`),
    /// or isn't known and EFI/OTHER's menu isn't.
    fn note_entry_passed_over(&mut self, other: &str, written: bool) {
        let owns = self.own_efi_dirs(other);
        let own = &owns[0];
        let reformat_grub = !self.opts.reformats.is_empty() && self.reformat_reaches_grub();
        let entries = self.layout_entries();
        let numbered = |n: &str| entries.iter().copied().find(|e| s(e, "number").as_deref() == Some(n));
        let order: Vec<&Value> = self.boot_order().iter().filter_map(|n| numbered(n)).collect();
        let started = self.layout.str_at(&["boot", "efi", "boot_current"]).and_then(numbered);
        let file = |e: &Value| s(e, "file").unwrap_or_default();
        let loader = |e: &Value| self.loader_of(e, &owns, written);
        let others_esp = entries.iter().find_map(|e| match loader(e)? {
            Loader::Other(d, esp) if d.eq_ignore_ascii_case(other) => Some(esp),
            _ => None,
        });

        let which = if started.is_some_and(|e| efi_dir_of(&file(e)).is_some()) {
            "the boot entry that started the source"
        } else {
            "the source's first boot entry that names a directory"
        };
        let mut note = format!("GRUB is written to EFI/{own}, this system's own directory: {which} names EFI/{other}, another system's");
        if others_esp.is_some() {
            note += ", whose loader is left as restored";
        }
        // (With an entry put first, `put_own_first`'s note says which.)
        if self.own_first.is_none()
            && !order.iter().any(|e| efi_dir_of(&file(e)).is_some_and(|d| d.eq_ignore_ascii_case(own)))
        {
            let again = started.filter(|e| {
                !self.opts.no_nvram
                    && !reformat_grub
                    && order.contains(e)
                    && match loader(e) {
                        Some(Loader::Own) => true,
                        // (Any --reformat may be of the filesystem that
                        // its menu is on, or of one that it starts.)
                        Some(Loader::Other(d, esp)) => {
                            self.opts.reformats.is_empty()
                                && self.menu_not_restored(&d, esp).is_none()
                        }
                        _ => false,
                    }
            });
            let did = again.map(|e| format!("as the source did, by its entry for {}, made again", file(e)));
            let fallback = written.then(|| format!("by the fallback {}, written with this system's loader", self.boot_names().fallback));
            let ways: Vec<String> = did.into_iter().chain(fallback).collect();
            note += &format!("; the source's boot order has no entry for EFI/{own}, and none is made: ");
            if !ways.is_empty() {
                note += &format!("this system starts {}; ", ways.join(", or "));
            }
            note += &format!("to start it from EFI/{own}, make one (efibootmgr --create --loader)");
        }
        if let (true, Some(Loader::Other(d, _))) = (reformat_grub, started.and_then(loader)) {
            note += &format!("; --reformat: EFI/{d}'s loader and menu were made for the old filesystem type, so if this system doesn't start from there, start EFI/{own}'s loader");
        }

        // (Another system's loader first is `put_own_first`'s.)
        let first = order.iter().find_map(|e| Some((file(e), loader(e)?)));
        let unknown = first.and_then(|(f, l)| match l {
            Loader::Unknown => self.menu_not_restored(other, others_esp?).map(|(why, _)| format!("the entry for {f} is the first in the source's boot order that starts anything, and what it starts isn't known; EFI/{other}'s loader may have nothing to start: {why}; if this system doesn't start, {}", own_first_fix(own))),
            _ => None,
        });
        self.notes.push(note);
        self.notes.extend(unknown);
    }

    /// Where the first boot entry in the source's `BootOrder` that starts
    /// anything (`loader_of`, OWNS and WRITTEN as there) starts another
    /// system's loader whose menu or system isn't in the backup
    /// (`menu_not_restored`), the restored machine stops there: Debian's
    /// GRUB at its prompt, its root made empty, not going on to the next
    /// entry (booted on Chopin, docs/design/sparky.md).  Then this system's
    /// own entry is made first (user, 2026-12-15): the source's first one
    /// that starts this system's loader, in `BootOrder` or not, else a new
    /// one for EFI/OWNS[0]'s shim (GRUB with no shim there) on GRUB's ESP,
    /// labelled OWNS[0], as grub-install labels it.  The source's others
    /// are made again after it, in their order, the other system's files
    /// left as they are (`efi_entries`).  The note that says so, returned;
    /// with --no-nvram nothing is made, and it says what would be first and
    /// how to make it so.  Nothing changes, and nothing is said, when the
    /// first one's loader isn't known or is this system's, or a disk that
    /// holds something has no target (`loader_of`).  With nowhere to make
    /// a new entry (GRUB's ESP no partition of the layout's disks: an md
    /// array), only a WARNING.  Nor where it is only a "may" (no grub.cfg
    /// of Debian's that says which filesystem its menu is on): the order is
    /// the source's, and where an entry was passed over for GRUB's
    /// directory (PASSED_OVER) a WARNING says what to do, as before.
    fn put_own_first(&mut self, owns: &[String], written: bool, passed_over: bool) -> Option<String> {
        let own = &owns[0];
        let entries = self.layout_entries();
        let numbered = |n: &str| entries.iter().copied().find(|e| s(e, "number").as_deref() == Some(n));
        let order: Vec<&Value> = self.boot_order().iter().filter_map(|n| numbered(n)).collect();
        let file = |e: &Value| s(e, "file").unwrap_or_default();
        let loader = |e: &Value| self.loader_of(e, owns, written);
        let (by, other, (why, known)) = order.iter().find_map(|e| Some((file(e), loader(e)?))).and_then(|(by, l)| match l {
            Loader::Other(d, esp) => Some((by, d.clone(), self.menu_not_restored(&d, esp)?)),
            _ => None,
        })?;
        let head = format!("EFI/{other}'s loader is the first in the source's boot order that starts anything, by the entry for {by}, and {why}: it can stop there with nothing to start, and not go on to this system's");
        if !known {
            return passed_over.then(|| format!("WARNING: {head}: {}", own_first_fix(own)));
        }
        let is_own = |e: &&Value| matches!(loader(e), Some(Loader::Own));
        let mine = order.iter().copied().find(is_own).or_else(|| entries.iter().copied().find(is_own));
        let (entry, what, how) = if let Some(e) = mine {
            let what = format!("this system's entry for {} ({:?})", file(e), s(e, "description").unwrap_or_default());
            (e.clone(), what, "put it first (efibootmgr --bootorder)".to_string())
        } else {
            let esps = self.layout.arr(&["boot", "esps"]);
            let esp = self.grub_esp().parse().ok().and_then(|i: usize| esps.get(i));
            let Some((part, disk, num)) = esp.and_then(|e| s(e, "device")).and_then(|dev| {
                self.layout.disks.iter().find_map(|k| {
                    let p = k.parts.iter().find(|p| p.name == dev)?;
                    Some((dev.clone(), k.name.clone(), p.number))
                })
            }) else {
                return Some(format!("WARNING: {head}: {}", own_first_fix(own)));
            };
            let names = self.boot_names();
            let shim = dir_has(self.grub_esp_files(), own, &format!("/{}", names.shim));
            let img = if shim { names.shim } else { names.grub };
            let path = format!("\\EFI\\{own}\\{img}");
            let str = |x: &str| Value::Str(x.to_string());
            let made = Value::Obj(vec![
                ("description".into(), str(own)),
                ("file".into(), str(&path)),
                ("partition".into(), Value::Obj(vec![("device".into(), str(&part))])),
            ]);
            let target = self.names.mapping.target_of(&disk).unwrap_or(&disk);
            let how = format!("make one, which goes first (efibootmgr --create --disk /dev/{target} --part {num} --label {own} --loader {})", shell_quote(&path));
            (made, format!("a new entry for EFI/{own}'s loader, {path}, labelled {own:?}"), how)
        };
        if self.opts.no_nvram {
            return Some(format!("--no-nvram: no boot entry is made. With the source's: {head}; load would make {what} first, the source's others after it in their order: {how}"));
        }
        let note = format!("{head}, so {what} is made first, the source's others after it in their order, EFI/{other}'s files left as they are");
        self.own_first = Some((entry, format!("{what}, first: {head}")));
        Some(note)
    }

    /// Why EFI/OTHER's loader on ESP, another system's, may find no menu or
    /// system on the restored disks: the filesystem it reads is made empty,
    /// the other system having been mounted nowhere, so not in the backup.
    /// EFI/debian's grub.cfg says which one (`debian_grub_stub`); of any
    /// other loader, each one made empty (or LUKS container that was closed)
    /// may be it.  With whether it is known (by that grub.cfg) or a "may".
    fn menu_not_restored(&self, other: &str, esp: &Value) -> Option<(String, bool)> {
        let leaves = self.leaves();
        let ty = |c: &Value| s(c, "type").unwrap_or_default();
        let stub: Vec<&str> = esp
            .at(&["contents", "debian_grub_stub", "search_uuids"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|_| other.eq_ignore_ascii_case("debian"))
            .filter_map(Value::as_str)
            .collect();
        let searched = |c: &Value| {
            s(c, "uuid").is_some_and(|u| stub.iter().any(|x| x.eq_ignore_ascii_case(&u)))
        };
        // (A pool's UUID is written another way in grub.cfg.)
        if !stub.is_empty() && !leaves.iter().any(|(_, c)| searched(c) || ty(c) == "zfs_member") {
            return Some((format!("its menu is on the filesystem {}, which load doesn't make", stub.join(", ")), true));
        }
        let empty: Vec<String> = leaves
            .iter()
            .filter(|(n, c)| match ty(c).as_str() {
                "swap" | "vfat" | "msdos" => false,
                "crypto_LUKS" => !self
                    .layout
                    .arr(&["storage", "dm_devices"])
                    .iter()
                    .filter_map(|d| s(d, "name"))
                    .any(|d| self.sits_on(&d, n, 0)),
                t if MADE_BY_ASSEMBLE.contains(&t) => false,
                _ => !self.has_files(n, c),
            })
            .filter(|(_, c)| stub.is_empty() || searched(c))
            .map(|(n, c)| format!("{n} ({})", ty(c)))
            .collect();
        if empty.is_empty() {
            return None;
        }
        let what = if stub.is_empty() {
            "its menu or system may have been on"
        } else {
            "its menu was on"
        };
        Some((format!("{what} {}, made empty: not mounted when the dump was made, so not in the backup", empty.join(", ")), !stub.is_empty()))
    }

    /// Ubuntu's grub-install (`a`, its argv: chroot T grub-install ...
    /// --no-nvram) with the fallback path left alone, its loader being a
    /// copy of OTHER, another system's (`others_fallback`):
    /// `GRUB_KEEP_FALLBACK`.
    fn grub_keep_fallback(&self, a: &[String], own: &str, other: &str) -> Cmd {
        let (chroot, install) = a.split_at(2.min(a.len()));
        let mut argv: Vec<&str> = chroot.iter().map(String::as_str).collect();
        argv.extend(["sh", "-c", GRUB_KEEP_FALLBACK, "sh"]);
        argv.extend(install.iter().map(String::as_str));
        Cmd::new(&argv).why(format!(
            "{} is a copy of {other}, not of EFI/{own}'s loader: another system's, so EFI/BOOT is left as restored (--no-extra-removable, when this grub-install's --help has it: Ubuntu's writes the fallback path by default)",
            self.boot_names().fallback
        ))
    }

    /// Whether the source's ESP had its fallback loader (EFI/BOOT/BOOTX64.EFI,
    /// BOOTAA64.EFI) as a byte copy of GRUB's image in EFI/ID, as the
    /// dump's ESP inventory says (its `same_as`, which names the first copy
    /// found: either way round, or both naming a third).
    fn fallback_is_grub_copy(&self, id: &str) -> bool {
        let n = self.boot_names();
        self.esp_files_same(n.fallback, &format!("EFI/{id}/{}", n.grub))
    }

    /// Whether the source's ESP (GRUB's, `grub_esp`) held A and B (paths on
    /// it, any case) as byte copies of each other, as the dump's ESP
    /// inventory says (its `same_as`: either way round, or both naming a
    /// third).
    fn esp_files_same(&self, a: &str, b: &str) -> bool {
        let esp = self.grub_esp();
        let files = self.layout.arr(&["boot", "esps", &esp, "contents", "files"]);
        let find = |p: &str| {
            files
                .iter()
                .find(|f| s(f, "path").is_some_and(|x| x.eq_ignore_ascii_case(p)))
        };
        let (Some(fa), Some(fb)) = (find(a), find(b)) else {
            return false;
        };
        esp_entries_same(fa, fb)
    }

    /// --removable for upstream GRUB, whose grub-install has no
    /// --force-extra-removable: the image it just wrote to EFI/ID copied to
    /// the fallback path; through shim, shim there with GRUB beside it, as
    /// Debian's option does (shim loads GRUB from its own directory).
    fn grub_removable_copy(&self, t: &str, esp: &str, id: &str, via_shim: bool) -> Cmd {
        let what = if via_shim { "shim and GRUB" } else { "GRUB" };
        Cmd::new(&["sh", "-c", &self.grub_removable_copy_script(t, esp, id, via_shim)]).why(format!("--removable: {what} at the fallback path too ({}'s grub-install has no --force-extra-removable, Debian's option)", self.layout.str_at(&["os", "id"]).unwrap_or("this system")))
    }

    /// `grub_removable_copy()`'s shell command.
    fn grub_removable_copy_script(&self, t: &str, esp: &str, id: &str, via_shim: bool) -> String {
        let n = self.boot_names();
        let (from, dir) = (
            shell_quote(&format!("{t}{esp}/EFI/{id}")),
            shell_quote(&format!("{t}{esp}/EFI/BOOT")),
        );
        let (f, g) = (n.fallback_file, n.grub);
        if via_shim {
            let sh = n.shim;
            return format!(
                "mkdir -p {dir} && cp {from}/{sh} {dir}/{f} && cp {from}/{g} {dir}/{g}"
            );
        }
        format!("mkdir -p {dir} && cp {from}/{g} {dir}/{f}")
    }

    /// --removable for the grub-install of Debian's family (`a`, its argv:
    /// chroot T grub-install ... --no-nvram), by what the restored system's
    /// own grub-install lists in its --help, at load time:
    /// --force-extra-removable (Debian's patch):
    /// given; --no-extra-removable (Ubuntu's 2.12, noble's, which elementary
    /// 8 has, 2.12-1ubuntu7.3; Debian's option refused): nothing, since it
    /// writes the fallback path by default
    /// (shim, fbx64.efi and mmx64.efi there, or GRUB without shim: chopin,
    /// 2026-11-25, elementary8-luks's grub-install with EFI/BOOT removed);
    /// neither: upstream's way, GRUB's image (or shim with it) copied there
    /// after it (`grub_removable_copy`).  Then, whichever it was, the fallback
    /// loader must be a byte copy of EFI/ID's shim or GRUB, or load fails
    /// there: the request is never dropped unseen.
    fn debian_grub_removable(
        &self,
        a: &[String],
        t: &str,
        esp: &str,
        id: &str,
        via_shim: bool,
    ) -> Cmd {
        let n = self.boot_names();
        let install = a
            .iter()
            .map(|x| shell_quote(x))
            .collect::<Vec<_>>()
            .join(" ");
        let copy = self.grub_removable_copy_script(t, esp, id, via_shim);
        let dir = format!("{t}{esp}/EFI/{id}");
        let (fb, sh, g) = (
            shell_quote(&format!("{t}{esp}/{}", n.fallback)),
            shell_quote(&format!("{dir}/{}", n.shim)),
            shell_quote(&format!("{dir}/{}", n.grub)),
        );
        let script = format!(
            "h=$(chroot {} grub-install --help 2>&1); case \"$h\" in *--force-extra-removable*) {install} --force-extra-removable ;; *--no-extra-removable*) {install} ;; *) {install} && {copy} ;; esac && {{ cmp -s {fb} {sh} || cmp -s {fb} {g} || {{ echo \"--removable: {} is not a copy of EFI/{}/{} or {} after grub-install\" >&2; exit 1; }}; }}",
            shell_quote(t),
            n.fallback,
            dq_escape(id),
            n.shim,
            n.grub
        );
        Cmd::new(&["sh", "-c", &script]).why(format!(
            "--removable: GRUB at the fallback path too, {}, as this grub-install does it (its --help: --force-extra-removable, Debian's; --no-extra-removable, Ubuntu's 2.12, which writes it by default; else its image copied there), then checked",
            n.fallback
        ))
    }

    /// A store system (NixOS, Guix System) with --removable: the ESP's
    /// loader image `img` (a path on the ESP) is copied to the fallback
    /// path, EFI/BOOT/BOOTX64.EFI (BOOTAA64.EFI on ARM64), unless the
    /// restored ESP has one (bootctl install, which NixOS runs, writes it).
    /// Nothing runs in the chroot.
    /// A store system's UEFI GRUB image, kept as restored, with its prefix
    /// set to /boot's partition (/'s, without a /boot) by its number in the
    /// layout (`bko-holt grub-prefix`, load/grubprefix.rs): the source's
    /// grub-install, with the ESP on /boot's disk, named that partition by
    /// number in the image ("(,gpt3)/boot/grub", Guix's), and a layout
    /// that numbers it otherwise would leave GRUB in rescue mode
    /// (`BackShot2`'s guix15 cases).  IMG, and the fallback loader only when
    /// the dump's ESP inventory says it is a copy of IMG (`same_as)`: on a
    /// shared ESP the fallback can be another system's GRUB, whose prefix
    /// names that system's partition, and is left as restored.  (Without
    /// one, --removable copies IMG there after this.)  Each is left as it is
    /// when it names the same number already, names no partition by number,
    /// or isn't GRUB.  Nothing when /boot isn't a partition on the ESP's disk
    /// (LUKS, LVM, RAID: grub-install searched for it instead).
    fn store_grub_prefix(&mut self, img: &str) -> Vec<Cmd> {
        let mounts = self.layout.arr(&["storage", "mounts"]).to_vec();
        let dev = ["/boot", "/"].iter().find_map(|t| {
            mounts
                .iter()
                .find(|m| s(m, "target").as_deref() == Some(*t))
                .and_then(|m| s(m, "device"))
        });
        let Some(dev) = dev else { return Vec::new() };
        let esp_dev = self
            .layout
            .str_at(&["boot", "esps", &self.grub_esp(), "device"])
            .map(str::to_string);
        let found = self
            .layout
            .disks
            .iter()
            .find_map(|d| d.parts.iter().find(|p| p.name == dev).map(|p| (d, p)));
        let Some((disk, part)) = found else {
            return Vec::new();
        };
        if !esp_dev.is_some_and(|e| disk.parts.iter().any(|p| p.name == e)) {
            return Vec::new();
        }
        let kind = match disk.table.as_ref().map(|t| &t.kind) {
            Some(TableKind::Gpt) => "gpt",
            Some(TableKind::Mbr) => "msdos",
            None => return Vec::new(),
        };
        let esp = format!(
            "{}{}",
            self.opts.target,
            self.layout
                .str_at(&["boot", "esps", &self.grub_esp(), "mounted_at"])
                .filter(|m| safe_target_subpath(m))
                .unwrap_or("/boot")
                .trim_end_matches('/')
        );
        let exe = std::env::current_exe()
            .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
        let n = self.boot_names();
        let at = format!("{kind}{}", part.number);
        let mut argv = vec![
            exe,
            "grub-prefix".into(),
            at.clone(),
            format!("{esp}/{img}"),
        ];
        let copy = self.esp_files_same(n.fallback, img);
        if copy {
            argv.push(format!("{esp}/{}", n.fallback));
        }
        let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
        vec![Cmd::new(&argv).why(format!(
            "the restored GRUB image's prefix names /boot/grub's partition by number (it was made on the ESP's own disk): set to {dev}'s, ({at}); left as it is where it names that already"
        ))]
    }

    /// Why the source's BIOS core.img, which a store system without GRUB
    /// in its store (Guix) gets back as it is (grub-bios-setup writes it
    /// unchanged but for its sector addresses), wouldn't find /boot/grub on
    /// this layout: the dump's `boot.store.core_img_part` is the partition its
    /// prefix names by number ("gpt3" of "(,gpt3)/@/boot/grub"), and the
    /// layout numbers /boot's file system (/'s, without a /boot) otherwise.
    /// Its prefix is in the LZMA-compressed part, which load can't rebuild
    /// (grub-mkimage with the store's GRUB, gone; and the Reed-Solomon
    /// redundancy after it): GRUB would stop in grub rescue, so load
    /// refuses.  None when the numbers agree, or the dump doesn't say.
    fn store_core_img_moved(&self, st: &crate::store::StoreSystem) -> Option<String> {
        let want = self
            .layout
            .str_at(&["boot", "store", "core_img_part"])?
            .to_string();
        let mounts = self.layout.arr(&["storage", "mounts"]).to_vec();
        let (target, dev) = ["/boot", "/"].iter().find_map(|t| {
            mounts
                .iter()
                .find(|m| s(m, "target").as_deref() == Some(*t))
                .and_then(|m| s(m, "device"))
                .map(|d| (*t, d))
        })?;
        let (disk, part) = self
            .layout
            .disks
            .iter()
            .find_map(|d| d.parts.iter().find(|p| p.name == dev).map(|p| (d, p)))?;
        let kind = match disk.table.as_ref().map(|t| &t.kind) {
            Some(TableKind::Gpt) => "gpt",
            Some(TableKind::Mbr) => "msdos",
            None => return None,
        };
        let at = format!("{kind}{}", part.number);
        (at != want).then(|| {
            format!(
                "{}: the source's BIOS core.img, which bko-holt load writes back as it is (the store has no GRUB to make another), finds /boot/grub by partition number, (,{want}), and this layout makes {target}'s file system {dev}, {at}: GRUB would stop in grub rescue. Keep it {want}; bko-holt load can't remake a Guix core.img",
                st.name
            )
        })
    }

    fn store_removable(&self, img: &str) -> Vec<Cmd> {
        if !self.opts.removable {
            return Vec::new();
        }
        let esp = format!(
            "{}{}",
            self.opts.target,
            self.layout
                .str_at(&["boot", "esps", &self.grub_esp(), "mounted_at"])
                .filter(|m| safe_target_subpath(m))
                .unwrap_or("/boot")
                .trim_end_matches('/')
        );
        let (src, dir) = (
            shell_quote(&format!("{esp}/{img}")),
            shell_quote(&format!("{esp}/EFI/BOOT")),
        );
        let f = self.boot_names().fallback_file;
        vec![
            Cmd::new(&[
                "sh",
                "-c",
                &format!("[ -e {dir}/{f} ] || {{ mkdir -p {dir} && cp {src} {dir}/{f}; }}"),
            ])
            .why("--removable: the ESP's loader at the fallback path too"),
        ]
    }

    /// The target disks whose source has GRUB's BIOS core in its BIOS boot
    /// partition, as the dump's `boot_code` found it (a UEFI install that is
    /// a BIOS install too).  A disk with a BIOS boot partition and no core
    /// recorded gets a note: it boots by UEFI only.
    pub(crate) fn grub_core_partition_devices(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        for (src, t, _, core) in self.bios_boot_disks() {
            if core {
                out.push(format!("/dev/{t}"));
            } else {
                self.notes.push(format!("{src} has a BIOS boot partition, but the dump records no GRUB core in it: no BIOS boot code is written, and /dev/{t} boots by UEFI only"));
            }
        }
        out
    }

    /// The source disks GRUB reads /boot from (else /): those under its
    /// device (md members, device-mapper slaves, a multi-device btrfs's
    /// devices), or a ZFS mount's pool's.  Empty when the dump doesn't say.
    fn grub_boot_set_disks(&self) -> Vec<String> {
        let mounts = self.layout.arr(&["storage", "mounts"]);
        let Some(m) = ["/boot", "/"].iter().find_map(|t| {
            mounts
                .iter()
                .find(|m| s(m, "target").as_deref() == Some(*t))
        }) else {
            return Vec::new();
        };
        let mut out: Vec<String> = Vec::new();
        let mut add = |ds: Vec<String>| {
            for d in ds {
                if !out.contains(&d) {
                    out.push(d);
                }
            }
        };
        if let Some(dev) = s(m, "device") {
            add(self.disks_under(&dev));
            if let Some(fs) = self.btrfs_fs_on(&dev) {
                for d in fs
                    .get("devices")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    add(self.disks_under(d));
                }
            }
        } else if s(m, "fstype").as_deref() == Some("zfs") {
            if let Some(src) = s(m, "source") {
                add(self.pool_disks(src.split('/').next().unwrap_or_default()));
            }
        }
        out
    }

    /// A note for each disk whose MBR held GRUB on the source but which
    /// isn't among DEVS, the disks BIOS GRUB goes on, because debconf's
    /// grub-pc/install_devices leaves it out (grub-install run on it by
    /// hand: a mirror's second disk).  Its MBR is written anew without boot
    /// code (audit cmds2-6).
    fn grub_mbr_left_out(&mut self, devs: &[String]) {
        if self
            .layout
            .str_at(&["boot", "grub", "debconf", "grub-pc/install_devices"])
            .is_none()
        {
            return;
        }
        for d in &self.layout.disks {
            let grub = self
                .layout
                .device(&d.name)
                .and_then(|v| v.at(&["boot_code", "kind"]))
                .and_then(Value::as_str)
                == Some("grub2");
            let Some(tg) = self.names.mapping.target_of(&d.name).filter(|_| grub) else {
                continue;
            };
            let dev = format!("/dev/{tg}");
            if !devs.contains(&dev) {
                self.notes.push(format!("BIOS GRUB: {}'s MBR held GRUB's boot code on the source, but debconf's grub-pc/install_devices doesn't name it, so {dev} gets none; `grub-install {dev}` on the restored system gives it boot code again", d.name));
            }
        }
    }

    /// The target disks BIOS GRUB goes on: those debconf's
    /// grub-pc/install_devices names.  When it names none, each disk whose
    /// MBR held GRUB 2's boot code.  When it names some, but also a device
    /// the layout doesn't have (its answer is stale), each disk GRUB reads
    /// /boot from whose MBR held GRUB 2 with its core too; a disk outside
    /// that boot set that debconf leaves out stays as it was.  A stick
    /// backup of a degraded ubuntu26-zfsmirror (stick-stacks Q41 drop1)
    /// sees the guest's /dev/vda as nvme0n1, and the heal names the disk it
    /// adds for the missing one after the ZFS leaf's /dev/vdb: debconf's
    /// "/dev/vda, /dev/vdb" found only vdb, and the disk that was in the
    /// backup got no boot code.
    pub(crate) fn grub_bios_devices(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        let mut stale = false;
        if let Some(list) =
            self.layout
                .str_at(&["boot", "grub", "debconf", "grub-pc/install_devices"])
        {
            for p in list
                .split([',', ' '])
                .map(str::trim)
                .filter(|p| !p.is_empty())
            {
                match self.names.src_of_path(p) {
                    Some(src) => {
                        if let Some(d) = self.names.dev(&src) {
                            if !out.contains(&d) {
                                out.push(d);
                            }
                        }
                    }
                    None => stale = true,
                }
            }
        }
        let none = out.is_empty();
        if none || stale {
            let boot_set = if none {
                Vec::new()
            } else {
                self.grub_boot_set_disks()
            };
            for d in &self.layout.disks {
                let code = self.layout.device(&d.name).and_then(|v| v.get("boot_code"));
                let at = |k: &str| code.and_then(|c| c.get(k));
                let mut grub = at("kind").and_then(Value::as_str) == Some("grub2");
                if !none {
                    grub = grub
                        && at("grub_core_present").and_then(Value::as_bool) == Some(true)
                        && boot_set.contains(&d.name);
                }
                if let (true, Some(t)) = (grub, self.names.mapping.target_of(&d.name)) {
                    let dev = format!("/dev/{t}");
                    if !out.contains(&dev) {
                        out.push(dev);
                    }
                }
            }
        }
        out
    }

    /// The directory under EFI/ the source's loader lives in ("debian"):
    /// the one a boot entry names (`entry_bootloader_id`), else the ESP
    /// scan's (`esp_bootloader_id`).  The generic GRUB step passes over an
    /// entry's that is another system's (`others_vendor_dir`).
    pub(crate) fn bootloader_id(&self) -> String {
        self.entry_bootloader_id()
            .unwrap_or_else(|| self.esp_bootloader_id())
    }

    /// The directory under EFI/ a boot entry names: `entry_efi_dirs`'s
    /// first.
    fn entry_bootloader_id(&self) -> Option<String> {
        self.entry_efi_dirs().into_iter().next()
    }

    /// The source's `BootOrder`.
    fn boot_order(&self) -> Vec<String> {
        self.layout
            .arr(&["boot", "efi", "boot_order"])
            .iter()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect()
    }

    /// The source's boot entries on the layout's own disks.
    fn layout_entries(&self) -> Vec<&Value> {
        let on_layout = |e: &&Value| {
            e.at(&["partition", "device"])
                .and_then(Value::as_str)
                .is_some_and(|part| {
                    self.layout
                        .disks
                        .iter()
                        .any(|d| d.parts.iter().any(|p| p.name == part))
                })
        };
        self.layout
            .arr(&["boot", "efi", "entries"])
            .iter()
            .filter(on_layout)
            .collect()
    }

    /// The directories under EFI/ the boot entries name.  Only an entry on
    /// the layout's own disks can say: NVRAM outlives reinstalls, and can
    /// list other disks' loaders and long-gone systems'.  The entry that
    /// booted comes first, then `BootOrder`, then the rest.  Spelled as the
    /// entry spells it.
    fn entry_efi_dirs(&self) -> Vec<String> {
        let mut wanted: Vec<String> = self
            .layout
            .str_at(&["boot", "efi", "boot_current"])
            .map(str::to_string)
            .into_iter()
            .collect();
        wanted.extend(self.boot_order());
        let rank = |e: &Value| {
            s(e, "number")
                .and_then(|n| wanted.iter().position(|w| *w == n))
                .unwrap_or(usize::MAX)
        };
        let mut entries = self.layout_entries();
        entries.sort_by_key(|e| rank(e));
        entries
            .iter()
            .filter_map(|e| e.get("file").and_then(Value::as_str).and_then(efi_dir_of))
            .collect()
    }

    /// The directories under EFI/ holding the shim or GRUB image, in the
    /// dump's order, each with those files, on the first ESP that has any,
    /// GRUB's own (`grub_esp`, the one --efi-directory names) first; that
    /// ESP's fallback loader (EFI/BOOT/BOOTX64.EFI), when it has one; and
    /// its file list.  With none on any ESP, GRUB's own ESP's fallback and
    /// file list.  A directory is spelled as the dump first lists it, and
    /// matched without case (FAT's EFI/debian and EFI/Debian are one).
    fn esp_loader_dirs(&self) -> EspLoaders<'_> {
        let n = self.boot_names();
        let (shim, grub) = (format!("/{}", n.shim), format!("/{}", n.grub));
        let esps = self.layout.arr(&["boot", "esps"]);
        let first = self.grub_esp().parse().unwrap_or(0);
        let ordered = esps.get(first).into_iter().chain(
            esps.iter()
                .enumerate()
                .filter(|&(i, _)| i != first)
                .map(|(_, e)| e),
        );
        fn files_of(esp: Option<&Value>) -> Vec<&Value> {
            esp.and_then(|e| e.at(&["contents", "files"]))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .collect()
        }
        fn fallback_in<'v>(on_esp: &[&'v Value], fallback: &str) -> Option<&'v Value> {
            on_esp
                .iter()
                .find(|f| s(f, "path").is_some_and(|p| p.eq_ignore_ascii_case(fallback)))
                .copied()
        }
        let mut found: Vec<(String, Vec<&Value>)> = Vec::new();
        for esp in ordered {
            let on_esp = files_of(Some(esp));
            for &f in &on_esp {
                let Some(path) = f.get("path").and_then(Value::as_str) else {
                    continue;
                };
                let low = path.to_ascii_lowercase();
                if !(low.ends_with(&shim) || low.ends_with(&grub)) {
                    continue;
                }
                if let Some(id) = efi_dir_of(path) {
                    match found.iter_mut().find(|(d, _)| d.eq_ignore_ascii_case(&id)) {
                        Some((_, fs)) => fs.push(f),
                        None => found.push((id, vec![f])),
                    }
                }
            }
            if !found.is_empty() {
                let fallback = fallback_in(&on_esp, n.fallback);
                return (found, fallback, on_esp);
            }
        }
        let on_esp = files_of(esps.get(first));
        (found, fallback_in(&on_esp, n.fallback), on_esp)
    }

    /// With no boot entry (`entry_bootloader_id`), the directory the ESP
    /// says (`esp_loader_dirs`): the one holding the shim or GRUB image; of
    /// several, by the steps below, never another system's directory when
    /// the source's is named (user, 2026-12-13).  Spelled as the ESP
    /// spells it.
    fn esp_bootloader_id(&self) -> String {
        let (found, fallback, _) = self.esp_loader_dirs();
        let Some((first_found, _)) = found.first() else {
            return "debian".into();
        };
        if found.len() == 1 {
            return first_found.clone();
        }
        // Several: SparkyLinux's Calamares-made EFI/sparky and
        // securebootfix's copy of it in EFI/debian (Debian's signed GRUB
        // reads EFI/debian/grub.cfg), the dump listing EFI/debian first
        // (Sys::list is case-sensitive); a stale directory beside the live
        // one; or another system's loader on a shared ESP.  Nothing on the
        // ESP says which is the source's for certain.  The rule (user,
        // 2026-12-13): never another system's directory, even at the cost
        // of a stale one of the source's own.  In this order:
        let named = |among: &[&(String, Vec<&Value>)], name: &str| {
            among
                .iter()
                .find(|(id, _)| id.eq_ignore_ascii_case(name))
                .map(|(id, _)| id.clone())
        };
        let all: Vec<&(String, Vec<&Value>)> = found.iter().collect();
        // GRUB_DISTRIBUTOR, when it is literal (no $ or backtick: Debian's
        // own is `lsb_release ...`, Kali's and Fedora's run the shell, not
        // known without running them).
        let distributor = self
            .layout
            .str_at(&["boot", "grub", "default_grub", "GRUB_DISTRIBUTOR"])
            .filter(|d| !d.contains(['$', '`']));
        // 1. Calamares's: its grubcfg module writes its branding name
        //    (bootloaderEntryName) as GRUB_DISTRIBUTOR, and its bootloader
        //    module, unless its efiBootloaderId says another (KDE neon's
        //    "neon", OpenMandriva's), passes the same name through
        //    efi_label (`calamares_efi_label`: space, '/', '(' and ')'
        //    made '_', '-', '_', '_', char by char) as --bootloader-id
        //    (pearOS NiceC0re's 'pearOS NiceC0re' and EFI/pearOS_NiceC0re,
        //    docs/design/pearos.md), so the directory spelled so is the
        //    source's own, ahead of the one the os-release ID names
        //    (pearOS's ID is "arch", and a real Arch's EFI/arch beside it
        //    is another system's).  Matched without case.  Only a value
        //    with one of those characters in it: a one-word value
        //    (EndeavourOS's 'Arch') is step 4's.  A miss (an
        //    efiBootloaderId of its own, a value grubcfg changed) falls
        //    through to the steps below.  The os-release PRETTY_NAME is
        //    not matched: where it would name the directory (pearOS's),
        //    GRUB_DISTRIBUTOR does too.
        if let Some(id) = distributor
            .filter(|d| d.contains([' ', '/', '(', ')']))
            .and_then(|d| named(&all, &calamares_efi_label(d)))
        {
            return id;
        }
        // 2. The one the os-release ID names (sparky, debian, kali, arch,
        //    endeavouros), matched without case, of all of them: installers
        //    name the directory after the system, so it is the source's
        //    own.  A Debian's EFI/debian is never passed over for a
        //    derivative's beside it holding Debian's signed shim (Kali's),
        //    whatever the fallback loader is a copy of; nor for
        //    GRUB_DISTRIBUTOR's first word, which can be the parent
        //    distribution's (EndeavourOS's is 'Arch', its directory
        //    EFI/endeavouros).  The cost: Arch installed with
        //    --bootloader-id=GRUB, its GRUB also copied to EFI/BOOT, beside
        //    a leftover EFI/arch gets the stale "arch", and its booting
        //    fallback, a copy of EFI/GRUB's image, is not renewed: the
        //    plan says so (`unrenewed_fallback`).
        if let Some(id) = self
            .layout
            .str_at(&["os", "id"])
            .and_then(|i| named(&all, i))
        {
            return id;
        }
        // 3. With no NVRAM entry, the firmware boots the fallback loader
        //    (EFI/BOOT/BOOTX64.EFI): when it is a byte copy (esp_inventory's
        //    same_as) of some directories' shim or GRUB, only those are
        //    considered by steps 5 and 6.  That says what booted, not whose
        //    it is (on a shared ESP it can be the other system's), so it
        //    does not hide the directory step 4 names.
        let mut cands = copied_by_fallback(&found, fallback);
        if cands.is_empty() {
            cands = all.clone();
        }
        // 4. The one GRUB_DISTRIBUTOR's first word names (of a value
        //    without $ or backtick), of all of them: grub-install's default
        //    bootloader id is its first word, lower-cased, so it is the
        //    source's own too.
        if let Some(id) = distributor
            .and_then(|d| d.split_whitespace().next())
            .and_then(|d| named(&all, d))
        {
            return id;
        }
        // Nothing names the source's directory from here on, and steps 5
        // and 6 are guesses that can be another system's on a shared ESP
        // (docs/design/sparky.md says which).
        //
        // 5. Not "debian" when another directory holds the same image as
        //    EFI/debian (a copy of the installer's, as securebootfix's is).
        //    Never reached by a source whose ID is "debian" while there is
        //    an EFI/debian: step 2 took it.
        if let Some((_, deb)) = cands
            .iter()
            .find(|(id, _)| id.eq_ignore_ascii_case("debian"))
        {
            if let Some((id, _)) = cands.iter().find(|(id, fs)| {
                !id.eq_ignore_ascii_case("debian")
                    && fs
                        .iter()
                        .any(|f| deb.iter().any(|g| esp_entries_same(f, g)))
            }) {
                return id.clone();
            }
        }
        // 6. The first, in the dump's (case-sensitive) order.
        //
        // Spelled, as with one directory, as the ESP spells it, not as
        // GRUB_DISTRIBUTOR or the os-release ID does: it is the name
        // already on the disk.  FAT ignores case, so grub-install
        // --bootloader-id and the fallback copy reach the same directory
        // either way (Sparky's \EFI\Sparky\ entry and its EFI/sparky).
        cands[0].0.clone()
    }

    /// With no boot entry (`entry_bootloader_id`), the directory, as the
    /// ESP spells it, whose shim or GRUB the fallback loader (which is what
    /// boots) is a byte copy of, when that is another of `esp_loader_dirs`
    /// than ID's, and whether what it copies there is the GRUB image (not
    /// only the shim; a directory whose GRUB it copies first): load writes
    /// GRUB into EFI/ID and leaves the fallback as restored, since on a
    /// shared ESP it can be another system's (docs/design/sparky.md).
    /// Ubuntu's grub-install, which would overwrite it, is told not to
    /// (`others_fallback`, which finds it too), but for a copy of a loader
    /// in another directory by one of this system's names (`own_efi_dirs`).
    fn unrenewed_fallback(&self, id: &str) -> Option<(String, bool)> {
        if self.entry_bootloader_id().is_some() {
            return None;
        }
        let (found, fallback, _) = self.esp_loader_dirs();
        let fb = fallback?;
        let copies = copied_by_fallback(&found, Some(fb));
        if copies.iter().any(|(d, _)| d.eq_ignore_ascii_case(id)) {
            return None;
        }
        let grub = format!("/{}", self.boot_names().grub);
        let copies_grub = |fs: &[&Value]| {
            fs.iter().any(|f| {
                esp_entries_same(f, fb)
                    && s(f, "path").is_some_and(|p| p.to_ascii_lowercase().ends_with(&grub))
            })
        };
        copies
            .iter()
            .find(|(_, fs)| copies_grub(fs))
            .or_else(|| copies.first())
            .map(|(d, fs)| (d.clone(), copies_grub(fs)))
    }

    /// With no boot entry (`entry_bootloader_id`), whether the ESP's
    /// fallback loader is there and a byte copy of no shim or GRUB under
    /// EFI/ (`esp_loader_dirs`, EFI/ID's among them when it has one) nor
    /// of anything under EFI/Microsoft (Windows's bootmgfw.efi): a source
    /// whose GRUB lived only at the fallback path (grub-install
    /// --removable), beside a stale directory or none.  Neither
    /// `fallback_is_grub_copy` nor `renew`'s compare finds it a copy of
    /// EFI/ID's GRUB, so it is left as restored, but by Ubuntu's
    /// grub-install, which writes it (`grub_install_writes_fallback`).
    fn fallback_left_alone(&self) -> bool {
        if self.entry_bootloader_id().is_some() {
            return false;
        }
        let (found, fallback, files) = self.esp_loader_dirs();
        let Some(fb) = fallback else {
            return false;
        };
        let windows = |p: &str| p.to_ascii_lowercase().starts_with("efi/microsoft/");
        copied_by_fallback(&found, Some(fb)).is_empty()
            && !s(fb, "same_as").is_some_and(|p| windows(&p))
            && !files.iter().any(|f| {
                s(f, "path").is_some_and(|p| windows(&p)) && esp_entries_same(f, fb)
            })
    }

    /// Whether --reformat makes again the filesystem GRUB reads /boot from:
    /// fstab's /boot, else its /, by the device each resolves to.  Yes when
    /// the layout doesn't say.
    fn reformat_reaches_grub(&self) -> bool {
        let fstab = self.layout.arr(&["storage", "fstab"]);
        let on = |m: &str| {
            fstab
                .iter()
                .find(|e| s(e, "file").as_deref() == Some(m))
                .and_then(|e| s(e, "resolves_to"))
        };
        let grub = on("/boot").or_else(|| on("/"));
        self.opts
            .reformats
            .iter()
            .any(|(m, _)| match (&grub, on(m)) {
                (Some(g), Some(d)) => *g == d,
                _ => true,
            })
    }

    /// The note of UEFI entry E (DESC) on a dos table, HD(N,MBR,SIGNATURE,
    /// START,SIZE), when the dump ties no partition to it: it isn't
    /// recreated, said rather than dropped unseen.  None for an entry not
    /// on a dos table, or on no disk being restored: one on a disk the
    /// restore leaves alone is made nowhere and unsaid (`efi_entries`), as
    /// one on no disk of the layout's.  The signature may be zero, and more
    /// than one disk may have it (a table copied with `sfdisk -d | sfdisk`);
    /// the entry is on those of them whose partition fits it best
    /// (`entry_part`), or may be on any of them where none has it.
    fn untied_dos_entry(&self, e: &Value, desc: &str) -> Option<String> {
        let p = e.get("partition")?;
        if p.get("table").and_then(Value::as_str) != Some("dos") {
            return None;
        }
        let file = s(e, "file")?;
        let n = num(p, "number")?;
        let sig = p
            .get("uuid")
            .and_then(Value::as_str)
            .and_then(|u| u32::from_str_radix(u, 16).ok())?;
        let id = format!("0x{sig:08x}");
        let sharing: Vec<&Disk> = self
            .layout
            .disks
            .iter()
            .filter(|d| {
                d.table.as_ref().is_some_and(|t| {
                    t.kind == TableKind::Mbr && t.id.as_deref() == Some(id.as_str())
                })
            })
            .collect();
        let fit = |d: &Disk| d.parts.iter().map(|x| entry_part(p, n, x)).max();
        let best = sharing.iter().filter_map(|d| fit(d)).max().unwrap_or(0);
        let on: Vec<&str> = sharing
            .iter()
            .filter(|d| fit(d).unwrap_or(0) == best)
            .map(|d| d.name.as_str())
            .collect();
        if !on.iter().any(|d| self.names.mapping.target_of(d).is_some()) {
            return None;
        }
        let list = on.join(" and ");
        let at = match (on.as_slice(), sig) {
            ([d], 0) => format!("partition {n} of a dos table with a zero signature, as {d} has"),
            (_, 0) => format!("partition {n} of a dos table with a zero signature, as {list} have"),
            ([d], _) => format!("partition {n} of {d}'s dos table"),
            _ => {
                format!("partition {n} of a dos table with the signature {id}, which {list} share")
            }
        };
        let others: Vec<&str> = sharing
            .iter()
            .map(|d| d.name.as_str())
            .filter(|d| !on.contains(d))
            .collect();
        // A logical one first: it would stop the entry with any signature.
        let why = if n > 4 {
            "efibootmgr can't name that partition".to_string()
        } else if sig == 0 {
            "a zero signature doesn't say which disk the firmware is to look on".to_string()
        } else if best == 0 {
            "the dump has no such partition".to_string()
        } else if on.len() > 1 {
            "which of them it names isn't known".to_string()
        } else if others.is_empty() {
            "the dump ties no partition to it".to_string()
        } else {
            format!(
                "its signature is on {} too, so the dump ties no partition to it",
                others.join(" and ")
            )
        };
        Some(format!(
            "UEFI entry {desc:?} ({file}, {at}) isn't recreated: {why}. Unless the restored ESP has a loader at the fallback path (EFI/BOOT), firmware with other NVRAM (a new board, a reset) finds nothing to boot: make the entry by hand after the restore (efibootmgr --create), or install the loader with --removable"
        ))
    }

    /// The source's boot entries on the restored disks, created in reverse
    /// `BootOrder` so that the first ends up first (efibootmgr puts each new
    /// one at the front), each with its optional data.
    pub(crate) fn efi_entries(&mut self) -> Vec<Cmd> {
        let entries = self.layout.arr(&["boot", "efi", "entries"]).to_vec();
        let order = self.boot_order();
        let mut picked: Vec<&Value> = Vec::new();
        for n in &order {
            if let Some(e) = entries
                .iter()
                .find(|e| s(e, "number").as_deref() == Some(n.as_str()))
            {
                picked.push(e);
            }
        }
        // This system's entry first, where the source's first one starts
        // another system's loader with nothing to start (`put_own_first`):
        // made last, so it goes first.
        let first = self.own_first.clone();
        if let Some((e, _)) = &first {
            let n = s(e, "number");
            picked.retain(|p| n.is_none() || s(p, "number") != n);
            picked.insert(0, e);
        }
        // A healed restore (bko-stick-restore: a new disk in place of one
        // the backup's machine had lost): the source's entries name the
        // lost disk's ESP, which no disk of the layout has, and the ESP
        // fstab mounts in its place has none of them.  Each such entry
        // whose loader that ESP holds is made on it (`lost_esp_entry`);
        // never where the source has an entry for it already.
        let lost_to = self.lost_esp_target(&picked);
        // Of one lost ESP only: the PARTUUID of the first such entry in the
        // boot order (the lost disk's entries share it).
        let lost_uuid: Option<String> = lost_to.as_ref().and_then(|to| {
            picked
                .iter()
                .find(|e| self.lost_esp_entry(e, to).is_some())
                .and_then(|e| e.at(&["partition", "uuid"]).and_then(Value::as_str))
                .map(str::to_ascii_lowercase)
        });
        let mut out = Vec::new();
        let proxmox_sd = self.proxmox_systemd_boot_esps();
        // The (disk, partition, loader)s NVRAM's old copies were deleted for
        // already: a second source entry for the same loader (another
        // kernel command line) mustn't delete the first one made.
        let mut deduped: Vec<(String, u32, String)> = Vec::new();
        // The dump's partitions an entry is made for.
        let mut made: Vec<String> = Vec::new();
        for e in picked.into_iter().rev() {
            let desc = s(e, "description").unwrap_or_default();
            let mut lost = lost_to.as_ref().and_then(|to| self.lost_esp_entry(e, to));
            let uuid = e
                .at(&["partition", "uuid"])
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            if let (Some(to), Some(first)) = (&lost, &lost_uuid) {
                if !uuid.eq_ignore_ascii_case(first) {
                    let file = s(e, "file").unwrap_or_default();
                    self.notes.push(format!("UEFI entry {desc:?} ({file}) names the ESP {uuid}, which no disk of the backup has: not recreated (only the entries of {first}, the first such ESP in the boot order, are made on {to})"));
                    lost = None;
                }
            }
            let (Some(file), Some(part)) = (
                s(e, "file"),
                e.at(&["partition", "device"])
                    .and_then(Value::as_str)
                    .or(lost.as_deref()),
            ) else {
                // An entry on a dos disk being restored whose partition
                // isn't known is said, not dropped unseen: a logical one
                // (efibootmgr makes MBR entries for partitions 1-4 only), or
                // one whose signature names no one disk (zero, or shared by
                // two of the layout's dos disks).
                if let Some(note) = self.untied_dos_entry(e, &desc) {
                    self.notes.push(note);
                }
                continue;
            };
            if let Some(to) = &lost {
                self.notes.push(format!("UEFI entry {desc:?} ({file}) names the ESP {uuid}, which no disk of the backup has: made on {to}, the ESP the stick's heal put on the disk it added (fstab's {}), where grub-install writes that loader", self.grub_efi_written.as_ref().map_or("/boot/efi", |w| w.0.as_str())));
            }
            // proxmox-boot-tool init's bootctl install makes this one (the
            // same partition and file) itself: not made twice.
            if proxmox_sd.iter().any(|d| d == part)
                && file
                    .replace('/', "\\")
                    .trim_start_matches('\\')
                    .eq_ignore_ascii_case(&format!(
                        "EFI\\systemd\\{}",
                        self.boot_names().systemd_boot
                    ))
            {
                self.notes.push(format!("UEFI entry {desc:?} ({part}, {file}): proxmox-boot-tool init's bootctl install makes it again; not recreated"));
                continue;
            }
            let Some((disk, num)) = self.layout.disks.iter().find_map(|d| {
                d.parts
                    .iter()
                    .find(|p| p.name == part)
                    .map(|p| (d.name.clone(), p.number))
            }) else {
                self.notes.push(format!(
                    "UEFI entry {desc:?} isn't on the layout's disks; not recreated"
                ));
                continue;
            };
            let Some(t) = self.names.mapping.target_of(&disk) else {
                continue;
            };
            let key = (t.to_string(), num, crate::load::efidedupe::norm_path(&file));
            if !deduped.contains(&key) {
                out.push(efi_dedupe(&format!("/dev/{t}"), num, &file));
                deduped.push(key);
            }
            let mut a: Vec<String> = [
                "efibootmgr",
                "--quiet",
                "--create",
                "--disk",
                &format!("/dev/{t}"),
                "--part",
                &num.to_string(),
                "--label",
                &desc,
                "--loader",
                &file,
            ]
            .iter()
            .map(ToString::to_string)
            .collect();
            // The entry's optional data (the loader's arguments), as the
            // source had it: UCS-2 text as efibootmgr's --unicode argument,
            // anything else from a file.
            match efi_optional_data(e) {
                Some(OptionalData::Text(text)) => a.extend(["--unicode".to_string(), text]),
                Some(OptionalData::Bytes(b)) => {
                    let num_tok: String = s(e, "number")
                        .unwrap_or_default()
                        .chars()
                        .filter(char::is_ascii_alphanumeric)
                        .collect();
                    let f = format!("{RUN_DIR}/efi-optional-data-{num_tok}");
                    let qf = shell_quote(&f);
                    let octal: String = b.iter().map(|c| format!("\\{c:03o}")).collect();
                    out.push(Cmd::new(&["sh", "-c", &format!("printf '{octal}' > {qf}")]).why(format!("UEFI entry {desc:?}: its optional data, {} bytes, as the source had it", b.len())));
                    a.extend(["--append-binary-args".to_string(), f]);
                }
                None => {}
            }
            made.push(part.to_string());
            let mut c = Cmd {
                argv: a,
                ..Cmd::default()
            };
            if let Some((f, why)) = &first {
                if std::ptr::eq(e, f) {
                    c = c.why(why.clone());
                }
            }
            out.push(c);
        }
        // The source's entry for its /boot/efi named the missing disk's
        // partition, which the dump can't place (load/espdir.rs).
        if let Some((dev, to, _)) = self.tree_esp_for_boot_efi() {
            if !made.contains(&dev) {
                self.notes.push(format!("no UEFI boot entry is made for {to}, the ESP copy {dev} that takes the place of the missing disk's: the source has none for it. If the firmware doesn't start the restored system by itself, choose that disk in its boot menu"));
            }
        }
        out
    }

    /// The ESP (a partition of the layout's, by its source name) that takes
    /// a lost disk's in a healed restore: the vfat partition fstab mounts
    /// where the boot stage's grub-install writes (`grub_efi_written`), by
    /// a line bko-stick-stacks' healer re-pointed to the disk it added
    /// (`"added_by_heal": true`, beside its `resolves_to`), on a disk
    /// restored onto, when none of PICKED (the source's entries
    /// `efi_entries` makes) names it.  Nothing without that marker: a whole
    /// restore's device-null entries (old installs, other disks, firmware's
    /// "UEFI OS") are left as ever.  Not on a degraded build, whose
    /// /boot/efi resolves to nothing (`tree_esp_for_boot_efi`;
    /// bko-stick-restore makes its entries).  Only where load's boot stage
    /// runs grub-install into a directory of this system's own: a healed
    /// restore of a system load keeps the ESP's loader for (Fedora's and
    /// RHEL's shim, NixOS and Guix, systemd-boot) gets no entry here.
    fn lost_esp_target(&self, picked: &[&Value]) -> Option<String> {
        let (dir, _, _) = self.grub_efi_written.as_ref()?;
        let dir = dir.trim_end_matches('/');
        let part = self.layout.arr(&["storage", "fstab"]).iter().find_map(|e| {
            (matches!(s(e, "type").as_deref(), Some("vfat"))
                && s(e, "file").is_some_and(|f| f.trim_end_matches('/') == dir)
                && e.get("added_by_heal").and_then(Value::as_bool) == Some(true))
            .then(|| s(e, "resolves_to"))
            .flatten()
        })?;
        let disk = self
            .layout
            .disks
            .iter()
            .find(|d| d.parts.iter().any(|p| p.name == part))?;
        self.names.mapping.target_of(&disk.name)?;
        let named = picked.iter().any(|e| {
            e.at(&["partition", "device"]).and_then(Value::as_str) == Some(part.as_str())
        });
        (!named).then_some(part)
    }

    /// The partition TO (`lost_esp_target`) when E, a source entry, names a
    /// GPT partition on no disk of the layout (its device null, its
    /// PARTUUID none of the layout's) and a loader the boot stage's
    /// grub-install writes on TO: EFI/ID's GRUB, and its shim where that
    /// goes too, ID being this system's own directory.  (So never
    /// Windows's, nor a fallback or another system's loader.)
    fn lost_esp_entry(&self, e: &Value, to: &str) -> Option<String> {
        let norm = super::efidedupe::norm_path;
        if e.at(&["partition", "device"]).is_some_and(|d| !d.is_null())
            || e.at(&["partition", "table"]).and_then(Value::as_str) != Some("gpt")
        {
            return None;
        }
        let uuid = e.at(&["partition", "uuid"]).and_then(Value::as_str)?;
        let on_layout = self.layout.disks.iter().any(|d| {
            d.parts
                .iter()
                .any(|p| p.uuid.as_deref().is_some_and(|u| u.eq_ignore_ascii_case(uuid)))
        });
        if on_layout {
            return None;
        }
        let path = norm(&s(e, "file")?);
        // EFI\ID\NAME exactly: grub-install writes nothing deeper.
        let parts: Vec<&str> = path.split('\\').collect();
        let [efi, dir, name] = parts[..] else {
            return None;
        };
        if efi != "efi" || dir == "boot" {
            return None;
        }
        let n = self.boot_names();
        let (_, id, shim) = self.grub_efi_written.as_ref()?;
        (dir.eq_ignore_ascii_case(id)
            && !dir.eq_ignore_ascii_case("microsoft")
            && (name.eq_ignore_ascii_case(n.grub) || (*shim && name.eq_ignore_ascii_case(n.shim))))
        .then(|| to.to_string())
    }

    /// `refind_linux.conf` (`boot.refind.linux_conf`) is kept as restored, so
    /// every root=UUID= and rd.luks.name=UUID=NAME (or rd.luks.uuid=) in it
    /// must name a filesystem or LUKS container the layout makes with that
    /// UUID; one that doesn't is a problem now, not a boot that can't find
    /// its root.
    fn check_refind_uuids(&mut self) {
        let mut have: Vec<String> = Vec::new();
        for sect in ["disks", "md_arrays", "dm_devices"] {
            for d in self.layout.arr(&["storage", sect]) {
                let mut all = vec![d];
                all.extend(
                    d.get("partitions")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten(),
                );
                have.extend(
                    all.iter()
                        .filter_map(|x| x.at(&["content", "uuid"]).and_then(Value::as_str))
                        .map(str::to_ascii_lowercase),
                );
            }
        }
        let conf = self
            .layout
            .str_at(&["boot", "refind", "linux_conf", "path"])
            .unwrap_or("/boot/refind_linux.conf")
            .to_string();
        let mut missing: Vec<String> = Vec::new();
        for l in self.layout.arr(&["boot", "refind", "linux_conf", "lines"]) {
            for w in s(l, "options").unwrap_or_default().split_whitespace() {
                let u = if let Some(r) = w.strip_prefix("root=") {
                    r.strip_prefix("UUID=")
                        .or_else(|| r.strip_prefix("/dev/disk/by-uuid/"))
                } else if let Some(r) = w.strip_prefix("rd.luks.name=") {
                    // rd.luks.name=UUID=NAME, the UUID bare or with UUID=.
                    let r = r.strip_prefix("UUID=").unwrap_or(r);
                    r.split_once('=').map(|(u, _)| u)
                } else {
                    w.strip_prefix("rd.luks.uuid=")
                        .map(|r| r.strip_prefix("luks-").unwrap_or(r))
                };
                let Some(u) = u.filter(|u| !u.is_empty()) else {
                    continue;
                };
                let what = format!("{}={u}", w.split('=').next().unwrap_or(w));
                if !have.contains(&u.to_ascii_lowercase()) && !missing.contains(&what) {
                    missing.push(what);
                }
            }
        }
        for m in missing {
            self.problems.push(format!("rEFInd: {conf} has {m}, which no filesystem or LUKS container in the layout has; the restored system couldn't find it at boot"));
        }
    }

    /// A store system's grub.cfg (Guix's boot.store) is kept as restored,
    /// with every generation's kernel and initrd in the store: each `search
    /// --fs-uuid` and `--label` in it, the root each `linux` line names
    /// (1.5.0's root=, older Guix's --root=), each generation's root device
    /// (its boot parameters' root-device) and any root= or --root= in its
    /// kernel arguments must name a file system (or LUKS container) the
    /// layout makes with that UUID or label.  One that doesn't is a problem
    /// now, not a GRUB or initrd that can't find its root at boot.  `search
    /// --file` and a /dev path are fine.  A dump without boot.store
    /// (NixOS's) has nothing to check.
    fn check_store_grub_cfg(&mut self, st: &crate::store::StoreSystem) {
        let Some(store) = self
            .layout
            .v
            .at(&["boot", "store"])
            .filter(|v| !v.is_null())
            .cloned()
        else {
            return;
        };
        let (mut uuids, mut labels): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
        for sect in ["disks", "md_arrays", "dm_devices"] {
            for d in self.layout.arr(&["storage", sect]) {
                let mut all = vec![d];
                all.extend(
                    d.get("partitions")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten(),
                );
                for c in all.iter().filter_map(|x| x.get("content")) {
                    uuids.extend(s(c, "uuid").map(|u| u.to_ascii_lowercase()));
                    labels.extend(s(c, "label"));
                }
            }
        }
        let name = st.name;
        let cfg = store
            .at(&["grub_cfg", "path"])
            .and_then(Value::as_str)
            .unwrap_or("/boot/grub/grub.cfg")
            .to_string();
        let mut missing: Vec<String> = Vec::new();
        let mut miss = |m: String| {
            if !missing.contains(&m) {
                missing.push(m);
            }
        };
        for x in store
            .at(&["grub_cfg", "searches"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let (Some(k), Some(v)) = (s(x, "kind"), s(x, "value")) else {
                continue;
            };
            let found = match k.as_str() {
                "fs-uuid" => uuids.contains(&v.to_ascii_lowercase()),
                "label" => labels.contains(&v),
                _ => true,
            };
            if !found {
                miss(format!(
                    "{cfg} searches --{} {v}, which no file system in the layout has; the restored GRUB couldn't find it",
                    if k == "fs-uuid" { "fs-uuid" } else { "label" }
                ));
            }
        }
        let root_ok = |r: &str| {
            r.starts_with('/')
                || uuids.contains(&r.to_ascii_lowercase())
                || labels.iter().any(|l| l == r)
        };
        for r in store
            .at(&["grub_cfg", "roots"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if !root_ok(r) {
                miss(format!(
                    "{cfg} boots with root {r}, which no file system in the layout has as its UUID or label; the restored initrd couldn't find its root"
                ));
            }
        }
        for g in store
            .get("generations")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let n = g.get("number").and_then(Value::as_u64).unwrap_or(0);
            for a in g
                .get("kernel_arguments")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if let Some(r) = crate::store::root_arg(a).filter(|r| !root_ok(r)) {
                    miss(format!(
                        "generation {n} boots with root {r}, which no file system in the layout has as its UUID or label; its initrd couldn't find its root"
                    ));
                }
            }
            // Its root device (1.5.0's only word on the root: grub.cfg's
            // root= is made from it).
            let (k, v) = (
                g.at(&["root_device", "kind"]).and_then(Value::as_str),
                g.at(&["root_device", "value"]).and_then(Value::as_str),
            );
            if let (Some(k), Some(v)) = (k, v) {
                let ok = match k {
                    "uuid" => uuids.contains(&v.to_ascii_lowercase()),
                    "label" => labels.iter().any(|l| l == v),
                    _ => root_ok(v),
                };
                if !ok {
                    let what = match k {
                        "label" => format!("the label {v}"),
                        "uuid" => format!("UUID {v}"),
                        _ => v.to_string(),
                    };
                    miss(format!(
                        "generation {n}'s root device is {what}, which no file system in the layout has; its initrd couldn't find its root"
                    ));
                }
            }
        }
        for m in missing {
            self.problems.push(format!("{name}: {m}"));
        }
    }

    fn close(&mut self) -> Vec<Cmd> {
        if let Some(fam) = self.fam {
            return self.other_close(fam);
        }
        let t = &self.opts.target;
        let exe = std::env::current_exe()
            .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
        // Where the mount stage mounts nothing at the target itself (Ubuntu
        // Core: the four partitions under run/mnt), `umount --recursive`
        // of it fails, "not mounted": umount-tree (umounttree.rs) takes
        // each mount under it off instead, read from mountinfo.  Where it
        // does, nothing may be mounted there all the same: close run again,
        // or after a stop or failure before the mount stage (Start again's
        // first step, audit r2rerun-1).  Then umount-tree too, which takes
        // off whatever is under it, and finds nothing is success.
        let rooted = self.mount_points.iter().any(|p| p == t);
        let mut out = vec![if rooted {
            let (qt, qexe) = (shell_quote(t), shell_quote(&exe));
            Cmd::new(&[
                "sh",
                "-c",
                &format!(
                    "if mountpoint -q {qt}; then umount --recursive {qt}; else {qexe} umount-tree {qt}; fi"
                ),
            ])
            .may_lack(&["mountpoint", "umount"])
            .why(format!(
                "the restored tree (umount-tree when nothing is mounted at {t} itself: close run again, or after a stop before the mount stage)"
            ))
        } else {
            Cmd::new(&[exe.as_str(), "umount-tree", t]).why(format!("nothing is mounted at {t} itself: every mount under it, read from /proc/self/mountinfo, each before the one it's on"))
        }];
        // A service that started while the target was mounted (systemd's
        // udevd, logind, timesyncd: PrivateMounts and the like) has its own
        // copy of those mounts, which umount here doesn't always reach, and
        // which keeps pools, LUKS and LVM volumes busy.  Unmount it there.
        // So too in a namespace no process is in, kept by a bind mount of
        // its nsfs file: snapd keeps each snap's at /run/snapd/ns/SNAP.mnt,
        // and a snap refresh's hooks make one while load works.  The boot
        // stage's rbind of /run puts snapd's private /run/snapd/ns under
        // the target there, which umount's propagation can't take away.
        // A snap's namespace has the target under /var/lib/snapd/hostfs as
        // well: every mount point whose path ends in the target's goes.
        // With nothing mounted at the target itself, so too every mount
        // under such a path, deepest first.  The process a namespace is
        // entered by may be a short-lived one (a udev worker) gone before
        // nsenter opens its namespace ("cannot open /proc/PID/ns/mnt"):
        // the namespace counts as done only if that process is still in it
        // afterwards, else the next process in it (udevd itself) does it
        // again (ImgTest2 ubuntu24+img, 2026-12-15: the pool stayed busy).
        let qt = shell_quote(t);
        let ns_script = if qt == *t && !t.bytes().any(|b| matches!(b, b'.' | b'^')) {
            let at = if rooted {
                format!(
                    "awk -v t={t} '{{ m = $5; if (m == t || length(m) > length(t) && substr(m, length(m) - length(t) + 1) == t) print m }}'"
                )
            } else {
                format!(
                    "awk -v t={t} '{{ m = $5; i = index(m, t); if (i > 0 && (i + length(t) - 1 == length(m) || substr(m, i + length(t), 1) == \"/\")) print m }}' | LC_ALL=C sort -r"
                )
            };
            format!(
                "me=$(readlink /proc/self/ns/mnt); seen=\" $me \"; \
                 at() {{ {at}; }}; \
                 for f in /proc/[0-9]*/mountinfo; do grep -q '{t}[ /]' \"$f\" 2>/dev/null || continue; \
                 p=${{f#/proc/}}; p=${{p%/mountinfo}}; ns=$(readlink /proc/$p/ns/mnt) || continue; \
                 case $seen in *\" $ns \"*) continue;; esac; \
                 echo \"unmounting {t} in $ns (pid $p, $(cat /proc/$p/comm))\"; \
                 for m in $(at <\"$f\"); do nsenter -t \"$p\" -m umount --recursive \"$m\" || true; done; \
                 [ \"$(readlink /proc/$p/ns/mnt 2>/dev/null)\" != \"$ns\" ] || seen=\"$seen$ns \"; done; \
                 awk '{{ for (i = 7; i < NF; i++) if ($i == \"-\") {{ if ($(i + 1) == \"nsfs\" && $4 ~ /^mnt:\\[/) print $4, $5; break }} }}' /proc/self/mountinfo | \
                 while read -r ns b; do case $seen in *\" $ns \"*) continue;; esac; seen=\"$seen$ns \"; \
                 ms=$(nsenter --mount=\"$b\" cat /proc/self/mountinfo | at); [ -n \"$ms\" ] || continue; \
                 echo \"unmounting {t} in $ns (bound at $b)\"; \
                 for m in $ms; do nsenter --mount=\"$b\" umount --recursive \"$m\" || true; done; done"
            )
        } else {
            let at = if rooted {
                "T=\"$t\" awk 'BEGIN { t = ENVIRON[\"T\"] } { m = $5; if (m == t || length(m) > length(t) && substr(m, length(m) - length(t) + 1) == t) print m }'"
            } else {
                "T=\"$t\" awk 'BEGIN { t = ENVIRON[\"T\"] } { m = $5; i = index(m, t); if (i > 0 && (i + length(t) - 1 == length(m) || substr(m, i + length(t), 1) == \"/\")) print m }' | LC_ALL=C sort -r"
            };
            format!(
                "t={qt}; me=$(readlink /proc/self/ns/mnt); seen=\" $me \"; \
                 at() {{ {at}; }}; \
                 for f in /proc/[0-9]*/mountinfo; do grep -Fq -- \"$t\" \"$f\" 2>/dev/null || continue; \
                 p=${{f#/proc/}}; p=${{p%/mountinfo}}; ns=$(readlink /proc/$p/ns/mnt) || continue; \
                 case $seen in *\" $ns \"*) continue;; esac; \
                 echo \"unmounting $t in $ns (pid $p, $(cat /proc/$p/comm))\"; \
                 at <\"$f\" | while IFS= read -r m; do nsenter -t \"$p\" -m umount --recursive \"$m\" || true; done; \
                 [ \"$(readlink /proc/$p/ns/mnt 2>/dev/null)\" != \"$ns\" ] || seen=\"$seen$ns \"; done; \
                 awk '{{ for (i = 7; i < NF; i++) if ($i == \"-\") {{ if ($(i + 1) == \"nsfs\" && $4 ~ /^mnt:\\[/) print $4, $5; break }} }}' /proc/self/mountinfo | \
                 while read -r ns b; do case $seen in *\" $ns \"*) continue;; esac; seen=\"$seen$ns \"; \
                 ms=$(nsenter --mount=\"$b\" cat /proc/self/mountinfo | at); [ -n \"$ms\" ] || continue; \
                 echo \"unmounting $t in $ns (bound at $b)\"; \
                 printf '%s\\n' \"$ms\" | while IFS= read -r m; do nsenter --mount=\"$b\" umount --recursive \"$m\" || true; done; done"
            )
        };
        out.push(
            Cmd::new(&["sh", "-c", &ns_script])
                .why("other mount namespaces' copies of the target's mounts")
                .may_lack(&["nsenter"]),
        );
        out.extend(self.closers.iter().rev().cloned());
        // Stopped, each md member gets back the source's logical block size
        // field: the rescue system's kernel may have written one the
        // source's kernel takes for non-zero padding, and refuses.
        for md in self.layout.arr(&["storage", "md_arrays"]).to_vec() {
            for m in md
                .at(&["md", "members"])
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let Some(src) = s(m, "device") else { continue };
                // A faulty member left out of the create holds no
                // superblock to fix (audit cmds-1).
                if self.md_left_out.contains(&src) {
                    continue;
                }
                let Some(c) = self.layout.content(&src).cloned() else {
                    continue;
                };
                if !s(&c, "metadata").is_some_and(|v| v.starts_with('1')) {
                    continue;
                }
                let (Some(dev), Some(off)) = (self.names.dev(&src), num(&c, "super_offset_bytes"))
                else {
                    continue;
                };
                let lbs = num(&c, "logical_block_size").unwrap_or(0);
                // A member of an array assemble never made (it stopped or
                // failed at an earlier `mdadm --create`) holds no
                // superblock, as the partition stage zeroed it, and md-lbs
                // refuses it: skipped, said, 0 (audit review I-1).  A
                // superblock md-lbs can't fix still fails close.
                out.push(
                    unless_gone(
                        &["mdadm", "--examine", dev.as_str()],
                        &format!("{dev}: no md superblock (its array wasn't made), nothing to set"),
                        &[
                            exe.as_str(),
                            "md-lbs",
                            dev.as_str(),
                            &off.to_string(),
                            &lbs.to_string(),
                        ],
                    )
                    .why(format!(
                        "{src}: the md superblock as the source's kernel reads it"
                    )),
                );
            }
        }
        out
    }
}

/// `bko-holt log-copy ROOT DIR` (logcopy.rs): this restore's log, from
/// `RUN_DIR/log`, into DIR (`/var/log/bko-holt`) of the restored system
/// whose root is ROOT, made from outside the chroot by bko-holt itself: a
/// link on the way is followed inside ROOT, as a chroot would, and what is
/// in the log's place is replaced, never written through (ext-audit 003).
/// A ROOT with a link on its way is refused, and a DIR that leads into
/// ROOT's /dev, /proc, /sys or /run (the rescue host's own while this
/// stage binds them in) gets no copy.
pub(crate) fn log_copy(root: &str, dir: &str) -> Cmd {
    let exe = std::env::current_exe()
        .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
    Cmd::new(&[exe.as_str(), "log-copy", root, dir])
}

/// `bko-holt efi-dedupe DEV PART LOADER` (efidedupe.rs), just before
/// `efibootmgr --create` makes that entry: NVRAM's entries for the same
/// partition and loader, which an earlier restore onto this machine made,
/// deleted, so that each restore doesn't add another copy.
pub(crate) fn efi_dedupe(dev: &str, part: u32, loader: &str) -> Cmd {
    let exe = std::env::current_exe()
        .map_or_else(|_| "bko-holt".into(), |p| p.to_string_lossy().into_owned());
    Cmd::new(&[exe.as_str(), "efi-dedupe", dev, &part.to_string(), loader])
        .why("NVRAM's entries for this partition and loader, from an earlier restore here, deleted")
        .warns()
}

/// How well X fits the partition a UEFI entry's HD(N,MBR,SIGNATURE,START,
/// SIZE) names (P its `partition`): 2 at START for SIZE sectors, where the
/// entry gives them, and numbered N; 1 numbered N alone, as layout.rs ties
/// a primary one for an older dump; 0 not at all.  A logical one is known
/// by where it is alone where the entry says: the firmware's and the
/// kernel's numbers of those needn't agree.
fn entry_part(p: &Value, n: u64, x: &Part) -> u8 {
    let (start, sectors) = (
        num(p, "start_lba").filter(|&v| v != 0),
        num(p, "sectors").filter(|&v| v != 0),
    );
    let given = start.is_some() || sectors.is_some();
    let placed =
        given && start.is_none_or(|a| x.start_lba == a) && sectors.is_none_or(|z| x.sectors == z);
    let numbered = u64::from(x.number) == n;
    match (placed, numbered) {
        (true, true) => 2,
        (true, false) if n > 4 => 2,
        (false, true) if n <= 4 || !given => 1,
        _ => 0,
    }
}

/// A UEFI entry's optional data (the bytes after its device path).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum OptionalData {
    /// UCS-2 text, as `efibootmgr --unicode` writes it (no final NUL).
    Text(String),
    Bytes(Vec<u8>),
}

/// Each keyslot of the LUKS2 content C that a token names (its id), with the
/// token's type.
fn luks_token_keyslots(c: &Value) -> Vec<(String, Option<String>)> {
    c.get("tokens")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .flat_map(|t| {
            t.get("keyslots")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|k| {
                    k.as_str()
                        .map(str::to_string)
                        .or_else(|| k.as_u64().map(|n| n.to_string()))
                })
                .map(|k| (k, s(t, "type")))
        })
        .collect()
}

/// The LUKS2 content C's keyslots, in the dump's order.
fn luks_keyslots(c: &Value) -> impl Iterator<Item = &Value> {
    c.get("keyslots")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
}

/// The keyslot that is the typed passphrase's for sure (the user's decision,
/// 2026-12-14): the LUKS2 content C's only one that deepin's `TOKEN` and no
/// other token names.
fn deepin_passphrase_keyslot(c: &Value) -> Option<Value> {
    let named = luks_token_keyslots(c);
    let mut typed = luks_keyslots(c).filter(|k| {
        let id = s(k, "id");
        let mut by = named
            .iter()
            .filter(|(n, _)| Some(n) == id.as_ref())
            .map(|(_, t)| t.as_deref() == Some(crate::deepin::TOKEN))
            .peekable();
        by.peek().is_some() && by.all(|deepin| deepin)
    });
    match (typed.next(), typed.next()) {
        (Some(k), None) => Some(k.clone()),
        _ => None,
    }
}

/// The LUKS2 content C's keyslot that deepin's token says is its typed
/// passphrase's; else the first that no token names (a passphrase's or a key
/// file's, which on deepin its owner added); else Null: every one is a
/// token's, or which is the passphrase's can't be told.
pub(crate) fn luks_passphrase_keyslot(c: &Value) -> Value {
    deepin_passphrase_keyslot(c)
        .or_else(|| luks_untokened_keyslots(c).into_iter().next())
        .unwrap_or(Value::Null)
}

/// The packages whose version is GRUB's own (boot/packages.rs).  Debian's
/// `-signed` ones put their own before it ("1+2.12+9"), and anduinos-grub
/// and grub-btrfs count their own releases.
const GRUB_PACKAGES: &[&str] = &[
    "grub",
    "grub2",
    "grub-common",
    "grub2-common",
    "grub2-tools",
    "grub-pc",
    "grub-pc-bin",
    "grub-bios",
    "grub-i386-pc",
    "grub2-pc",
    "grub2-i386-pc",
    "grub-efi",
    "grub-efi-amd64",
    "grub-efi-amd64-bin",
    "grub-efi-ia32",
    "grub-efi-ia32-bin",
    "grub-efi-arm64",
    "grub-efi-arm64-bin",
    "grub-x86_64-efi",
    "grub-arm64-efi",
    "grub2-efi",
    "grub2-efi-x64",
    "grub2-efi-aa64",
    "grub2-x86_64-efi",
];

/// KEYSLOTS by their ids, in words: "keyslot 1", "keyslots 1, 2".
fn keyslots_called(keyslots: &[Value]) -> String {
    let ids: Vec<String> = keyslots.iter().map(|k| s(k, "id").unwrap_or_else(|| "?".into())).collect();
    format!("keyslot{} {}", if ids.len() == 1 { "" } else { "s" }, ids.join(", "))
}

/// How many times the iterations of the keyslot whose cost a new passphrase
/// would get a key file's PBKDF2 keyslot of the same hash may have before
/// that cost is in doubt (`luks_grub_passphrase_keyslot`).  cryptsetup takes
/// a keyslot's count from a benchmark of the machine as it is just then, so
/// two made alike on one machine differ by chance (2011023 and 1923992, say):
/// that says nothing of whose they are.  (Of two hashes they differ anyhow:
/// about three times as many sha256 iterations take as long as sha512's.)
const KEY_FILE_KEYSLOT_MARGIN: u64 = 2;

/// Why a keyslot isn't taken for the passphrase's, in a note's words.
const KEY_FILES: &str = "left out as a key file's (as the dump found, or crypttab's key-slot= says)";

/// PBKDF2 iterations below which a copied cost is little for a typed
/// passphrase, and worth a note when the source's may have had another
/// (a key file's argon2 one).  cryptsetup's benchmark, two seconds of
/// PBKDF2, gives millions on the farm's machines (4.4 to 7.2 million sha256
/// a second, 1.3 to 2.5 million sha512) and hundreds of thousands on one ten
/// times slower, so a count under this one is no benchmark's: somebody chose
/// it, as for a random key, which needs none (1000 is cryptsetup's least,
/// and what systemd-cryptenroll gives its own).
const WEAK_PASSPHRASE_ITERATIONS: u64 = 100_000;

/// The luks2 keyslots of C, the whole LUKS2 content, that may be the
/// passphrase's which GRUB asks for, and those left out as key files'.  The
/// one deepin's token names is the passphrase's, whatever else there is.
/// Else they are the ones no token names, less those VIEW
/// (`Builder::passphrase_cost_view`) hasn't, a key file's by the dump or
/// crypttab.
fn grub_passphrase_keyslots(c: &Value, view: &Value) -> (Vec<Value>, Vec<Value>) {
    if let Some(k) = deepin_passphrase_keyslot(c) {
        return (vec![k], Vec::new());
    }
    let left = luks_untokened_keyslots(view);
    luks_untokened_keyslots(c)
        .into_iter()
        .filter(|k| s(k, "type").is_none_or(|t| t == "luks2"))
        .partition(|k| left.contains(k))
}

/// Those of KEYSLOTS whose KDF is KDF: "pbkdf2", or "argon2", either kind.
fn keyslots_of(keyslots: &[Value], kdf: &str) -> Vec<Value> {
    keyslots
        .iter()
        .filter(|k| s(k, "kdf").is_some_and(|d| d.starts_with(kdf)))
        .cloned()
        .collect()
}

/// Why `luks_grub_passphrase_keyslot` copies no keyslot's cost.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct KeyslotDoubt {
    /// The reasons, in a note's words.
    why: Vec<String>,
    /// The hash for the new keyslot.  None for the volume key digest's,
    /// which GRUB checks whatever keyslot it opens.
    hash: Option<String>,
    /// The first keyslot that may be the passphrase's, of any KDF, for the
    /// container's key size (`luks2_key_bits`); Null when there is none.
    first: Value,
}

/// The keyslot whose cost and hash a new passphrase that GRUB asks for gets
/// (crypto-3): of the PBKDF2 ones that may be the passphrase's
/// (`grub_passphrase_keyslots` of C and VIEW), the one with the most
/// iterations (the first of those on a tie), which has at least the
/// passphrase's.  Or why none is copied, and the hash to benchmark with.
/// The whole rule, with its reasons: docs/design/layload.md, "Encryption".
/// ARGON2: the source's GRUB, in a note's words, when it may open argon2
/// keyslots (`Builder::grub_opens_argon2`).
pub(crate) fn luks_grub_passphrase_keyslot(
    c: &Value,
    view: &Value,
    argon2: Option<&str>,
) -> Result<Value, KeyslotDoubt> {
    let (left, out) = grub_passphrase_keyslots(c, view);
    let first = left.first().cloned().unwrap_or(Value::Null);
    let one = |k: &Value| keyslots_called(std::slice::from_ref(k));
    // "keyslot 1 (sha256), keyslot 2 (sha512)"
    let each = |v: &[Value], what: &dyn Fn(&Value) -> String| {
        v.iter().map(|k| format!("{} ({})", one(k), what(k))).collect::<Vec<_>>().join(", ")
    };
    let has = |v: &[Value]| if v.len() == 1 { "has" } else { "have" };
    let its = |k: &Value| num(k, "kdf_iterations");
    let hash = |k: &Value| s(k, "kdf_hash");
    let hash_word = |k: &Value| hash(k).unwrap_or_else(|| "not recorded".into());
    let pbkdf2 = keyslots_of(&left, "pbkdf2");
    let Some((_, most)) = pbkdf2
        .iter()
        .enumerate()
        .max_by_key(|(i, k)| (its(k).unwrap_or(0), std::cmp::Reverse(*i)))
    else {
        // (An argon2 cost says nothing of PBKDF2's, whatever GRUB opens.)
        let none = match deepin_passphrase_keyslot(c) {
            Some(k) => format!(
                "{}, the passphrase's as deepin's {} token says, is {}",
                one(&k),
                crate::deepin::TOKEN,
                s(&k, "kdf").unwrap_or_else(|| "of no recorded kind".into())
            ),
            None => "no keyslot that no token names is PBKDF2, or only one a key file opens, as the dump found or crypttab's key-slot= says".into(),
        };
        return Err(KeyslotDoubt {
            why: vec![format!("the source has no PBKDF2 keyslot of the passphrase's to take the cost of ({none})")],
            hash: None,
            first,
        });
    };
    let mut why = Vec::new();
    let mut new_hash = hash(most);
    // The passphrase's may be an argon2 one, and every PBKDF2 one a key
    // file's that nothing places, by a hash GRUB may not know.
    let costly = keyslots_of(&left, "argon2");
    if let Some(grub) = argon2.filter(|_| !costly.is_empty()) {
        why.push(format!(
            "the dump doesn't say which of the source's keyslots the passphrase opened: the source's GRUB ({grub}) may open argon2 ones too (2.14 and later do), so it may be {} (argon2), and {} (PBKDF2) a key file's, whose cost may be far below what a typed passphrase needs and isn't copied",
            keyslots_called(&costly),
            keyslots_called(&pbkdf2)
        ));
        new_hash = new_hash.filter(|h| h == "sha256");
    }
    // sha256 is what GRUB's install tools take a LUKS2 container to need.
    if pbkdf2.iter().any(|k| hash(k) != hash(most)) {
        let hashes: Vec<String> = pbkdf2.iter().map(|k| format!("{} {}", one(k), hash_word(k))).collect();
        why.push(format!(
            "the source's PBKDF2 keyslots don't all have the same hash ({}), and the dump doesn't say which of them the passphrase opened: another's hash may be one GRUB can't open it with, so neither a hash nor iterations are copied",
            hashes.join(", ")
        ));
        new_hash = Some("sha256".into());
    }
    // One to copy, but a key file can hold the typed passphrase itself, the
    // keyslots left then being other keys', at any cost.
    let out = if why.is_empty() { out } else { Vec::new() };
    let (same, other): (Vec<Value>, Vec<Value>) =
        keyslots_of(&out, "pbkdf2").into_iter().partition(|k| hash(k) == hash(most));
    if !other.is_empty() {
        why.push(format!(
            "{}, {KEY_FILES}, {} another hash than {}, whose cost would be copied: the key file may hold the typed passphrase itself, the iterations of two hashes don't compare, and GRUB may know only one of the two, so neither a hash nor iterations are copied",
            each(&other, &hash_word),
            has(&other),
            each(std::slice::from_ref(most), &hash_word)
        ));
        new_hash = Some("sha256".into());
    }
    let margin = its(most).map(|m| m.saturating_mul(KEY_FILE_KEYSLOT_MARGIN));
    let stronger: Vec<Value> =
        same.into_iter().filter(|k| margin.is_some_and(|m| its(k).is_some_and(|n| n > m))).collect();
    if !stronger.is_empty() {
        let cost = |k: &Value| format!("{} iterations", its(k).unwrap_or(0));
        why.push(format!(
            "{}, {KEY_FILES}, {} more than twice the iterations of {}, the most of the others: the key file may hold the typed passphrase itself, and the others be other keys', whose cost may be far below what a typed passphrase needs and isn't copied",
            each(&stronger, &cost),
            has(&stronger),
            each(std::slice::from_ref(most), &cost)
        ));
    }
    let costly = keyslots_of(&out, "argon2");
    // (The volume key digest's hash is one GRUB knows: it checked it,
    // whatever keyslot it opened.)
    let digest = luks2_digest_hash(c);
    let unsure = new_hash.as_deref().is_some_and(|h| h != "sha256" && digest.as_deref() != Some(h));
    if let Some(grub) = argon2.filter(|_| unsure && !costly.is_empty()) {
        why.push(format!(
            "{} (argon2), {KEY_FILES}, may be the one the passphrase opened: the source's GRUB ({grub}) may open argon2 ones too (2.14 and later do), the key file may hold the typed passphrase itself, and GRUB may not know the hash of {}, whose cost would be copied, so neither a hash nor iterations are copied",
            keyslots_called(&costly),
            each(std::slice::from_ref(most), &hash_word)
        ));
        new_hash = None;
    }
    if why.is_empty() {
        Ok(most.clone())
    } else {
        Err(KeyslotDoubt { why, hash: new_hash, first })
    }
}

/// The LUKS2 content C's keyslots that no token names, in the dump's order.
fn luks_untokened_keyslots(c: &Value) -> Vec<Value> {
    let named = luks_token_keyslots(c);
    luks_keyslots(c)
        .filter(|k| s(k, "id").is_none_or(|id| !named.iter().any(|(n, _)| *n == id)))
        .cloned()
        .collect()
}

/// The key size load gives luksFormat for the LUKS2 content C, the volume
/// key's: KS's, the keyslot whose cost the new passphrase's takes, or with
/// none taken one that may be the passphrase's (`KeyslotDoubt::first`); the
/// dump's first keyslot's when KS is Null.
fn luks2_key_bits(c: &Value, ks: &Value) -> Option<u64> {
    num(ks, "key_bits").or_else(|| c.at(&["keyslots", "0"]).and_then(|k| num(k, "key_bits")))
}

/// A hw-opal-crypt container (C, KS as `luks2_key_bits`'s) whose recorded
/// key, the cipher's and the drive's (256 bits) together, is more than the
/// cipher takes, so luksFormat refuses it: (its bits, the cipher's most, the
/// cipher).  None for one it takes (XTS's 256 bits and the drive's: made as
/// software encryption with 512), and for any other container.
fn opal_key_too_big(c: &Value, ks: &Value) -> Option<(u64, u64, String)> {
    let seg = c.at(&["segments", "0"])?;
    if seg.get_str("type") != Some("hw-opal-crypt") {
        return None;
    }
    // (With no cipher recorded, luksFormat's own: aes-xts-plain64.)
    let cipher = seg.get_str("encryption").unwrap_or("aes-xts-plain64");
    let max = cipher_key_max(cipher)?;
    luks2_key_bits(c, ks)
        .filter(|&k| k > max)
        .map(|k| (k, max, cipher.to_string()))
}

/// The most key bits luksFormat takes for CIPHER.  Tried on 2.7.5, 2.8.4 and
/// 2.8.9: XTS up to 512, blowfish 384, CBC and adiantum 256 and not 384 or
/// 512.  None for cipher_null, which takes any (1024 tried).
fn cipher_key_max(cipher: &str) -> Option<u64> {
    if cipher.starts_with("cipher_null") {
        None
    } else if cipher.contains("xts") {
        Some(512)
    } else if cipher.starts_with("blowfish") {
        Some(448)
    } else {
        Some(256)
    }
}

/// Whether the LUKS2 content C has inline integrity: the requirement
/// `inline-hw-tags`, cryptsetup 2.8's: the tags in the drive's own metadata,
/// with no dm-integrity device, which load refuses, under it.
fn inline_integrity(c: &Value) -> bool {
    c.at(&["config_requirements", "mandatory"])
        .and_then(Value::as_array)
        .is_some_and(|a| a.iter().any(|r| r.as_str() == Some("inline-hw-tags")))
}

/// A container with inline integrity (C, KS as `luks2_key_bits`'s) that
/// luksFormat without --integrity, all load runs, refuses: why, None when it
/// takes it (`luks_integrity_dropped` says so then), and for any other
/// container.  Tried on 2.7.5, 2.8.4
/// and 2.8.9: a key with the integrity's in it past the cipher's (XTS's 512
/// bits and hmac-sha256's 256), and a cipher with a random IV (aes-gcm-random,
/// aegis128-random, aes-xts-random), whatever its key.
fn inline_integrity_refused(c: &Value, ks: &Value) -> Option<String> {
    if !inline_integrity(c) {
        return None;
    }
    let seg = c.at(&["segments", "0"])?;
    let cipher = seg.get_str("encryption").unwrap_or("aes-xts-plain64");
    if cipher.ends_with("-random") {
        return Some(format!("its cipher, {cipher}, works only with integrity"));
    }
    let bits = luks2_key_bits(c, ks)?;
    (bits > cipher_key_max(cipher)?)
        .then(|| format!("its recorded key, {bits} bits, has the integrity's key in it and is more than {cipher} takes"))
}

/// The hash of the LUKS2 content C's volume key digest.
fn luks2_digest_hash(c: &Value) -> Option<String> {
    c.at(&["digest_hashes", "0"]).and_then(Value::as_str).map(str::to_string)
}

/// The PBKDF arguments that give a new LUKS2 keyslot the cost of the
/// source's keyslot KS (no benchmark): an unlock takes what it took there,
/// and needs no more memory than it did.  `--hash` is PBKDF2's hash, or else
/// (argon2) the volume key digest's: one --hash sets both.
pub(crate) fn luks2_keyslot_cost(c: &Value, ks: &Value) -> Vec<String> {
    let mut a = Vec::new();
    if let Some(k) = s(ks, "kdf") {
        a.push(format!("--pbkdf={k}"));
    }
    if let Some(m) = num(ks, "kdf_memory") {
        a.push(format!("--pbkdf-memory={m}"));
    }
    if let Some(c) = num(ks, "kdf_cpus") {
        a.push(format!("--pbkdf-parallel={c}"));
    }
    if let Some(t) = num(ks, "kdf_time").or_else(|| num(ks, "kdf_iterations")) {
        a.push(format!("--pbkdf-force-iterations={t}"));
    }
    if let Some(h) = s(ks, "kdf_hash").or_else(|| luks2_digest_hash(c)) {
        a.push(format!("--hash={h}"));
    }
    a
}

/// The PBKDF arguments for the restored key file's keyslot
/// (`restored_key_files`' luksAddKey) on the LUKS header C (VERSION): the
/// source's cost, not a benchmark of the machine load runs on, whose RAM
/// may be far more than the restored machine's (an argon2 keyslot that asks
/// for more memory than the machine has fails to open at boot: emergency
/// mode).  LUKS2: crypttab's `key-slot=` keyslot PIN where the dump has it;
/// else, of the keyslots no token names, the one asking for the least
/// memory (the first of those on a tie): the dump can't say which is the
/// key file's, and that one asks for no more than the key file's did, which
/// opened on the source.  None when every keyslot is a token's, or for
/// LUKS1 (PBKDF2 only, which takes no memory; the dump keeps only the
/// first keyslot's iterations).  None given: cryptsetup benchmarks, as
/// before.
pub(crate) fn key_file_keyslot_cost(c: &Value, version: &str, pin: Option<u64>) -> Vec<String> {
    if version == "1" {
        return Vec::new();
    }
    let pinned = pin.and_then(|n| {
        c.get("keyslots")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|k| s(k, "id").is_some_and(|i| i == n.to_string()))
            .cloned()
    });
    let ks = pinned.or_else(|| {
        luks_untokened_keyslots(c)
            .into_iter()
            .enumerate()
            .min_by_key(|(i, k)| (num(k, "kdf_memory").unwrap_or(0), *i))
            .map(|(_, k)| k)
    });
    ks.filter(|k| s(k, "kdf").is_some())
        .map(|k| luks2_keyslot_cost(c, &k))
        .unwrap_or_default()
}

/// The dumped entry E's optional data, from the tail of its load option
/// (`optional_data_bytes` of `load_option_hex)`: None when it has none.
pub(crate) fn efi_optional_data(e: &Value) -> Option<OptionalData> {
    let n = num(e, "optional_data_bytes").filter(|&n| n > 0)? as usize;
    let hex = s(e, "load_option_hex")?;
    let raw: Vec<u8> = (0..hex.len() / 2)
        .filter_map(|i| u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok())
        .collect();
    let b = raw.get(raw.len().checked_sub(n)?..)?.to_vec();
    if b.len() % 2 == 0 {
        let mut units: Vec<u16> = b
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        while units.last() == Some(&0) {
            units.pop();
        }
        if let Ok(t) = String::from_utf16(&units) {
            if !t.is_empty() && t.chars().all(|c| !c.is_control()) {
                return Some(OptionalData::Text(t));
            }
        }
    }
    Some(OptionalData::Bytes(b))
}

// ---- boot: Slackware ----------------------------------------------------

/// A plain kernel device path (/dev/vda2, /dev/nvme0n1p2, /dev/md0): what
/// Slackware's lilo.conf, elilo.conf and fstab name, and what changes with
/// the hardware.  Not /dev/mapper/, /dev/disk/by-*/ or /dev/VG/LV.
fn kernel_dev_path(p: &str) -> bool {
    let p = md_name(p);
    p.strip_prefix("/dev/")
        .is_some_and(|t| !t.is_empty() && !t.contains('/'))
}

/// /dev/md/N as /dev/mdN: the same array, by mdadm's name or the
/// kernel's (load assembles it as /dev/md/N; it boots as /dev/mdN).
fn md_name(p: &str) -> String {
    match p.strip_prefix("/dev/md/") {
        Some(n) if !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()) => format!("/dev/md{n}"),
        _ => p.to_string(),
    }
}

/// A whole disk's kernel name as its driver class, its place among that
/// class's disks (0 for the first) and the rest of the name: vda is
/// ("vd", 0, ""), sdab ("sd", 27, ""), nvme1n1 ("nvme", 1, "n1"; the
/// place is the controller's), mmcblk0 ("mmcblk", 0, "").  None for a
/// name the kernel doesn't hand out by place (md0, dm-0, loop0).
fn disk_class(name: &str) -> Option<(&'static str, u32, String)> {
    if let Some(rest) = name.strip_prefix("nvme") {
        let (c, ns) = rest.split_once('n')?;
        let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
        if !digits(c) || !digits(ns) {
            return None;
        }
        return Some(("nvme", c.parse().ok()?, format!("n{ns}")));
    }
    if let Some(n) = name.strip_prefix("mmcblk") {
        if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        return Some(("mmcblk", n.parse().ok()?, String::new()));
    }
    for class in ["xvd", "vd", "sd", "hd"] {
        if let Some(l) = name
            .strip_prefix(class)
            .filter(|l| !l.is_empty() && l.len() <= 4 && l.bytes().all(|b| b.is_ascii_lowercase()))
        {
            // The kernel's letters count a, ..., z, aa, ...: base 26 with
            // no zero digit.
            let place = l
                .bytes()
                .fold(0u32, |n, b| n * 26 + u32::from(b - b'a') + 1)
                - 1;
            return Some((class, place, String::new()));
        }
    }
    None
}

/// `disk_class`'s inverse: the kernel's name for the disk of CLASS at PLACE.
fn class_disk(class: &str, place: u32, rest: &str) -> String {
    match class {
        "nvme" | "mmcblk" => format!("{class}{place}{rest}"),
        _ => {
            let (mut n, mut l) = (place + 1, Vec::new());
            while n > 0 {
                l.push(b'a' + ((n - 1) % 26) as u8);
                n = (n - 1) / 26;
            }
            l.reverse();
            format!("{class}{}{rest}", String::from_utf8_lossy(&l))
        }
    }
}

/// "first", "second", ... for a place among a class's disks (0 the first).
fn place_word(place: u32) -> String {
    const W: [&str; 8] = [
        "first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth",
    ];
    W.get(place as usize)
        .map_or_else(|| format!("{}th", place + 1), ToString::to_string)
}

/// Whether the kernel names a class's disks by where they are attached
/// rather than by the order it finds them: mmcblk by its host
/// controller's index (`mmc_block` takes host->index, set by the device
/// tree's or ACPI's aliases), xvd by the vdev the Xen domain's config
/// gives it, hd by its IDE channel and position.  Taking another disk out
/// renames none of them.  vd, sd and nvme are numbered as found, the
/// first free number first.
fn fixed_class(class: &str) -> bool {
    matches!(class, "mmcblk" | "xvd" | "hd")
}

/// The name target disk TARGET will have when the restored machine boots,
/// of TARGETS (every target disk of the plan, the machine's disks then):
/// its own driver class, at its place among the targets of that class, in
/// the kernel's order.  The rescue's own disk and any other disk that
/// isn't a target are left out, as gone by then.  A `fixed_class` disk keeps
/// the name it has here.  None when the name isn't one `disk_class` knows.
fn boot_name_of(target: &str, targets: &[&str]) -> Option<String> {
    let (class, place, rest) = disk_class(target)?;
    if fixed_class(class) {
        return Some(target.to_string());
    }
    let mut before: Vec<u32> = targets
        .iter()
        .filter_map(|t| disk_class(t))
        .filter(|(c, p, _)| *c == class && *p < place)
        .map(|(_, p, _)| p)
        .collect();
    before.sort_unstable();
    before.dedup();
    Some(class_disk(class, before.len() as u32, &rest))
}

/// The name of the lilo.conf copy `lilo_cmds` runs lilo on: the config's
/// own name with this added, beside it.
const LILO_COPY_SUFFIX: &str = ".bko-holt";

/// Shell for `mkinitrd_wrap`: `w DIR` says which directory DIR is, in one
/// line that is the same after its file system is mounted again: its inode
/// and birth time (in seconds since 1970, whatever the time zone), or its
/// device and inode where `stat` has no birth time (0, or no number: busybox).
/// Empty where there is none.
const WHICH_DIR: &str = "w() { i=$(stat -c '%i %W' \"$1\" 2>/dev/null); case ${i#* } in '' | 0 | *[!0-9]*) i=$(stat -c '%d %i' \"$1\" 2>/dev/null) ;; esac; printf '%s\\n' \"$i\"; }; ";

/// lilo 24.2's longest kernel command line (lilo.h's `COMMAND_LINE_SIZE`
/// 512, less its NUL): a longer append= it refuses, a longer line it cuts.
const LILO_CMDLINE_MAX: usize = 511;

/// Whether H is a number as lilo writes root= into the kernel's command
/// line (bsect_common's `root=%x`): 1 to 8 hex digits.
fn lilo_hex(h: &str) -> bool {
    (1..=8).contains(&h.len()) && h.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The block majors a driver that asks for any gets: register_blkdev(0,
/// ..) takes the first free one from 254 down (block/genhd.c), within
/// devices.txt's 240-254 for local use.  `virtio_blk`'s is one, 254 under
/// one kernel and 253 under another, as other such drivers load first.
const DYNAMIC_BLOCK_MAJORS: std::ops::RangeInclusive<u64> = 240..=254;

/// BLOCK_EXT_MAJOR (include/linux/major.h): the extended block major,
/// whose minors the kernel hands out in discovery order (NVMe partitions,
/// sd partitions past 15, mmcblk past 7), so a number in it may name
/// another device on the restored hardware (a second NVMe found first).
const BLOCK_EXT_MAJOR: u64 = 259;

/// Whether lilo's `root=HEX` (glibc's makedev of the device's st_rdev where
/// lilo ran) is the device the source's kernel numbers DEVNO
/// (major, minor), so the map's number alone finds the same / on the
/// restored machine: the same minor, and the same major, or two dynamic
/// majors (`DYNAMIC_BLOCK_MAJORS`) when no other device in the dump
/// (OTHERS, every device's devno, DEVNO's included or not) has HEX's own
/// major:minor, since lilo may have run under another kernel than the one
/// dumped (Slackware's installer: virtio_blk 254 there, 253 under the huge
/// kernel).  The minor is the device's place on its driver's disks (vda2
/// 2, vdb2 18), which a renumbered major keeps.  Never for
/// `BLOCK_EXT_MAJOR`, on either side: its minors are discovery order.
fn lilo_hex_is(h: &str, (ma, mi): (u64, u64), others: &[(u64, u64)]) -> bool {
    let Some(n) = lilo_hex(h).then(|| u64::from_str_radix(h, 16).ok()).flatten() else {
        return false;
    };
    let (hma, hmi) = ((n >> 8) & 0xfff, (n & 0xff) | ((n >> 12) & 0xf_ff00));
    if hma == BLOCK_EXT_MAJOR || ma == BLOCK_EXT_MAJOR || hmi != mi {
        return false;
    }
    hma == ma
        || (DYNAMIC_BLOCK_MAJORS.contains(&hma)
            && DYNAMIC_BLOCK_MAJORS.contains(&ma)
            && !others.contains(&(hma, hmi)))
}

/// Whether lilo writes this root= as a device number (bsect.c's
/// `bsect_common)`: any but `current`, /dev/mapper/..., LABEL= and UUID=,
/// which go through as text.  Only /dev/ paths are rewritten here.
fn lilo_numbers_root(root: &str) -> bool {
    root.starts_with("/dev/") && !root.starts_with("/dev/mapper/")
}

/// boot.lilo's items as written (`lilo_list`'s `key` or `key=value`) back
/// into lilo.conf items.
fn lilo_dump_items(v: &Value) -> Option<Vec<crate::boot::LiloItem>> {
    let a = v.get("options").and_then(Value::as_array)?;
    Some(
        a.iter()
            .filter_map(Value::as_str)
            .map(|o| match o.split_once('=') {
                Some((k, v)) => (k.to_string(), Some(v.to_string())),
                None => (o.to_string(), None),
            })
            .collect(),
    )
}

/// lilo.conf as boot.lilo recorded it (its global items, then each image=
/// or other= with its items, in order), written out again for lilo -C,
/// with `root=DEV` at the end of the append= of each image whose root=
/// (its own, else the global one) lilo would turn into a device number.
/// lilo writes such a root= as the device's major:minor under the rescue
/// kernel, and `virtio_blk`'s major is dynamic (254 under the rescue kernel,
/// 253 under Slackware 15's huge kernel), so a kernel with no initrd would
/// look for another device; the kernel takes the last root= it sees and
/// finds /dev/NAME by itself.  The image gets its own append= with it: the
/// one it has, else the global one it inherits (an image's append= replaces
/// the global one in lilo), so other images, which may have other roots,
/// keep theirs.  Images with literal=, or a root= already in append= or
/// addappend=, are left as they are.  So is STOCK, the image the source
/// booted when its command line is the one lilo makes from a stock
/// lilo.conf, with root= only as the number (`lilo_stock_image`), and its
/// root= has the source's number (NUMBER, below): the map then gives its
/// kernel the source's line, byte for byte, and the source's number, which
/// the restored kernel gives the same device.  A source whose line also
/// has a root= by name (Slackware's installer as the test guests' bootstrap
/// runs it, or a map from an earlier bko-holt load) gets it again.
///
/// lilo also opens the devices boot=, disk=, root=, table=,
/// raid-extra-boot= and other= name when it runs, in the rescue, where the
/// source's names may be other disks (the rescue's own /dev/vda while the
/// target is /dev/vdb): RESCUE gives the name the rescue has for a source
/// device when it differs, and the copy names that one in each of them,
/// global or a section's, and in each other= section's device.  The
/// kernel's root= by name stays the source's, the name it has at boot
/// (Decision 5).
///
/// lilo writes a root= it numbers into the map, as the kernel's
/// `root=HEX` (bsect.c's `bsect_common`: `root=%x` of the device's `st_rdev`),
/// so under the rescue kernel it would store the rescue's number for the
/// target's partition (fe12 for /dev/vdb2), not the source's.  NUMBER
/// gives the number the source's map has for a source device, as lilo.conf
/// takes it (`0xfe02`: `dev_number`'s stat fails on it, and `to_number`'s
/// strtol(..., 0) reads it); the copy's root= is that, wherever it has one,
/// so the map stores the source's.  Without one it is renamed as above,
/// and an image with literal= and no root= in it, whose kernel would take
/// the number lilo writes, is refused when its root= is renamed.
/// Ok(None) when the copy would change nothing, else the copy; Err when
/// the copy couldn't say what the user's file says, or lilo would refuse
/// it.
fn lilo_root_copy(
    lilo: &Value,
    rescue: &dyn Fn(&str) -> Option<String>,
    number: &dyn Fn(&str) -> Option<String>,
    stock: Option<&Value>,
) -> Result<Option<LiloCopy>, String> {
    use crate::boot::lilo_get;
    let conf = s(lilo, "conf").unwrap_or_else(|| crate::boot::LILO_CONF.into());
    let Some(mut global) = lilo_dump_items(lilo) else {
        return Err(format!(
            "the dump's boot.lilo doesn't keep {conf}'s items (options), so bko-holt can't write the copy of it lilo runs on"
        ));
    };
    let g = |k: &str| lilo_get(&global, k).map(str::to_string);
    let flag = |its: &[crate::boot::LiloItem], k: &str| {
        its.iter().chain(global.iter()).any(|(x, _)| x == k)
    };
    let mut sections: Vec<(String, String, Vec<crate::boot::LiloItem>)> = Vec::new();
    let mut added: Vec<String> = Vec::new();
    let mut renamed: Vec<String> = Vec::new();
    let mut numbered: Vec<String> = Vec::new();
    let mut unnamed: Vec<String> = Vec::new();
    for img in lilo
        .get("images")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let kind = s(img, "kind").unwrap_or_else(|| "image".into());
        let path = s(img, "path").unwrap_or_default();
        let Some(mut its) = lilo_dump_items(img) else {
            return Err(format!(
                "the dump's boot.lilo doesn't keep the items of {conf}'s {kind}={path} (options), so bko-holt can't write the copy of it lilo runs on"
            ));
        };
        let root = lilo_get(&its, "root")
            .map(str::to_string)
            .or_else(|| g("root"));
        let has_root = |t: Option<&str>| {
            t.unwrap_or("")
                .split_whitespace()
                .any(|w| w.starts_with("root="))
        };
        if let Some(root) = root.clone().filter(|r| {
            kind == "image" && lilo_numbers_root(r) && lilo_get(&its, "literal").is_none()
        }) {
            let own = its.iter().rposition(|(k, _)| k == "append");
            let append = match own {
                Some(i) => its[i].1.clone(),
                None => g("append"),
            };
            // The source booted it with lilo's line from a stock lilo.conf
            // (root= only as the number), and the copy gives lilo that
            // number: the map gets the source's line as it was.
            let as_source = stock == Some(img)
                && kernel_dev_path(root.trim())
                && number(root.trim()).is_some();
            if as_source && !has_root(append.as_deref()) && !has_root(lilo_get(&its, "addappend")) {
                let label = lilo_get(&its, "label").unwrap_or(&path).to_string();
                unnamed.push(format!("{label}: root={}", md_name(&root)));
            } else if !has_root(append.as_deref()) && !has_root(lilo_get(&its, "addappend")) {
                let dev = md_name(&root);
                let new = match append.as_deref() {
                    Some(a) if !a.trim().is_empty() => format!("{a} root={dev}"),
                    _ => format!("root={dev}"),
                };
                // The line lilo makes (bsect_common): [ro ][rw ]root=HEX
                // [ramdisk=N ]APPEND [ADDAPPEND], less a last space; the
                // device number at its longest, 8 hex digits.
                let mut line = String::new();
                if flag(&its, "read-only") {
                    line += "ro ";
                }
                if flag(&its, "read-write") {
                    line += "rw ";
                }
                line += "root=ffffffff ";
                if let Some(r) = lilo_get(&its, "ramdisk")
                    .map(str::to_string)
                    .or_else(|| g("ramdisk"))
                {
                    line += &format!("ramdisk={r} ");
                }
                line += &new;
                line.push(' ');
                line += lilo_get(&its, "addappend").unwrap_or("");
                let n = line.strip_suffix(' ').unwrap_or(&line).len();
                let label = lilo_get(&its, "label").unwrap_or(&path).to_string();
                if n > LILO_CMDLINE_MAX {
                    return Err(format!(
                        "{conf}'s image {label} would have a kernel command line of up to {n} characters with root={dev} added to its append=, over lilo's {LILO_CMDLINE_MAX}; bko-holt adds it because lilo writes root={root} as the device's number under the rescue kernel, which the restored kernel may number otherwise"
                    ));
                }
                match own {
                    Some(i) => its[i].1 = Some(new),
                    None => its.push(("append".into(), Some(new))),
                }
                added.push(format!("{label}: root={dev}"));
            }
        }
        // literal= replaces the whole command line: with no root= in it the
        // kernel takes the device number lilo writes for root=, which lilo
        // would take from the rescue's device of the target's name here, a
        // number the restored kernel needn't give it.
        if let (Some(lit), Some(root)) = (
            lilo_get(&its, "literal").filter(|_| kind == "image"),
            root.as_deref(),
        ) {
            if !has_root(Some(lit))
                && lilo_numbers_root(root)
                && kernel_dev_path(root)
                && rescue(root).is_some()
                && number(root).is_none()
            {
                let label = lilo_get(&its, "label").unwrap_or(&path);
                return Err(format!(
                    "{conf}'s image {label} has literal= with no root= in it, so its kernel finds / by the device number lilo writes for root={root}, which lilo would take here from the rescue's name for the target's disk (a number the restored kernel needn't give it); bko-holt can't give that image root= by name"
                ));
            }
        }
        sections.push((kind, path, its));
    }
    // Every device lilo opens when it runs, here in the rescue, as the
    // rescue names the target's: boot= (the disk whose MBR it writes),
    // disk= (one it describes), root= (whose number it writes; the kernel
    // finds / by root= by name in append=, the source's, when it has one),
    // table= (an other= section's partition table), raid-extra-boot='s
    // disks, and each other= section's device (whose boot sector it
    // chain-loads).  PREFIX names a section's item.
    let mut rename =
        |prefix: &str, its: &mut Vec<crate::boot::LiloItem>, other: Option<&mut String>| {
            if let Some(path) = other.filter(|p| kernel_dev_path(p)) {
                if let Some(r) = rescue(path) {
                    let line = format!("{prefix}other={path} as {r}");
                    if !renamed.contains(&line) {
                        renamed.push(line);
                    }
                    *path = r;
                }
            }
            for (k, v) in its.iter_mut().filter(|(k, _)| {
                matches!(
                    k.as_str(),
                    "root" | "boot" | "disk" | "table" | "raid-extra-boot"
                )
            }) {
                let Some(old) = v.clone() else { continue };
                let key: &str = k;
                // root=: the source's number, which lilo writes as it is.
                if let Some(n) = Some(old.trim())
                    .filter(|t| key == "root" && kernel_dev_path(t) && lilo_numbers_root(t))
                    .and_then(number)
                {
                    let line = format!("{prefix}root={old} as {n}");
                    if !numbered.contains(&line) {
                        numbered.push(line);
                    }
                    *v = Some(n);
                    continue;
                }
                let one = |d: &str| {
                    let t = d.trim();
                    (kernel_dev_path(t) && (key != "root" || lilo_numbers_root(t)))
                        .then(|| rescue(t))
                        .flatten()
                        .unwrap_or_else(|| d.to_string())
                };
                let new = if key == "raid-extra-boot" {
                    old.split(',').map(one).collect::<Vec<_>>().join(",")
                } else {
                    one(&old)
                };
                if new == old {
                    continue;
                }
                let line = format!("{prefix}{k}={old} as {new}");
                if !renamed.contains(&line) {
                    renamed.push(line);
                }
                *v = Some(new);
            }
        };
    for (kind, path, its) in &mut sections {
        let label = lilo_get(its, "label").unwrap_or(path.as_str()).to_string();
        rename(
            &format!("{label}'s "),
            its,
            (kind == "other").then_some(path),
        );
    }
    rename("", &mut global, None);
    if added.is_empty() && renamed.is_empty() && numbered.is_empty() && unnamed.is_empty() {
        return Ok(None);
    }
    // lilo_items reads no escapes or variables, so an item with a quote, a
    // backslash or a $ (lilo expands $VAR) may not be what lilo read; and
    // password="" keeps the passwords in CONF.shs, named after the config
    // lilo runs on, which the copy's name would miss.
    let all = global
        .iter()
        .chain(sections.iter().flat_map(|(_, _, its)| its.iter()));
    for (k, v) in all {
        if k == "password" && v.as_deref() == Some("") {
            return Err(format!(
                "{conf} has password=\"\", whose passwords lilo keeps in {conf}.shs, beside the config it runs on; bko-holt runs lilo on a copy of {conf} (to give the kernel root= by name) and doesn't support that"
            ));
        }
    }
    let odd = |t: &str| t.contains(['"', '\\', '$']);
    let mut bad = global
        .iter()
        .chain(sections.iter().flat_map(|(_, _, its)| its.iter()))
        .map(|(k, v)| (k.as_str(), v.as_deref()))
        .chain(
            sections
                .iter()
                .map(|(k, p, _)| (k.as_str(), Some(p.as_str()))),
        );
    if let Some((k, v)) = bad.find(|(k, v)| odd(k) || v.is_some_and(odd)) {
        return Err(format!(
            "{conf}'s {k}{} has a quote, backslash or $, which bko-holt can't write into the copy of {conf} it runs lilo on (to give the kernel root= by name, and lilo the target's disks by the rescue's names) as lilo reads it",
            v.map(|v| format!("={v}")).unwrap_or_default()
        ));
    }
    let item = |(k, v): &crate::boot::LiloItem| match v {
        Some(v) => format!("{k}=\"{v}\"\n"),
        None => format!("{k}\n"),
    };
    let copy = LiloCopy {
        text: String::new(),
        added,
        renamed,
        numbered,
        unnamed,
    };
    let mut text = format!(
        "# bko-holt load: {conf} {}; lilo is run on this copy, then it is removed\n",
        copy.what()
    );
    text.extend(global.iter().map(item));
    for (kind, path, its) in &sections {
        text += &format!("{kind}=\"{path}\"\n");
        text.extend(its.iter().map(|i| format!("  {}", item(i))));
    }
    Ok(Some(LiloCopy { text, ..copy }))
}

/// `lilo_root_copy`'s copy of lilo.conf: its text, each `LABEL: root=DEV`
/// added to an append=, each device named as the rescue names it
/// (`boot=/dev/vda as /dev/vdb`), each root= given as the source's
/// device number (`Linux's root=/dev/vda2 as 0xfe02`), and each
/// `LABEL: root=DEV` not added, as the source's command line has none.
#[derive(Debug, PartialEq)]
struct LiloCopy {
    text: String,
    added: Vec<String>,
    renamed: Vec<String>,
    numbered: Vec<String>,
    unnamed: Vec<String>,
}

impl LiloCopy {
    /// What the copy changes, as its first line and the plan say it.
    fn what(&self) -> String {
        let mut w = Vec::new();
        if !self.added.is_empty() {
            w.push(format!(
                "with root= by name added to append= ({})",
                self.added.join(", ")
            ));
        }
        if !self.renamed.is_empty() {
            w.push(format!(
                "with the devices lilo opens named as the rescue names the target's ({})",
                self.renamed.join(", ")
            ));
        }
        if !self.numbered.is_empty() {
            w.push(format!(
                "with root= as the device number the source's map has ({})",
                self.numbered.join(", ")
            ));
        }
        if !self.unnamed.is_empty() {
            w.push(format!(
                "with no root= by name added to append= where the source's command line has none ({})",
                self.unnamed.join(", ")
            ));
        }
        w.join(" and ")
    }
}

/// `geninitrd_steps`' result: (image, the commands remaking it) for each
/// image remade, and notes on those that stay as restored.
type GeninitrdSteps = (Vec<(String, Vec<Cmd>)>, Vec<String>);

impl Builder<'_> {
    /// The name the rescue has for the target of source device P (a kernel
    /// name, /dev/md/N as /dev/mdN) when it isn't P: what a tool run here in
    /// the rescue (lilo, `mkinitrd_command_generator.sh`) must open for the
    /// device the restored system calls P at boot.
    fn rescue_name(&self, p: &str) -> Option<String> {
        let src = self
            .names
            .src_of_path(&md_name(p))
            .or_else(|| self.names.src_of_path(p))?;
        self.names.dev(&src).filter(|t| md_name(t) != md_name(p))
    }

    /// The source's kernel command line as the dump recorded it, word by
    /// word (boot.cmdline.words; none in a dump that has no boot.cmdline).
    fn cmdline_words(&self) -> Vec<&str> {
        self.layout
            .arr(&["boot", "cmdline", "words"])
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .collect()
    }

    /// The image of the dump's boot.lilo the source booted: LILO is the
    /// loader, and the image's label (else its file's name) is the command
    /// line's BOOT_IMAGE=.  None when the dump says neither.
    fn lilo_booted(&self) -> Option<&Value> {
        let words = self.cmdline_words();
        let booted = words
            .iter()
            .find_map(|w| w.strip_prefix("BOOT_IMAGE="))
            .filter(|_| self.layout.str_at(&["boot", "loader", "name"]) == Some("lilo"))?;
        self.layout
            .v
            .at(&["boot", "lilo", "images"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .find(|i| {
                s(i, "kind").as_deref() != Some("other")
                    && s(i, "label")
                        .or_else(|| s(i, "path").and_then(|p| p.rsplit('/').next().map(str::to_string)))
                        .as_deref()
                        == Some(booted)
            })
    }

    /// The image the source booted (`lilo_booted`) when its command line
    /// is the one lilo makes from a stock lilo.conf: one root=, lilo's
    /// `root=HEX` (bsect_common's), and no root= by name after it, as
    /// Slackware's own lilo writes it after a kernel update.  For
    /// `lilo_root_copy`, which then adds no root= by name to its append=,
    /// so the map's number alone finds /.  So HEX must be the device the
    /// image's root= names now (`lilo_hex_is`): lilo.conf's root= changed
    /// and lilo run again, with the dump taken before the reboot, the line
    /// still has the old device's number, which the copy would keep.
    /// None when the dump has no command line (an older dump, or one with
    /// no boot.cmdline), the line has a root= by name, or HEX can't be
    /// checked against the dump's devno, isn't that device, or is in major
    /// 259, whose minors are discovery order: root= by name is added as
    /// before.
    fn lilo_stock_image(&self) -> Option<&Value> {
        let roots: Vec<&str> = self
            .cmdline_words()
            .into_iter()
            .filter_map(|w| w.strip_prefix("root="))
            .collect();
        let [h] = roots.as_slice() else {
            return None;
        };
        let image = self.lilo_booted()?;
        let root = s(image, "root").or_else(|| self.layout.str_at(&["boot", "lilo", "root"]).map(str::to_string))?;
        let root = root.trim();
        (kernel_dev_path(root) && lilo_numbers_root(root))
            .then(|| self.source_devno(root))
            .flatten()
            .filter(|&d| {
                let all: Vec<(u64, u64)> = self.dump_devnos().into_iter().map(|(_, d)| d).collect();
                lilo_hex_is(h, d, &all)
            })
            .map(|_| image)
    }

    /// The device number the source's /boot/map has for lilo.conf's root=
    /// source device P, as lilo.conf takes a number (`0xfe02`), for
    /// `lilo_root_copy`.  The source's lilo wrote it where it ran, which may
    /// not be the source's own kernel (Slackware's installer runs lilo
    /// under its own, where `virtio_blk` is 254, and the huge kernel's is
    /// 253), so the booted image's is read back from the source's command
    /// line, where LILO put it (`BOOT_IMAGE=Linux ro root=fe02 ...`), for
    /// every root= naming that image's device.  Another device's is the one
    /// the source's kernel gave it (the dump's devno), what the source's
    /// lilo would write when run there.  None when the dump has neither.
    fn lilo_root_number(&self, p: &str) -> Option<String> {
        let words = self.cmdline_words();
        let lilo = self.layout.v.at(&["boot", "lilo"])?;
        let root = self
            .lilo_booted()
            .and_then(|i| s(i, "root").or_else(|| s(lilo, "root")));
        // bsect_common's `root=%x`, the first root= on the line: after it
        // only the append= the user gave.
        let hex = words
            .iter()
            .find_map(|w| w.strip_prefix("root="))
            .filter(|h| lilo_hex(h));
        if let (Some(r), Some(h)) = (root, hex) {
            if md_name(&r) == md_name(p) {
                return Some(format!("0x{}", h.to_ascii_lowercase()));
            }
        }
        let (ma, mi) = self.source_devno(p)?;
        // glibc's makedev, as lilo's int st_rdev holds it.
        (ma <= 0xfff && mi <= 0xf_ffff)
            .then(|| format!("0x{:x}", ((mi & 0xf_ff00) << 12) | (ma << 8) | (mi & 0xff)))
    }

    /// The major:minor the source's kernel gave source device P (a kernel
    /// name), from the dump's devno; None when the dump has none for it.
    fn source_devno(&self, p: &str) -> Option<(u64, u64)> {
        let src = self
            .names
            .src_of_path(&md_name(p))
            .or_else(|| self.names.src_of_path(p))?;
        self.dump_devnos()
            .into_iter()
            .find(|(n, _)| *n == src)
            .map(|(_, d)| d)
    }

    /// Every disk's and partition's name and major:minor in the dump
    /// (storage.disks' devno), those with a devno that reads.
    fn dump_devnos(&self) -> Vec<(String, (u64, u64))> {
        self.layout
            .arr(&["storage", "disks"])
            .iter()
            .flat_map(|d| {
                std::iter::once(d).chain(
                    d.get("partitions")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten(),
                )
            })
            .filter_map(|d| {
                let devno = s(d, "devno")?;
                let (ma, mi) = devno.split_once(':')?;
                Some((s(d, "name")?, (ma.parse().ok()?, mi.parse().ok()?)))
            })
            .collect()
    }

    /// Whether source device P (a kernel name) is the name its target has
    /// when the restored machine boots (`slackware_device_names`' rule: the
    /// same class, in the same place among the target's disks of that
    /// class; a device on no such disk by its name here).
    fn boot_name_holds(&self, p: &str) -> bool {
        let src = self
            .names
            .src_of_path(&md_name(p))
            .or_else(|| self.names.src_of_path(p));
        let Some(here) = src.as_deref().and_then(|x| self.names.dev(x)) else {
            return false;
        };
        let targets: Vec<&str> = self
            .names
            .mapping
            .pairs
            .iter()
            .map(|(_, t)| t.as_str())
            .collect();
        let disk = src.as_deref().and_then(|x| {
            self.layout
                .disks
                .iter()
                .find(|d| d.name == x || d.parts.iter().any(|q| q.name == x))
        });
        let boot = disk.and_then(|d| {
            let t = self.names.mapping.target_of(&d.name)?;
            disk_class(&d.name)?;
            disk_class(t)?;
            boot_name_of(t, &targets).map(|b| (b, d.name.clone()))
        });
        match boot {
            Some((b, d)) => b == d,
            None => md_name(&here) == md_name(p),
        }
    }

    /// The source's / when --reformat makes it again: (its old type, its
    /// new type), from the edited layout (fstab's / and the device it
    /// resolves to, whose content `reformat::apply` marked).
    fn root_reformat(&self) -> Option<(String, String)> {
        if !self.opts.reformats.iter().any(|(m, _)| m == "/") {
            return None;
        }
        let e = self
            .layout
            .arr(&["storage", "fstab"])
            .iter()
            .find(|e| s(e, "file").as_deref() == Some("/"))?;
        let d = crate::load::layout::find_device(&self.layout.v, &s(e, "resolves_to")?)?;
        let from = d
            .at(&["content", "reformatted_from"])
            .and_then(Value::as_str)?;
        let to = d.at(&["content", "type"]).and_then(Value::as_str)?;
        Some((from.to_string(), to.to_string()))
    }

    /// Slackware's mkinitrd step, as the dump read it
    /// (boot.initramfs.mkinitrd): the source's own command
    /// (/boot/initrd-tree/command_line) with -k for its kernels, else
    /// `mkinitrd -F` from /etc/mkinitrd.conf; Err with why neither can run.
    fn mkinitrd_cmd(&self, t: &str) -> Result<Cmd, String> {
        let m = self
            .layout
            .v
            .at(&["boot", "initramfs", "mkinitrd"])
            .cloned()
            .unwrap_or(Value::Null);
        let kernels: Vec<String> = m
            .get("kernels")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|k| k.as_str().map(str::to_string))
            .collect();
        let output = s(&m, "output").unwrap_or_else(|| crate::boot::MKINITRD_OUTPUT.into());
        if kernels.is_empty() {
            return Err(format!(
                "no kernel in /lib/modules to make it for, so the restored {output} stays"
            ));
        }
        let k = kernels.join(", ");
        let mut argv = vec!["chroot".to_string(), t.to_string()];
        let root = self.root_reformat();
        if let Some(r) = s(&m, "command_line").and_then(|c| {
            crate::boot::mkinitrd_replay(
                &c,
                &kernels,
                &output,
                root.as_ref().map(|(f, t)| (f.as_str(), t.as_str())),
            )
        }) {
            argv.extend(r);
            let fs = root
                .map(|(f, t)| {
                    format!(", with --reformat's / as {t}: -f {t}, and {t} for {f} in -m")
                })
                .unwrap_or_default();
            return Ok(Cmd {
                argv,
                ..Cmd::default()
            }
            .why(format!(
                "the initrd, by the source's own mkinitrd command ({}), for kernel {k}{fs}",
                crate::boot::MKINITRD_COMMAND_LINE
            )));
        }
        if s(&m, "conf").is_some() {
            argv.extend([
                "mkinitrd".to_string(),
                "-F".into(),
                "-k".into(),
                kernels.join(":"),
            ]);
            return Ok(Cmd {
                argv,
                ..Cmd::default()
            }
            .why(format!(
                "the initrd, as {} says (mkinitrd -F), for kernel {k}",
                crate::boot::MKINITRD_CONF
            )));
        }
        Err(format!(
            "mkinitrd's command can't be found (no {} or {}), so the restored {output} stays",
            crate::boot::MKINITRD_COMMAND_LINE,
            crate::boot::MKINITRD_CONF
        ))
    }

    /// -current's geninitrd step, as the dump read it
    /// (boot.initramfs.geninitrd): each image geninitrd made
    /// (/boot/initrd-VERSION.img, for a kernel /boot and /lib/modules still
    /// have) made again by what its setup.01.mkinitrd runs for that kernel,
    /// in the chroot: `mkinitrd -F /etc/mkinitrd.conf -k V -o IMAGE` with a
    /// mkinitrd.conf, else `mkinitrd_command_generator.sh`'s command for this
    /// machine's root and storage drivers, with setup.01.mkinitrd's `-L -R
    /// -o IMAGE`, run.  Only that: not geninitrd itself, whose pre- and
    /// post-install scripts (DKMS builds, lilo), orphan removal and
    /// update-grub aren't the restore's.  The links to the images
    /// (initrd-generic.img, initrd.gz) came back with /boot and still point
    /// at them.  After each, /boot/initrd-tree (which mkinitrd builds) is
    /// removed as setup.01.mkinitrd removes it, when `AUTO_REMOVE_INITRD_TREE`
    /// is true (its default) and the source had none.  Ok((image, commands)
    /// for each remade, notes on the images that stay), or Err(why) when
    /// every restored image stays.
    fn geninitrd_steps(&self, t: &str) -> Result<GeninitrdSteps, String> {
        let g = self
            .layout
            .v
            .at(&["boot", "initramfs", "geninitrd"])
            .cloned()
            .unwrap_or(Value::Null);
        let runs = s(&g, "runs").unwrap_or_default();
        let setup = crate::boot::GENINITRD_SETUP;
        match runs.as_str() {
            "mkinitrd" | "mkinitrd_command_generator.sh" => {}
            "override" => {
                return Err(format!(
                    "geninitrd runs GENINITRD_OVERRIDE_SCRIPT={} in place of {setup}, which bko-holt load doesn't run, so the restored initrd images stay",
                    s(&g, "override_script").unwrap_or_default()
                ));
            }
            other => {
                return Err(format!(
                    "geninitrd's GENERATOR={} ({setup} runs {other}) isn't one bko-holt load runs (only mkinitrd), so the restored initrd images stay",
                    s(&g, "generator").unwrap_or_default()
                ));
            }
        }
        // A dump before these were read: setup.01.mkinitrd's default, and
        // no tree on the source (geninitrd's default leaves none).
        let remove_tree = g.get("auto_remove_initrd_tree").and_then(Value::as_bool) != Some(false)
            && g.get("initrd_tree").and_then(Value::as_bool) != Some(true);
        // The command generator takes / from fstab (the source's name, the
        // one it has at boot) and probes that device here in the rescue
        // (blkid for -f, lvdisplay and cryptsetup for -L and -C), where it
        // may be another disk's (the rescue's own): when the rescue names
        // the target's root otherwise, the generator is given it
        // (--rootdev), and its command mkinitrd's -r given back as fstab's,
        // or it fails.
        let fstab_root = self
            .layout
            .arr(&["storage", "fstab"])
            .iter()
            .find(|e| s(e, "file").as_deref() == Some("/"))
            .and_then(|e| s(e, "spec"));
        let probe = fstab_root
            .filter(|r| runs != "mkinitrd" && kernel_dev_path(r))
            .and_then(|r| self.rescue_name(&r).map(|h| (r, h)));
        let plain = |d: &str| {
            d.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"/_-".contains(&b))
        };
        if let Some((r, h)) = probe.as_ref().filter(|(r, h)| !plain(r) || !plain(h)) {
            return Err(format!(
                "fstab's / is {r}, which the rescue names {h}, a name bko-holt doesn't pass to {} and back (letters, digits, /, _ and - only), so the restored initrd images stay",
                crate::boot::MKINITRD_GENERATOR
            ));
        }
        let mut steps = Vec::new();
        let mut notes = Vec::new();
        for img in g
            .get("images")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let (Some(file), Some(v)) = (s(img, "file"), s(img, "version")) else {
                continue;
            };
            if !crate::boot::kernel_version_word(&v) || file != format!("/boot/initrd-{v}.img") {
                notes.push(format!("{file} isn't named as geninitrd names its images (/boot/initrd-VERSION.img), so it stays as restored"));
                continue;
            }
            if s(img, "kernel").is_none() {
                notes.push(format!("{file} is for kernel {v}, which has no /boot/vmlinuz-{v}, so it stays as restored"));
                continue;
            }
            if img.get("modules_installed").and_then(Value::as_bool) != Some(true) {
                notes.push(format!("{file} is for kernel {v}, which has no /lib/modules/{v}, so it stays as restored"));
                continue;
            }
            let cmd = if runs == "mkinitrd" {
                Cmd::new(&["chroot", t, "/sbin/mkinitrd", "-F", crate::boot::MKINITRD_CONF, "-k", &v, "-o", &file])
                    .why(format!("the initrd for kernel {v}, as geninitrd makes it ({setup}: GENERATOR=mkinitrd with {})", crate::boot::MKINITRD_CONF))
            } else {
                let generator = crate::boot::MKINITRD_GENERATOR;
                // `file` is /boot/initrd-V.img with V a kernel_version_word: no
                // quote or $ to escape.
                let (line, probed) = match &probe {
                    None => (
                        format!(
                            "set -o pipefail; {generator} -k {v} -a \"-L -R -o {file}\" | bash"
                        ),
                        String::new(),
                    ),
                    Some((r, h)) => (
                        format!(
                            "set -o pipefail; c=$({generator} -k {v} --rootdev {h} -a \"-L -R -o {file}\") || exit; grep -Eq -- ' -r {h}( |$)' <<<\"$c\" || {{ echo '{generator} printed no mkinitrd -r {h}' >&2; exit 1; }}; sed -E 's# -r {h}( |$)# -r {r}\\1#' <<<\"$c\" | bash"
                        ),
                        format!(
                            "; given --rootdev {h}, the target's / as the rescue names it, so it probes that device and not what {r} is here, and mkinitrd's -r given back as {r}, the name fstab and the restored kernel have"
                        ),
                    ),
                };
                Cmd::new(&["chroot", t, "/bin/bash", "-c", &line]).why(format!(
                    "the initrd for kernel {v}, as geninitrd makes it ({setup}: the mkinitrd command {generator} prints for this machine's root and storage drivers, with -L -R -o {file}, run{probed})"
                ))
            };
            let mut cmds = vec![cmd];
            if remove_tree {
                let tree = crate::boot::INITRD_TREE;
                cmds.push(Cmd::new(&["rm", "-rf", &format!("{t}{tree}")]).why(format!("{tree}, which mkinitrd built, removed as {setup} removes it (AUTO_REMOVE_INITRD_TREE=true; the source had none)")));
            }
            steps.push((file, cmds));
        }
        if steps.is_empty() && notes.is_empty() {
            return Err("geninitrd's dump lists no image, so nothing is made again".into());
        }
        Ok((steps, notes))
    }

    /// Why the source's / is on dm-crypt, or None: a crypt target anywhere
    /// in the stack under it (fstab's / by the device it resolves to, else
    /// the mount's), through LVM, md and other dm layers, which
    /// `mkinitrd_command_generator.sh` would find and give mkinitrd -C for
    /// (Slackware's `README_CRYPT` LVM on LUKS, /dev/cryptvg/root, among
    /// them); or, when neither names a device, fstab's / on /dev/mapper.
    fn slackware_root_crypt(&self) -> Option<String> {
        let fstab = self
            .layout
            .arr(&["storage", "fstab"])
            .iter()
            .find(|e| s(e, "file").as_deref() == Some("/"));
        let spec = fstab.and_then(|e| s(e, "spec")).unwrap_or_default();
        let dev = fstab.and_then(|e| s(e, "resolves_to")).or_else(|| {
            self.layout
                .arr(&["storage", "mounts"])
                .iter()
                .find(|m| s(m, "target").as_deref() == Some("/"))
                .and_then(|m| s(m, "device"))
        });
        let Some(dev) = dev else {
            return spec
                .starts_with("/dev/mapper/")
                .then(|| format!("fstab's / is {spec}, on /dev/mapper"));
        };
        let stack: Vec<&Value> = self
            .layout
            .arr(&["storage", "dm_devices"])
            .iter()
            .chain(self.layout.arr(&["storage", "md_arrays"]))
            .collect();
        let (mut todo, mut seen) = (vec![dev.clone()], Vec::new());
        while let Some(n) = todo.pop() {
            if seen.contains(&n) {
                continue;
            }
            seen.push(n.clone());
            let Some(d) = stack
                .iter()
                .find(|d| s(d, "name").as_deref() == Some(n.as_str()))
            else {
                continue;
            };
            if d.at(&["dm", "target"]).and_then(Value::as_str) == Some("crypt") {
                let name = d
                    .at(&["dm", "dm_name"])
                    .and_then(Value::as_str)
                    .unwrap_or(&n);
                return Some(format!("fstab's / ({spec}) is on dm-crypt {name}"));
            }
            todo.extend(
                d.get("slaves")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|x| x.as_str().map(str::to_string)),
            );
        }
        None
    }

    /// Whether 15.0's mkinitrd image, restored as the source had it, can
    /// stay: Ok(why) when nothing it was made from changes on the target,
    /// Err(what does) when it is made again.  The initrd holds the root it
    /// mounts and the resume device (-r, -h) by the names given, the root's
    /// type (-f), the modules of -m for the kernels of -k, and the LVM and
    /// RAID tools and mdadm.conf (-L, -R).  The names must be the ones the
    /// target's devices have at boot (`boot_name_holds`; a UUID=, LABEL= or
    /// LVM name load keeps); the type changes only with --reformat; the
    /// replay gives -m as it was, so the modules hold when -k is the
    /// kernels the dump found with modules (and the image was there); load
    /// makes the arrays and volume groups again with the source's UUIDs and
    /// names, and LUKS is refused.  Made again, mkinitrd would put the
    /// rescue's /dev nodes in its tree and rewrite the system's
    /// ld.so.cache, and its image could be no closer to the source's.
    fn mkinitrd_kept(&self) -> Result<String, String> {
        let m = |k: &str| {
            self.layout
                .str_at(&["boot", "initramfs", "mkinitrd", k])
                .map(str::to_string)
        };
        let output = m("output").unwrap_or_else(|| crate::boot::MKINITRD_OUTPUT.into());
        // Only / is the initrd's (its init mounts nothing else): another
        // mount --reformat makes again leaves it as it was.
        if self.opts.reformats.iter().any(|(m, _)| m == "/") {
            return Err(match self.root_reformat() {
                Some((from, to)) => format!(
                    "--reformat makes / {to}, and the initrd mounts it as {from} (its -f) with {from}'s module"
                ),
                None => "--reformat makes / again, of another type than the initrd mounts".into(),
            });
        }
        let Some(cmd) = m("command_line") else {
            return Err(format!(
                "the dump has no {} to say what it was made with",
                crate::boot::MKINITRD_COMMAND_LINE
            ));
        };
        let there = format!("{output} exists");
        if !self
            .layout
            .arr(&["boot", "initramfs", "evidence"])
            .iter()
            .any(|e| e.as_str() == Some(there.as_str()))
        {
            return Err(format!(
                "the dump doesn't say {output} was there on the source"
            ));
        }
        let words: Vec<&str> = cmd.split_whitespace().collect();
        let word = |f: &str| {
            words
                .iter()
                .position(|w| *w == f)
                .and_then(|i| words.get(i + 1))
                .copied()
        };
        let mut was: Vec<&str> = word("-k")
            .unwrap_or_default()
            .split(':')
            .filter(|k| !k.is_empty())
            .collect();
        let mut now: Vec<String> = self
            .layout
            .arr(&["boot", "initramfs", "mkinitrd", "kernels"])
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        was.sort_unstable();
        now.sort_unstable();
        if was.is_empty() || was != now {
            return Err(format!(
                "its command's -k ({}) isn't the kernels the dump found with modules ({})",
                word("-k").unwrap_or("none"),
                now.join(":")
            ));
        }
        if m("luksdev").is_some() {
            return Err("it unlocks LUKS (-C)".into());
        }
        let Some(root) = m("rootdev") else {
            return Err("the dump doesn't say which root it mounts (-r)".into());
        };
        for (f, p) in [("-r", Some(root.clone())), ("-h", m("resumedev"))] {
            if let Some(p) = p.filter(|p| kernel_dev_path(p) && !self.boot_name_holds(p)) {
                return Err(format!("its {f} {p} won't be that device's name at boot"));
            }
        }
        Ok(format!(
            "mkinitrd's {output} came back as the source made it ({cmd}), and nothing it was made from changes: the root it mounts, {root}, has that name at boot, its filesystem keeps its type, the kernel{} {} kept {} modules, and LVM, RAID and filesystem UUIDs and names are kept; it isn't made again (mkinitrd would put the rescue's /dev nodes in it and rewrite the system's ld.so.cache)",
            if now.len() == 1 { "" } else { "s" },
            now.join(", "),
            if now.len() == 1 { "its" } else { "their" }
        ))
    }

    /// The commands around a Slackware mkinitrd run (INNER: 15.0's replay,
    /// or geninitrd's steps), which leave the restored system as it was
    /// but for the images: mkinitrd ends with a bare `ldconfig`, which
    /// rewrites /etc/ld.so.cache and /var/cache/ldconfig/aux-cache (and
    /// their directories' times) for libraries the restore left as they
    /// were, so they are kept before and put back after.  A stage run again
    /// after a stop in between has mkinitrd's in the tree, so the copy that
    /// is there stays: it is whole, for it is made under another name, and
    /// gets that name again before it is removed (load/kept.rs).  What isn't
    /// in it the source hadn't got, or /var or /boot wasn't mounted then:
    /// `WHICH_DIR` of /var/cache and /boot, kept with it, tells.  Where that
    /// is another directory now, what is there is kept too, before mkinitrd
    /// runs, and nothing is removed that wasn't.  With TREE (the
    /// image mkinitrd packs from /boot/initrd-tree), the tree's /dev, which
    /// mkinitrd fills from the rescue's /proc/partitions (its own disks, by
    /// the rescue's numbers), is put back as the source's tree had it, and
    /// the image packed again as mkinitrd packs it (`build_initrd_image`);
    /// not when the source had no tree, or with -P (a microcode image in
    /// front).
    fn mkinitrd_wrap(&self, t: &str, inner: Vec<Cmd>, tree: Option<&str>) -> Vec<Cmd> {
        let d = format!("{RUN_DIR}/slackware-initrd");
        let q = |p: &str| shell_quote(&format!("{t}{p}"));
        let (cache, aux, etc, ldc) = (
            q("/etc/ld.so.cache"),
            q("/var/cache/ldconfig/aux-cache"),
            q("/etc"),
            q("/var/cache/ldconfig"),
        );
        let (var, boot) = (q("/var/cache"), q("/boot"));
        // Added to a copy that is there, each whole under its name.
        let add = |has: &str, make: &str, name: &str| {
            format!("{{ [ -e {d}/{name} ] || [ ! {has} ] || {{ {make} {d}.new && mv {d}.new {d}/{name}; }}; }}")
        };
        let other = |dir: &str, id: &str, adds: &str| {
            format!("[ \"$(w {dir})\" = \"$(cat {d}/{id})\" ] || {{ {adds} && w {dir} > {d}.new && mv {d}.new {d}/{id}; }} || exit; ")
        };
        let mut again = other(
            &var,
            "var.id",
            &format!(
                "{} && {}",
                add(&format!("-e {aux}"), &format!("cp -a {aux}"), "aux-cache"),
                add(&format!("-d {ldc}"), &format!("touch -r {ldc}"), "ldconfig.time")
            ),
        );
        let tdev = q(&format!("{}/dev", crate::boot::INITRD_TREE));
        let mut keep = format!(
            "rm -rf {d}.new && mkdir -p {d}.new && w {var} > {d}.new/var.id && {{ [ ! -e {cache} ] || cp -a {cache} {d}.new/ld.so.cache; }} && {{ [ ! -e {aux} ] || cp -a {aux} {d}.new/aux-cache; }} && touch -r {etc} {d}.new/etc.time && {{ [ ! -d {ldc} ] || touch -r {ldc} {d}.new/ldconfig.time; }}"
        );
        let mut what = "the restored /etc/ld.so.cache and /var/cache/ldconfig/aux-cache, and their directories' times, kept: mkinitrd's ldconfig rewrites them".to_string();
        if tree.is_some() {
            keep += &format!(" && w {boot} > {d}.new/boot.id && {{ [ ! -d {tdev} ] || cp -a {tdev} {d}.new/dev; }}");
            again += &other(&boot, "boot.id", &add(&format!("-d {tdev}"), &format!("cp -a {tdev}"), "dev"));
            what += &format!(
                ", and its tree's /dev ({}/dev), which mkinitrd fills from the rescue's disks",
                crate::boot::INITRD_TREE
            );
        }
        keep = format!("{WHICH_DIR}if [ -d {d} ]; then rm -rf {d}.new; {again}exit 0; fi; {keep} && mv {d}.new {d}");
        what += " (unless a boot stage that didn't end kept them)";
        let mut out = vec![Cmd::new(&["sh", "-c", &keep]).why(what)];
        out.extend(inner);
        if let Some(image) = tree {
            let tree = crate::boot::INITRD_TREE;
            let pack = format!(
                "cd {tree} && rm -f {} && find . | cpio -o -H newc | gzip -9c > {}",
                shell_quote(image),
                shell_quote(image)
            );
            out.push(Cmd::new(&["sh", "-c", &format!("[ ! -d {d}/dev ] || {{ rm -rf {tdev} && cp -a {d}/dev {tdev} && chroot {} /bin/sh -c {}; }}", shell_quote(t), shell_quote(&pack))]).why(format!(
                "{tree}/dev as the source's tree had it (the source's devices by the source's numbers, not the rescue's), and {image} packed from the tree again, as mkinitrd packs it"
            )));
        }
        out.push(
            Cmd::new(&[
                "sh",
                "-c",
                &format!(
                    "{WHICH_DIR}[ ! -d {d} ] || {{ if [ \"$(w {var})\" = \"$(cat {d}/var.id)\" ]; then v=1; else v=; fi; {{ if [ -e {d}/ld.so.cache ]; then cp -a {d}/ld.so.cache {cache}; else rm -f {cache}; fi; }} && {{ if [ -e {d}/aux-cache ]; then cp -a {d}/aux-cache {aux}; elif [ -n \"$v\" ]; then rm -f {aux}; fi; }} && touch -r {d}/etc.time {etc} && {{ if [ -e {d}/ldconfig.time ]; then touch -r {d}/ldconfig.time {ldc}; elif [ -n \"$v\" ]; then rm -rf {ldc}; fi; }} && mv {d} {d}.new && rm -rf {d}.new; }}"
                ),
            ])
            .why("the restored /etc/ld.so.cache and /var/cache/ldconfig/aux-cache put back as they were, with their directories' times"),
        );
        out
    }

    /// The initrd images the Slackware initrd step makes again (mkinitrd's
    /// output, or geninitrd's images), for ELILO's copies on the ESP.
    fn slackware_remade(&self, t: &str) -> Vec<String> {
        match self.layout.str_at(&["boot", "initramfs", "generator"]) {
            Some("mkinitrd") if self.mkinitrd_cmd(t).is_ok() && self.mkinitrd_kept().is_err() => {
                vec![
                    self.layout
                        .str_at(&["boot", "initramfs", "mkinitrd", "output"])
                        .unwrap_or(crate::boot::MKINITRD_OUTPUT)
                        .to_string(),
                ]
            }
            Some("geninitrd") => self
                .geninitrd_steps(t)
                .map(|(st, _)| st.into_iter().map(|(f, _)| f).collect())
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    /// Slackware's initrd step (docs/design/slackware.md): mkinitrd's image
    /// remade (`mkinitrd_cmd`), -current's geninitrd images remade
    /// (`geninitrd_steps`), or nothing when there is none (the huge kernel);
    /// any other generator is refused.
    fn slackware_initramfs(&mut self, t: &str) -> Vec<Cmd> {
        let generator = self
            .layout
            .str_at(&["boot", "initramfs", "generator"])
            .unwrap_or("unknown")
            .to_string();
        let root_crypt = self.slackware_root_crypt();
        let root_new = self
            .opts
            .reformats
            .iter()
            .find(|(m, _)| m == "/")
            .map(|(_, t)| t.clone());
        match generator.as_str() {
            "none" => self.notes.push("Slackware: no initrd (no loader configuration names one, and there is no /boot/initrd.gz): nothing is made, and the kernel boots without one, as on the source".into()),
            // LUKS (mkinitrd -C, or a root on /dev/mapper) is out of
            // scope (docs/design/slackware.md): refused, not replayed.
            "mkinitrd" if self.layout.str_at(&["boot", "initramfs", "mkinitrd", "luksdev"]).is_some() || self.layout.str_at(&["boot", "initramfs", "mkinitrd", "rootdev"]).is_some_and(|r| r.starts_with("/dev/mapper/")) || root_crypt.is_some() => {
                let m = |k: &str| self.layout.str_at(&["boot", "initramfs", "mkinitrd", k]).map(str::to_string);
                let why = match (m("luksdev"), m("rootdev")) {
                    (Some(l), r) => format!("-C {l}, root {}", r.unwrap_or_default()),
                    (None, Some(r)) if r.starts_with("/dev/mapper/") => format!("root {r}"),
                    _ => root_crypt.clone().unwrap_or_default(),
                };
                self.problems.push(format!("Slackware: mkinitrd's initrd unlocks LUKS ({why}); bko-holt load doesn't support Slackware on LUKS in this release"));
            }
            // --reformat of /: the restored initrd mounts the old type, so
            // it must be made again for the new one, or load stops here
            // (reformat.rs refuses what it knows can't be: this is for
            // what it didn't see).
            "mkinitrd" if root_new.is_some() && (self.mkinitrd_cmd(t).is_err() || self.root_reformat().is_none()) => {
                let why = self.mkinitrd_cmd(t).err().unwrap_or_else(|| "the reformatted root's old and new types aren't in the layout".into());
                self.problems.push(format!("Slackware: --reformat makes / {}, but mkinitrd's initrd, which mounts it as the source's type, can't be made again: {why}", root_new.unwrap_or_default()));
            }
            "mkinitrd" => match (self.mkinitrd_cmd(t), self.mkinitrd_kept()) {
                (Ok(_), Ok(why)) => self.notes.push(format!("Slackware: {why}")),
                (Ok(c), Err(change)) => {
                    let c = Cmd { why: c.why.map(|w| format!("{w}; made again because {change}")), ..c };
                    let output = self.layout.str_at(&["boot", "initramfs", "mkinitrd", "output"]).unwrap_or(crate::boot::MKINITRD_OUTPUT).to_string();
                    let words = self.layout.str_at(&["boot", "initramfs", "mkinitrd", "command_line"]).unwrap_or_default().to_string();
                    let microcode = words.split_whitespace().any(|w| w == "-P");
                    let tree = (!words.is_empty() && !microcode).then_some(output.as_str());
                    return self.mkinitrd_wrap(t, vec![c], tree);
                }
                (Err(why), _) => self.notes.push(format!("Slackware: {why}")),
            },
            // LUKS again: mkinitrd.conf's LUKSDEV, or a root that the
            // command generator would find on dm-crypt.
            "geninitrd" if self.layout.str_at(&["boot", "initramfs", "geninitrd", "luksdev"]).is_some() || root_crypt.is_some() => {
                let luks = self.layout.str_at(&["boot", "initramfs", "geninitrd", "luksdev"]).map(|l| format!("{} has LUKSDEV={l}", crate::boot::MKINITRD_CONF)).or(root_crypt).unwrap_or_default();
                self.problems.push(format!("Slackware: geninitrd's initrd unlocks LUKS ({luks}); bko-holt load doesn't support Slackware on LUKS in this release"));
            }
            "geninitrd" => match self.geninitrd_steps(t) {
                // --reformat of /: an image that stays mounts the old type
                // (one for a kernel /boot no longer has can't be booted).
                Ok((_, notes)) if root_new.is_some() && notes.iter().any(|n| !n.contains(", which has no /boot/vmlinuz-")) => {
                    let stay: Vec<&str> = notes.iter().map(String::as_str).filter(|n| !n.contains(", which has no /boot/vmlinuz-")).collect();
                    self.problems.push(format!("Slackware: --reformat makes / {}, but geninitrd's restored images that stay mount it as the source's type: {}", root_new.unwrap_or_default(), stay.join("; ")));
                }
                Err(why) if root_new.is_some() => self.problems.push(format!("Slackware: --reformat makes / {}, but geninitrd's images, which mount it as the source's type, can't be made again: {why}", root_new.unwrap_or_default())),
                Ok((steps, notes)) => {
                    self.notes.extend(notes.into_iter().map(|n| format!("Slackware: {n}")));
                    let cmds: Vec<Cmd> = steps.into_iter().flat_map(|(_, c)| c).collect();
                    return if cmds.is_empty() { cmds } else { self.mkinitrd_wrap(t, cmds, None) };
                }
                Err(why) => self.notes.push(format!("Slackware: {why}")),
            },
            other => self.problems.push(format!("Slackware: initramfs generator {other} isn't one bko-holt load can run (only mkinitrd, geninitrd, or none)")),
        }
        Vec::new()
    }

    /// Decision 5, option (d): Slackware's kernel finds / by the root= its
    /// loader gives it (no initrd to resolve a UUID), and fstab names its
    /// filesystems by device name.  Every /dev/NAME in lilo.conf (boot=,
    /// disk=, root=, root= in append=, other=, table=, raid-extra-boot=),
    /// in each elilo.conf, in mkinitrd's
    /// -r and in fstab (those on the layout's disks) is restored as it is,
    /// so it must be the name its target has when the restored machine
    /// boots, not in the rescue: the same driver class (vd, sd, nvme,
    /// mmcblk; a partition by its disk) and the same place among that
    /// class's disks, of the plan's target disks only (`boot_name_of`: the
    /// rescue's own disk, never a target, is gone by then; an mmcblk, xvd
    /// or hd disk keeps its name here).  A note when
    /// every name holds; a problem saying why when the class or the order
    /// changes, since load doesn't rewrite them.  A device that isn't on a
    /// disk (an md array) must have its name here.
    fn slackware_device_names(&mut self) {
        let mut refs: Vec<(String, String)> = Vec::new();
        let mut push = |what: String, p: &str| {
            if kernel_dev_path(p) && !refs.iter().any(|(w, q)| q == p && *w == what) {
                refs.push((what, p.to_string()));
            }
        };
        let mut confs: Vec<(String, Value)> = Vec::new();
        if let Some(l) = self.layout.v.at(&["boot", "lilo"]).filter(|v| !v.is_null()) {
            confs.push((
                s(l, "conf").unwrap_or_else(|| crate::boot::LILO_CONF.into()),
                l.clone(),
            ));
        }
        for c in self.layout.arr(&["boot", "elilo", "configs"]) {
            confs.push((s(c, "conf").unwrap_or_default(), c.clone()));
        }
        for (conf, c) in &confs {
            let mut words = |v: &Value| {
                // An other= section's device, the boot sector lilo
                // chain-loads.
                if let Some(p) = s(v, "path").filter(|_| s(v, "kind").as_deref() == Some("other")) {
                    push(format!("{conf}'s other="), &p);
                }
                for k in ["boot", "root"] {
                    if let Some(p) = s(v, k) {
                        push(format!("{conf}'s {k}="), &p);
                    }
                }
                for k in ["append", "addappend"] {
                    for w in s(v, k).unwrap_or_default().split_whitespace() {
                        if let Some(p) = w.strip_prefix("root=") {
                            push(format!("{conf}'s root= in {k}="), p);
                        }
                    }
                }
            };
            words(c);
            for img in c
                .get("images")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                words(img);
            }
            let sections = c
                .get("images")
                .and_then(Value::as_array)
                .into_iter()
                .flatten();
            for o in c
                .get("options")
                .and_then(Value::as_array)
                .into_iter()
                .chain(sections.filter_map(|i| i.get("options").and_then(Value::as_array)))
                .flatten()
                .filter_map(Value::as_str)
            {
                if let Some(p) = o.strip_prefix("disk=") {
                    push(format!("{conf}'s disk="), p);
                }
                if let Some(p) = o.strip_prefix("table=") {
                    push(format!("{conf}'s table="), p);
                }
                for p in o
                    .strip_prefix("raid-extra-boot=")
                    .into_iter()
                    .flat_map(|l| l.split(','))
                {
                    push(format!("{conf}'s raid-extra-boot="), p.trim());
                }
            }
        }
        // The root the initrd mounts (mkinitrd's -r) and the swap it
        // resumes from (-h): made again with them.
        if let Some(p) = self
            .layout
            .str_at(&["boot", "initramfs", "mkinitrd", "rootdev"])
        {
            push("mkinitrd's -r (the initrd's root)".into(), p);
        }
        if let Some(p) = self
            .layout
            .str_at(&["boot", "initramfs", "mkinitrd", "resumedev"])
        {
            push("mkinitrd's -h (the initrd's resume device)".into(), p);
        }
        // -current's mkinitrd.conf, when geninitrd runs mkinitrd -F with it.
        if let Some(p) = self
            .layout
            .str_at(&["boot", "initramfs", "geninitrd", "rootdev"])
        {
            push(
                format!(
                    "{}'s ROOTDEV (the initrd's root)",
                    crate::boot::MKINITRD_CONF
                ),
                p,
            );
        }
        if let Some(p) = self
            .layout
            .str_at(&["boot", "initramfs", "geninitrd", "resumedev"])
        {
            push(
                format!(
                    "{}'s RESUMEDEV (the initrd's resume device)",
                    crate::boot::MKINITRD_CONF
                ),
                p,
            );
        }
        // A noauto line on a device that isn't one of the source's disks
        // or partitions (Slackware's stock /dev/fd0 /mnt/floppy, a CD
        // drive) isn't mounted at boot and isn't restored: the line is kept
        // as it is, and the mount stage notes it.  A nofail line still
        // mounts at boot, so it is checked like any other.
        for e in self.layout.arr(&["storage", "fstab"]) {
            if let (Some(spec), Some(_)) = (s(e, "spec"), s(e, "resolves_to")) {
                let noauto = s(e, "options")
                    .unwrap_or_default()
                    .split(',')
                    .any(|o| o == "noauto");
                if noauto
                    && self
                        .names
                        .src_of_path(&md_name(&spec))
                        .or_else(|| self.names.src_of_path(&spec))
                        .is_none()
                {
                    continue;
                }
                push(
                    format!("fstab's {}", s(e, "file").unwrap_or_default()),
                    &spec,
                );
            }
        }
        // How the restored system finds / by a name: the huge kernel by
        // root= alone; mkinitrd's initrd (15.0's or geninitrd's) mounts the
        // root it was made with (-r, ROOTDEV) unless root= says another.
        let finds = match self.layout.str_at(&["boot", "initramfs", "generator"]) {
            Some("mkinitrd" | "geninitrd") => {
                "the restored initrd mounts / by the name it was made with (mkinitrd's -r, or the kernel's root=)"
            }
            _ => {
                "the restored kernel finds / by the name root= gives it (it has no initrd to find a UUID)"
            }
        };
        let tail = format!(
            "{finds} and fstab mounts by device names, which bko-holt load restores as the source had them"
        );
        let targets: Vec<&str> = self
            .names
            .mapping
            .pairs
            .iter()
            .map(|(_, t)| t.as_str())
            .collect();
        let mut same: Vec<String> = Vec::new();
        for (what, p) in refs {
            let src = self
                .names
                .src_of_path(&md_name(&p))
                .or_else(|| self.names.src_of_path(&p));
            let Some(here) = src.as_deref().and_then(|x| self.names.dev(x)) else {
                self.problems.push(format!("Slackware: {what} names {p}, which isn't on the layout's disks, so the restored system couldn't find it at boot"));
                continue;
            };
            // The source disk it is on (and its partition's number), and
            // the target disk that disk goes to.
            let on_disk = src.as_deref().and_then(|x| {
                self.layout.disks.iter().find_map(|d| {
                    if d.name == x {
                        Some((d.name.as_str(), None))
                    } else {
                        d.parts
                            .iter()
                            .find(|q| q.name == x)
                            .map(|q| (d.name.as_str(), Some(q.number)))
                    }
                })
            });
            let by_place = on_disk.and_then(|(d, n)| {
                let t = self.names.mapping.target_of(d)?;
                Some((
                    disk_class(d)?,
                    disk_class(t)?,
                    boot_name_of(t, &targets)?,
                    n,
                    d,
                ))
            });
            let Some(((sc, sp, _), (tc, _, _), boot, n, disk)) = by_place else {
                // Not on a disk the kernel names by place: its name here.
                if md_name(&here) == md_name(&p) {
                    if !same.contains(&p) {
                        same.push(p);
                    }
                } else {
                    self.problems.push(format!("Slackware: {what} names {p}, which is {here} here; {tail}: restore onto disks that keep the source's names (a future opt-in to rewrite them, --rename-devices, isn't built)"));
                }
                continue;
            };
            let at_boot = n.map_or_else(|| format!("/dev/{boot}"), |n| part_path(&boot, n));
            if boot == disk {
                if !same.contains(&p) {
                    same.push(p);
                }
                continue;
            }
            let why = if sc != tc {
                format!("on a disk of the {tc} class, where the source's was of the {sc} class")
            } else if fixed_class(tc) {
                format!(
                    "and the kernel names {tc} disks by where they are attached (the controller's number, the slot), not by the order it finds them"
                )
            } else {
                let tp = disk_class(&boot).map_or(0, |(_, p, _)| p);
                format!(
                    "on the {} of the target's {tc} disks (the rescue's own disk and any that isn't a target left out), where the source's was the {}",
                    place_word(tp),
                    place_word(sp)
                )
            };
            self.problems.push(format!(
                "Slackware: {what} names {p}, which is {here} here, {why}, so the restored kernel will call it {at_boot}, not {p}; {tail}: restore onto {sc} disks in the source's order (a future opt-in to rewrite them, --rename-devices, isn't built)"
            ));
        }
        if !same.is_empty() {
            self.notes.push(format!(
                "Slackware: lilo.conf, elilo.conf and fstab name devices by their kernel names ({}), which the target's disks have at boot (the same kind of disk in the same place among the target's, the rescue's own disk left out); they are restored as they are",
                same.join(", ")
            ));
        }
    }

    /// LILO (BIOS): `lilo -t -v` (a check that writes nothing), then
    /// `lilo -v`, which writes the MBR of boot= and /boot/map.  Only boot=
    /// a whole disk: LILO in a partition's boot sector is refused by name.
    /// When an image's root= is a /dev/ name lilo would write as a device
    /// number, or a device lilo opens (boot=, disk=, root=, other=, ...) is
    /// one the rescue names otherwise (`lilo_root_copy`), both run with -C on
    /// a copy of lilo.conf
    /// that gives lilo root= as the source's number and the rescue's names,
    /// and the kernel root= by name too unless the source booted that image
    /// with lilo's stock line (`lilo_stock_image`), removed after; the
    /// user's lilo.conf stays as restored.
    fn lilo_cmds(&mut self, t: &str) -> Vec<Cmd> {
        let Some(lilo) = self
            .layout
            .v
            .at(&["boot", "lilo"])
            .filter(|v| !v.is_null())
            .cloned()
        else {
            self.problems.push(format!(
                "LILO: the dump has no {} (boot.lilo), so lilo has nothing to install from",
                crate::boot::LILO_CONF
            ));
            return Vec::new();
        };
        let conf = s(&lilo, "conf").unwrap_or_else(|| crate::boot::LILO_CONF.into());
        // The copy is written, and removed, at {t}{conf}.bko-holt from
        // outside the chroot, while the host's /dev, /proc, /sys and /run
        // are bound onto the target's: CONF must be the one file the dump
        // ever keeps, /etc/lilo.conf (ext-audit 001).
        if conf != crate::boot::LILO_CONF {
            self.problems.push(format!(
                "LILO: the dump's boot.lilo.conf {conf:?} isn't {}, the only one bko-holt dump keeps, so bko-holt won't write a copy of it in the restored system",
                crate::boot::LILO_CONF
            ));
            return Vec::new();
        }
        match s(&lilo, "boot") {
            None => self.problems.push(format!("LILO: {conf} has no boot=, so lilo would write to the root partition's boot sector; bko-holt load supports LILO in a disk's MBR only (boot=/dev/DISK)")),
            Some(b) => match self.names.src_of_path(&b) {
                Some(n) if self.layout.disks.iter().any(|d| d.name == n) => {}
                Some(n) => self.problems.push(format!(
                    "LILO: {conf} has boot={b}, partition {n}: LILO in a partition's boot sector (with another loader in the MBR) isn't supported in this release, only boot= a whole disk"
                )),
                None => self.problems.push(format!("LILO: {conf} has boot={b}, which isn't one of the layout's disks")),
            },
        }
        // lilo resolves boot= and disk= on this machine: a link
        // (/dev/disk/by-id/...) could name the source's disk, still
        // attached, and lilo would write its MBR.  Only kernel names, which
        // slackware_device_names checks against the target.
        let mut named: Vec<String> = s(&lilo, "boot")
            .into_iter()
            .map(|b| format!("boot={b}"))
            .collect();
        named.extend(
            lilo.get("options")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|o| o.starts_with("disk="))
                .map(str::to_string),
        );
        for n in named {
            let p = n.split_once('=').map_or("", |(_, p)| p);
            if !kernel_dev_path(p) {
                self.problems.push(format!("LILO: {conf} has {n}, not a kernel device name: lilo would resolve it on this machine, where it may name another disk than the target (the source's, still attached); bko-holt load supports only names like /dev/vda there"));
            }
        }
        // lilo opens boot=, disk=, root= and other= here, not at boot.
        let rescue = |p: &str| self.rescue_name(p);
        let number = |p: &str| self.lilo_root_number(p);
        let stock = self.lilo_stock_image();
        // lilo keeps the boot sector it overwrites in /boot/boot.NNNN, NNNN
        // boot='s device number here (the rescue's vdb, FE10), a file the
        // source doesn't have; the source's own backup came back with
        // /boot.  -S sets force-backup=, which lilo takes before any
        // backup= or force-backup= in the config (lilo.c, raid.c), and
        // make_backup writes nothing to /dev/null (a 1:3 character device).
        let nb = "-S /dev/null: no backup of the boot sector it overwrites, which lilo would name /boot/boot.NNNN after boot='s device number in the rescue, a file the source never had (its own came back with /boot)";
        match lilo_root_copy(&lilo, &rescue, &number, stock) {
            Err(p) => {
                self.problems.push(format!("LILO: {p}"));
                Vec::new()
            }
            Ok(None) => vec![
                Cmd::new(&["chroot", t, "lilo", "-S", "/dev/null", "-t", "-v"]).why(format!("LILO: {conf} checked against the restored kernels; nothing is written (-t)")),
                Cmd::new(&["chroot", t, "lilo", "-S", "/dev/null", "-v"]).why(format!("LILO: the MBR and /boot/map (the restored kernels' sectors), as lilo writes them; {nb}")),
            ],
            Ok(Some(c)) => {
                let copy = format!("{conf}{LILO_COPY_SUFFIX}");
                let mut why = Vec::new();
                if !c.added.is_empty() {
                    why.push(format!(
                        "with root= by name at the end of append= ({}): lilo writes root=/dev/... as the major:minor the rescue kernel gives it, and virtio_blk's major is dynamic, so the restored kernel would look for another device",
                        c.added.join(", ")
                    ));
                }
                if !c.renamed.is_empty() {
                    why.push(format!(
                        "with the target's disks by the names the rescue gives them ({}): lilo opens those devices here, where the source's names may be other disks (the rescue's own), and the restored kernel still finds / by the source's",
                        c.renamed.join(", ")
                    ));
                }
                if !c.numbered.is_empty() {
                    why.push(format!(
                        "with root= as the device number the source's map has ({}): lilo writes a root=/dev/... into the map as the number the rescue kernel gives that device, here the target's, and a number as it is",
                        c.numbered.join(", ")
                    ));
                }
                if !c.unnamed.is_empty() {
                    why.push(format!(
                        "with no root= by name added to append= ({}): the source booted it with lilo's line from {conf} as it is, root= only as that number, which the restored kernel gives the same device, so the map gives it the source's line",
                        c.unnamed.join(", ")
                    ));
                }
                vec![
                    // 0600: lilo.conf can hold password=.
                    Cmd::write_file(&format!("{t}{copy}"), c.text).private().why(format!("LILO: {conf} copied {}; {conf} stays as restored", why.join(", and "))),
                    Cmd::new(&["chroot", t, "lilo", "-C", &copy, "-S", "/dev/null", "-t", "-v"]).why(format!("LILO: {copy} checked against the restored kernels; nothing is written (-t)")),
                    Cmd::new(&["chroot", t, "lilo", "-C", &copy, "-S", "/dev/null", "-v"]).why(format!("LILO: the MBR and /boot/map (the restored kernels' sectors), as lilo writes them from {copy}; {nb}")),
                    Cmd::new(&["rm", "-f", &format!("{t}{copy}")]).why(format!("LILO: {copy} removed; the map is written")),
                ]
            }
        }
    }

    /// ELILO (UEFI): nothing installed.  After the mkinitrd step, the new
    /// image is copied over each ESP initrd that was a copy of it on the
    /// source (EFI/Slackware's, and EFI/BOOT's), beside a kernel that is a
    /// /boot kernel's copy; an ESP kernel that is no /boot kernel's copy
    /// gets a note.  --removable copies the ESP's ELILO directory to
    /// EFI/BOOT, elilo.efi as BOOTX64.EFI, unless the fallback is there.
    fn elilo_cmds(&mut self, t: &str) -> Vec<Cmd> {
        let confs = self.layout.arr(&["boot", "elilo", "configs"]).to_vec();
        if confs.is_empty() {
            self.problems.push("ELILO: the dump found no elilo.conf on an ESP (boot.elilo), so there is nothing to boot".into());
            return Vec::new();
        }
        self.notes.push("ELILO: elilo.efi, elilo.conf, the kernel and the initrd came back with the ESP; nothing to install".into());
        // The images the initrd step remade, if it did.
        let remade = self.slackware_remade(t);
        let mut out = Vec::new();
        for c in &confs {
            let mnt = s(c, "mounted_at")
                .filter(|m| safe_target_subpath(m))
                .unwrap_or_else(|| "/boot/efi".into());
            let conf = s(c, "conf").unwrap_or_default();
            for img in c
                .get("images")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let file = s(img, "file").unwrap_or_default();
                let kernel = s(img, "same_as");
                if kernel.is_none() {
                    self.notes.push(format!(
                        "ELILO: {conf}'s image {file} is a copy of no /boot kernel (the source was upgraded and eliloconfig not run): the restored machine boots the same old kernel the source did, with the ESP's initrd as restored"
                    ));
                    continue;
                }
                let Some(ifile) = s(img, "initrd_file") else {
                    continue;
                };
                if remade.is_empty() {
                    continue;
                }
                let Some(new) = s(img, "initrd_same_as").filter(|i| remade.contains(i)) else {
                    self.notes.push(format!("ELILO: {ifile} on the ESP wasn't a copy of {} on the source; it stays as restored", remade.join(" or ")));
                    continue;
                };
                let (src, dst) = (
                    format!("{t}{new}"),
                    format!("{t}{}/{ifile}", mnt.trim_end_matches('/')),
                );
                out.push(Cmd::new(&["cp", &src, &dst]).why(format!(
                    "ELILO: the remade {new} over the ESP's {ifile}, as eliloconfig copies it"
                )));
                out.push(Cmd::new(&["touch", "-r", &src, &dst]));
            }
        }
        if self.opts.removable {
            let main = confs.iter().find(|c| {
                s(c, "dir").is_some_and(|d| !d.eq_ignore_ascii_case("EFI/BOOT"))
                    && s(c, "loader").is_some()
            });
            match main {
                Some(c) => {
                    let mnt = s(c, "mounted_at")
                        .filter(|m| safe_target_subpath(m))
                        .unwrap_or_else(|| "/boot/efi".into());
                    let esp = format!("{t}{}", mnt.trim_end_matches('/'));
                    let dir = s(c, "dir").unwrap_or_default();
                    let loader = s(c, "loader").unwrap_or_default();
                    let name = loader.rsplit('/').next().unwrap_or("elilo.efi").to_string();
                    let (from, to) = (
                        shell_quote(&format!("{esp}/{dir}")),
                        shell_quote(&format!("{esp}/EFI/BOOT")),
                    );
                    let fb = self.boot_names().fallback_file;
                    out.push(
                        Cmd::new(&["sh", "-c", &format!("[ -e {to}/{fb} ] || {{ mkdir -p {to} && cp -r {from}/. {to}/ && mv {to}/{} {to}/{fb}; }}", shell_quote(&name))])
                            .why(format!("--removable: {dir} at the fallback path too, {name} as {fb} (ELILO reads the elilo.conf beside itself)")),
                    );
                }
                None => self.notes.push(
                    "--removable: ELILO is at the fallback path (EFI/BOOT) only already".into(),
                ),
            }
        }
        out
    }

    /// ELILO's boot entry, as eliloconfig makes it (label Slackware, the
    /// loader EFI/Slackware/elilo.efi), when `efi_entries` made none for an
    /// elilo.efi: the test guests' NVRAM is blank, and they boot the
    /// fallback path.  Last, so that it comes first in `BootOrder`.
    fn elilo_entry(&mut self) -> Vec<Cmd> {
        let order: Vec<String> = self
            .layout
            .v
            .at(&["boot", "efi", "boot_order"])
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|x| x.as_str().map(str::to_string))
            .collect();
        let on_layout = |part: &str| {
            self.layout
                .disks
                .iter()
                .any(|d| d.parts.iter().any(|p| p.name == part))
        };
        let made = self
            .layout
            .arr(&["boot", "efi", "entries"])
            .iter()
            .any(|e| {
                s(e, "number").is_some_and(|n| order.contains(&n))
                    && s(e, "file").is_some_and(|f| {
                        f.replace('/', "\\")
                            .to_ascii_lowercase()
                            .ends_with("\\elilo.efi")
                    })
                    && e.at(&["partition", "device"])
                        .and_then(Value::as_str)
                        .is_some_and(on_layout)
            });
        if made {
            return Vec::new();
        }
        let confs = self.layout.arr(&["boot", "elilo", "configs"]).to_vec();
        let Some(c) = confs.iter().find(|c| {
            s(c, "dir").is_some_and(|d| !d.eq_ignore_ascii_case("EFI/BOOT"))
                && s(c, "loader").is_some()
        }) else {
            self.notes.push("ELILO: only at the fallback path (EFI/BOOT), so no boot entry is made: the firmware boots it as removable media".into());
            return Vec::new();
        };
        let part = s(c, "device").unwrap_or_default();
        let Some((disk, num)) = self.layout.disks.iter().find_map(|d| {
            d.parts
                .iter()
                .find(|p| p.name == part)
                .map(|p| (d.name.clone(), p.number))
        }) else {
            self.notes.push(format!(
                "ELILO: its ESP {part} isn't on the layout's disks; no boot entry made"
            ));
            return Vec::new();
        };
        let Some(tgt) = self.names.mapping.target_of(&disk) else {
            return Vec::new();
        };
        let loader = format!(
            "\\{}",
            s(c, "loader").unwrap_or_default().replace('/', "\\")
        );
        vec![
            efi_dedupe(&format!("/dev/{tgt}"), num, &loader),
            Cmd::new(&[
                "efibootmgr",
                "--quiet",
                "--create",
                "--disk",
                &format!("/dev/{tgt}"),
                "--part",
                &num.to_string(),
                "--label",
                "Slackware",
                "--loader",
                &loader,
            ])
            .why("ELILO: the boot entry eliloconfig makes (the source's NVRAM had none for it)"),
        ]
    }
}

#[cfg(test)]
pub(crate) mod tests;
