//! Every bko-holt command line bko-rescue runs is built here, and only
//! here.  That makes it lock 1 of the dry run (rescue-tui.md, "Dry run", as
//! J6 amended it): in dry-run mode this can't add `--commit`, whatever the
//! caller asks.  It may add `--erase` (J6: without `--commit` nothing is
//! written, and J19 makes a used disk need it even in a dry run).  Lock 2
//! is bko-holt's own: `env` gives `BKO_HOLT_NO_COMMIT=1` in dry-run mode,
//! and bko-holt then refuses `--commit` itself (exit 2).
//!
//! RT11 runs `--version --json`, `stick --json`, `recovery-words OUT --json`
//! and `report-bug`.  RT12 runs (the open questions are holt-json.md's):
//!
//! - `stick --copy INSTALL_ID OUT --json`: the layout (open question 8).
//! - `luks-headers LAYOUT DIR --repo URL --password-file FILE --snapshot ID
//!   --json`: the LUKS2 headers a dump kept, from the backup (open
//!   question 12).
//! - `snapshot-layout OUT --repo URL --password-file FILE --snapshot ID
//!   [--install-id ID] --json`: the layout the chosen snapshot's own
//!   system.json carries (open question 15).
//! - `load`: the plans and status of Disks, Passphrases, Resume and Review,
//!   and Restore's run, built from Review's (rescue-screens.md, "The full
//!   argument list": the plan reviewed is the run made, with `--through
//!   close --commit --expect-plan` in its stage's place).
//!
//! From Review's plan on, every load names each disk confirmed there with
//! `--only-disk` (approved 2026-12-09 by the user), so bko-holt leaves every
//! other disk attached alone and refuses a plan that would touch one
//! (`bystander_touched`).
//!
//! Every run that reaches an sftp repository (luks-headers, snapshot-layout,
//! a load with `--repo`) passes the session's copy of the key given on Log
//! in as `--ssh-key FILE` (open question 49): bko-holt gives it to
//! rustic-bko as opendal's key, as repo.rs does for bko-rescue's own runs.
//!
//! `needs` names the api features a command line needs (open question 50):
//! `App::holt_cmd` never runs one the bko-holt here lacks.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The variable bko-holt refuses `--commit` under (holt-json.md, "The
/// dry run, end to end").
pub const NO_COMMIT: &str = "BKO_HOLT_NO_COMMIT";

/// What bko-holt's small environment adds: lock 2 in a dry run.
pub fn env(dry_run: bool) -> Vec<(String, String)> {
    if dry_run {
        vec![(NO_COMMIT.to_string(), "1".to_string())]
    } else {
        Vec::new()
    }
}

/// Which part of load to run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stage {
    /// The plan: `--through plan`.
    Plan,
    /// `--only status`.
    Status,
    /// `--through STAGE`: every stage up to this one.
    Through(String),
    /// `--only STAGE`: this one alone.
    Only(String),
}

/// How one old disk is fitted to the disk chosen for it.  Per disk, so no
/// other disk's partitions change (holt-json.md's J16).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// `--fit SRC=PCT`: a shrink or grow the user agreed to on Disks.
    Pct(u64),
    /// `--fit SRC=fill`: grown to fill a much bigger disk.
    Fill,
    /// `--fit SRC=fill-lv`: that, and the LV of `/` in the LVM it holds
    /// with it (holt-json.md's open question 37).
    FillLv,
}

/// The value after `SRC=`.
impl std::fmt::Display for Fit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fit::Pct(percent) => write!(f, "{percent}"),
            Fit::Fill => f.write_str("fill"),
            Fit::FillLv => f.write_str("fill-lv"),
        }
    }
}

/// A load run's arguments.
#[derive(Clone, Debug)]
pub struct Load {
    pub layout: PathBuf,
    pub stage: Stage,
    pub repo: Option<String>,
    /// `--repo-file FILE`, in `--repo`'s place: the session's file with the
    /// rest-server's address and its login's password (restlogin.rs).
    /// Passed only when `repo` is set too.
    pub repo_file: Option<PathBuf>,
    pub password_file: Option<PathBuf>,
    /// `--ssh-key FILE`: the session's copy of the key that logs in to an
    /// sftp repository's server (`App::ssh_key`).
    pub ssh_key: Option<PathBuf>,
    /// `--key-file NAME=FILE`.
    pub key_files: Vec<(String, PathBuf)>,
    /// `--wipe-secret FILE`, a committing run's only: the session's secret
    /// files (`sys::secret_files`), which bko-holt's boot stage zeroes and
    /// removes with its own keys, before anything runs from the restored
    /// system (holt-json.md's open question 25).
    pub wipe_secrets: Vec<PathBuf>,
    /// `--map SRC=DISK`: the disk chosen for each old one.
    pub map: Vec<(String, String)>,
    pub erase: Vec<String>,
    /// `--only-disk DISK`: from Review's plan on, each disk confirmed
    /// there (its `--map` target), so every other disk attached is a
    /// bystander bko-holt never writes (holt-json.md, `bystander_touched`).
    pub only_disk: Vec<String>,
    pub snapshot: Option<String>,
    /// `--luks-header-dir DIR`: the LUKS2 headers the dump kept, fetched
    /// from the backup into the session's directory (layout.rs).
    pub luks_header_dir: Option<PathBuf>,
    /// `--expect-plan SHA256`: the reviewed plan's hash (`run_of`).
    pub expect_plan: Option<String>,
    /// `--fit SRC=FIT`: each old disk's shrink or grow agreed on Disks.
    pub fit: Vec<(String, Fit)>,
    /// `--reformat MOUNT=TYPE`, from Advanced.
    pub reformat: Vec<(String, String)>,
    /// `--accept-empty VG/LV`: the LVs whose content the dump couldn't
    /// read that the user agreed may come back empty (Review's problem).
    pub accept_empty: Vec<String>,
    /// `--accept-luks-defaults DEV`: the LUKS2 volumes whose header
    /// metadata the backup couldn't read (`luks_unread`) that the user
    /// agreed may be made with cryptsetup's defaults.
    pub accept_luks_defaults: Vec<String>,
    /// `--leave-out-disk SRC`: the old disks that hold none of the backup
    /// (`disk_not_in_backup`), or something no backup has (`only_copy`), and that
    /// the user agreed to leave out: no target,
    /// nothing erased or written for them, on every plan and run after the
    /// yes (bko-holt needs it on each stage).
    pub leave_out_disk: Vec<String>,
    /// `--leave-out-vg NAME|UUID`: the volume groups that LVM can't make or
    /// activate again and that the user agreed to leave out: on every plan and
    /// run after the yes, as above.
    pub leave_out_vg: Vec<String>,
    /// `--removable --no-nvram` (Failure's "install without an entry").
    pub removable: bool,
    /// What the caller asks for: in a dry run it is never passed.
    pub commit: bool,
}

impl Load {
    /// Only the layout and the stage: every other argument is left out.
    pub fn new(layout: &Path, stage: Stage) -> Load {
        // autorewritten
        Load {
            layout: layout.to_path_buf(),
            stage,
            repo: None,
            repo_file: None,
            password_file: None,
            ssh_key: None,
            key_files: Vec::new(),
            wipe_secrets: Vec::new(),
            map: Vec::new(),
            erase: Vec::new(),
            only_disk: Vec::new(),
            snapshot: None,
            luks_header_dir: None,
            expect_plan: None,
            fit: Vec::new(),
            reformat: Vec::new(),
            accept_empty: Vec::new(),
            accept_luks_defaults: Vec::new(),
            leave_out_disk: Vec::new(),
            leave_out_vg: Vec::new(),
            removable: false,
            commit: false,
        }
    }

    /// The run Review's plan stands for: the same arguments, its stage
    /// `--through close` (or STAGE alone, for a resume), `--commit`, and
    /// the reviewed plan's hash, so bko-holt refuses it if anything moved
    /// since (J20).  In a dry run `argv` still never passes `--commit`.
    pub fn run_of(&self, stage: Stage, plan_sha256: &str) -> Load {
        Load {
            stage,
            expect_plan: Some(plan_sha256.to_string()),
            commit: true,
            ..self.clone()
        }
    }
}

/// A bko-holt command, with what its command line is made of.
pub enum HoltCmd<'a> {
    /// Its version and the api features it lists.
    Version,
    /// The machines the stick knows, and their repositories.
    Stick,
    /// The machine's layout, from its system.json on the stick, to `out`.
    StickCopy {
        install_id: &'a str,
        out: &'a Path,
    },
    /// The LUKS2 headers the layout kept, from the backup's snapshot, to
    /// the new directory `dir`.
    LuksHeaders {
        layout: &'a Path,
        dir: &'a Path,
        repo: &'a str,
        repo_file: Option<&'a Path>,
        password_file: &'a Path,
        ssh_key: Option<&'a Path>,
        snapshot: Option<&'a str>,
    },
    /// The layout the snapshot's own system.json carries, to `out`, of
    /// the machine `install_id` when one was chosen on the stick.
    SnapshotLayout {
        out: &'a Path,
        repo: &'a str,
        repo_file: Option<&'a Path>,
        password_file: &'a Path,
        ssh_key: Option<&'a Path>,
        snapshot: &'a str,
        install_id: Option<&'a str>,
    },
    /// The words go on standard input; the password to `out`.
    RecoveryWords {
        out: &'a Path,
    },
    /// The bug report, to `out`.  `strip` is a file of words to take out of
    /// it, which `no_redact` leaves no use for.
    ReportBug {
        out: &'a Path,
        no_redact: bool,
        strip: Option<&'a Path>,
        attach: &'a [PathBuf],
    },
    Load(&'a Load),
}

fn os(s: &str) -> OsString {
    OsString::from(s)
}

/// `--repo REPO`, or `--repo-file FILE` when the address holds a login.
fn repo_args(repo: &str, file: Option<&Path>) -> [OsString; 2] {
    match file {
        Some(f) => [os("--repo-file"), f.as_os_str().to_owned()],
        None => [os("--repo"), os(repo)],
    }
}

/// The arguments after bko-holt's path.
pub fn argv(cmd: &HoltCmd, dry_run: bool) -> Vec<OsString> {
    // autoreviewed: original kept
    match cmd {
        HoltCmd::Version => vec![os("--version"), os("--json")],
        HoltCmd::Stick => vec![os("stick"), os("--json")],
        HoltCmd::StickCopy { install_id, out } => vec![
            os("stick"),
            os("--copy"),
            os(install_id),
            out.as_os_str().to_owned(),
            os("--json"),
        ],
        HoltCmd::LuksHeaders {
            layout,
            dir,
            repo,
            repo_file,
            password_file,
            ssh_key,
            snapshot,
        } => {
            let mut v = vec![
                os("luks-headers"),
                layout.as_os_str().to_owned(),
                dir.as_os_str().to_owned(),
            ];
            v.extend(repo_args(repo, *repo_file));
            v.extend([os("--password-file"), password_file.as_os_str().to_owned()]);
            if let Some(k) = ssh_key {
                v.extend([os("--ssh-key"), k.as_os_str().to_owned()]);
            }
            if let Some(s) = snapshot {
                v.extend([os("--snapshot"), os(s)]);
            }
            v.push(os("--json"));
            v
        }
        HoltCmd::SnapshotLayout {
            out,
            repo,
            repo_file,
            password_file,
            ssh_key,
            snapshot,
            install_id,
        } => {
            let mut v = vec![os("snapshot-layout"), out.as_os_str().to_owned()];
            v.extend(repo_args(repo, *repo_file));
            v.extend([os("--password-file"), password_file.as_os_str().to_owned()]);
            if let Some(k) = ssh_key {
                v.extend([os("--ssh-key"), k.as_os_str().to_owned()]);
            }
            v.extend([os("--snapshot"), os(snapshot)]);
            if let Some(i) = install_id {
                v.extend([os("--install-id"), os(i)]);
            }
            v.push(os("--json"));
            v
        }
        HoltCmd::RecoveryWords { out } => vec![
            os("recovery-words"),
            out.as_os_str().to_owned(),
            os("--json"),
        ],
        HoltCmd::ReportBug {
            out,
            no_redact,
            strip,
            attach,
        } => {
            let mut v = vec![os("report-bug"), os("--output"), out.as_os_str().to_owned()];
            if *no_redact {
                v.push(os("--no-redact"));
            } else if let Some(s) = strip {
                v.push(os("--strip-file"));
                v.push(s.as_os_str().to_owned());
            }
            for a in attach.iter() {
                v.push(os("--attach"));
                v.push(a.as_os_str().to_owned());
            }
            v
        }
        HoltCmd::Load(l) => {
            let mut v = vec![os("load"), l.layout.as_os_str().to_owned(), os("--json")];
            match &l.stage {
                Stage::Plan => v.extend([os("--through"), os("plan")]),
                Stage::Status => v.extend([os("--only"), os("status")]),
                Stage::Through(s) => v.extend([os("--through"), os(s)]),
                Stage::Only(s) => v.extend([os("--only"), os(s)]),
            }
            if let Some(r) = &l.repo {
                v.extend(repo_args(r, l.repo_file.as_deref()));
            }
            if let Some(p) = &l.password_file {
                v.extend([os("--password-file"), p.as_os_str().to_owned()]);
            }
            if let Some(k) = &l.ssh_key {
                v.extend([os("--ssh-key"), k.as_os_str().to_owned()]);
            }
            for (name, p) in &l.key_files {
                let mut kf = OsString::from(format!("{name}="));
                kf.push(p);
                v.extend([os("--key-file"), kf]);
            }
            for (from, to) in &l.map {
                v.extend([os("--map"), os(&format!("{from}={to}"))]);
            }
            for e in &l.erase {
                v.extend([os("--erase"), os(e)]);
            }
            for d in &l.only_disk {
                v.extend([os("--only-disk"), os(d)]);
            }
            if let Some(s) = &l.snapshot {
                v.extend([os("--snapshot"), os(s)]);
            }
            if let Some(d) = &l.luks_header_dir {
                v.extend([os("--luks-header-dir"), d.as_os_str().to_owned()]);
            }
            if let Some(h) = &l.expect_plan {
                v.extend([os("--expect-plan"), os(h)]);
            }
            for (d, f) in &l.fit {
                v.extend([os("--fit"), os(&format!("{d}={f}"))]);
            }
            for (m, t) in &l.reformat {
                v.extend([os("--reformat"), os(&format!("{m}={t}"))]);
            }
            for lv in &l.accept_empty {
                v.extend([os("--accept-empty"), os(lv)]);
            }
            for d in &l.accept_luks_defaults {
                v.extend([os("--accept-luks-defaults"), os(d)]);
            }
            for d in &l.leave_out_disk {
                v.extend([os("--leave-out-disk"), os(d)]);
            }
            for g in &l.leave_out_vg {
                v.extend([os("--leave-out-vg"), os(g)]);
            }
            if l.removable {
                v.extend([os("--removable"), os("--no-nvram")]);
            }
            // Lock 1: never in a dry run, whatever was asked.
            if l.commit && !dry_run {
                for f in &l.wipe_secrets {
                    v.extend([os("--wipe-secret"), f.as_os_str().to_owned()]);
                }
                v.push(os("--commit"));
            }
            v
        }
    }
}

/// The api features (mod.rs's `*_FEATURE` and `*_FEATURES`, by name) the
/// arguments `argv` makes of CMD need, beyond what every bko-holt that
/// passes `api` takes: a bko-holt without one refuses the flag as an
/// unknown argument (holt-json.md's open question 50).  `--accept-empty`,
/// `--accept-luks-defaults`, `--leave-out-disk`, `--leave-out-vg` and
/// `--only open` are left out: they are passed only for bko-holt's own
/// `lv_unread`, `luks_unread` and `disk_not_in_backup` problems
/// (`--accept-empty`'s others too), a problem's `leave_out_vg` and status's
/// `resume.stages`, which a bko-holt without them never writes.
///
/// The user is told of the first one lacking, so their order counts.
pub fn needs(cmd: &HoltCmd, dry_run: bool) -> Vec<&'static str> {
    // autorewritten
    match *cmd {
        // At most one: a login is in a rest-server's address, a key is for
        // an sftp server's.
        HoltCmd::LuksHeaders {
            repo_file, ssh_key, ..
        }
        | HoltCmd::SnapshotLayout {
            repo_file, ssh_key, ..
        } => match (repo_file, ssh_key) {
            (Some(_), _) => vec!["repo_file"],
            (None, Some(_)) => vec!["ssh_key"],
            (None, None) => Vec::new(),
        },
        // Each under the condition `argv` passes its flag on.
        HoltCmd::Load(load) => {
            let mut features = Vec::new();
            if load.ssh_key.is_some() {
                features.push("ssh_key");
            }
            if load.repo.is_some() && load.repo_file.is_some() {
                features.push("repo_file");
            }
            if !load.only_disk.is_empty() {
                features.push("only_disk");
            }
            if !load.fit.is_empty() {
                features.push("fit_per_disk");
            }
            if load.fit.iter().any(|(_, fit)| *fit == Fit::FillLv) {
                features.push("fit_fill_lv");
            }
            if load.commit && !dry_run && !load.wipe_secrets.is_empty() {
                features.push("wipe_secret");
            }
            features
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    const INSTALL_ID: &str = "0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90";
    const SFTP: &str = "sftp://nas.local/backotter/lovelace";
    const REST: &str = "rest:https://m@nas/bko";

    /// CMD's arguments are WANT's words, each its own argument.
    #[track_caller]
    fn check(cmd: &HoltCmd, dry_run: bool, want: &str) {
        let want: Vec<&str> = want.split(' ').collect();
        assert_eq!(argv(cmd, dry_run), want);
    }

    #[track_caller]
    fn check_load(load: &Load, dry_run: bool, want: &str) {
        check(&HoltCmd::Load(load), dry_run, want);
    }

    fn plan() -> Load {
        Load::new(Path::new("/r/layout.json"), Stage::Plan)
    }

    fn plan_with(change: impl Fn(&mut Load)) -> Load {
        let mut load = plan();
        change(&mut load);
        load
    }

    /// A committing run with every argument, each list with two or more.
    /// Its `repo_file` is None: that one goes in `--repo`'s place.
    fn full() -> Load {
        // autorewritten
        Load {
            layout: "/r/layout.json".into(),
            stage: Stage::Through("close".into()),
            repo: Some(SFTP.into()),
            repo_file: None,
            password_file: Some("/r/password".into()),
            ssh_key: Some("/r/ssh-key".into()),
            key_files: vec![
                ("root".into(), "/r/k0".into()),
                ("home".into(), "/r/k1".into()),
            ],
            wipe_secrets: vec!["/r/password".into(), "/r/ssh-key".into()],
            map: vec![
                ("sda".into(), "nvme0n1".into()),
                ("sdb".into(), "nvme1n1".into()),
            ],
            erase: vec!["nvme1n1".into(), "nvme0n1".into()],
            only_disk: vec!["nvme0n1".into(), "nvme1n1".into()],
            snapshot: Some("1a2b3c4d".into()),
            luks_header_dir: Some("/r/h".into()),
            expect_plan: Some("abab".into()),
            fit: vec![
                ("sda".into(), Fit::Pct(5)),
                ("sdb".into(), Fit::Fill),
                ("sdc".into(), Fit::FillLv),
            ],
            reformat: vec![
                ("/srv".into(), "xfs".into()),
                ("/home".into(), "ext4".into()),
            ],
            accept_empty: vec!["pve/vm-101-disk-0".into(), "pve/vm-102-disk-0".into()],
            accept_luks_defaults: vec!["sda3".into(), "sdb3".into()],
            leave_out_disk: vec!["vdb".into(), "mmcblk0".into()],
            leave_out_vg: vec!["vg0".into(), "Hc7n2m-aaaa".into()],
            removable: true,
            commit: true,
        }
    }

    /// `full`'s arguments in a dry run.
    const FULL_DRY: &str = "load /r/layout.json --json --through close \
        --repo sftp://nas.local/backotter/lovelace --password-file /r/password --ssh-key /r/ssh-key \
        --key-file root=/r/k0 --key-file home=/r/k1 --map sda=nvme0n1 --map sdb=nvme1n1 \
        --erase nvme1n1 --erase nvme0n1 --only-disk nvme0n1 --only-disk nvme1n1 \
        --snapshot 1a2b3c4d --luks-header-dir /r/h --expect-plan abab \
        --fit sda=5 --fit sdb=fill --fit sdc=fill-lv --reformat /srv=xfs --reformat /home=ext4 \
        --accept-empty pve/vm-101-disk-0 --accept-empty pve/vm-102-disk-0 \
        --accept-luks-defaults sda3 --accept-luks-defaults sdb3 \
        --leave-out-disk vdb --leave-out-disk mmcblk0 \
        --leave-out-vg vg0 --leave-out-vg Hc7n2m-aaaa --removable --no-nvram";

    /// Every stage a run is made with: Start again's close and partition
    /// too.
    fn stages() -> [(Stage, &'static str); 6] {
        [
            (Stage::Plan, "--through plan"),
            (Stage::Status, "--only status"),
            (Stage::Through("close".into()), "--through close"),
            (Stage::Only("boot".into()), "--only boot"),
            (Stage::Only("partition".into()), "--only partition"),
            (Stage::Only("close".into()), "--only close"),
        ]
    }

    fn luks_headers<'a>(repo_file: Option<&'a Path>, ssh_key: Option<&'a Path>) -> HoltCmd<'a> {
        // autorewritten
        HoltCmd::LuksHeaders {
            layout: Path::new("/r/layout.json"),
            dir: Path::new("/r/h"),
            repo: if repo_file.is_some() { REST } else { SFTP },
            repo_file,
            password_file: Path::new("/r/password"),
            ssh_key,
            snapshot: Some("1a2b3c4d"),
        }
    }

    fn snapshot_layout<'a>(repo_file: Option<&'a Path>, ssh_key: Option<&'a Path>) -> HoltCmd<'a> {
        // autorewritten
        HoltCmd::SnapshotLayout {
            out: Path::new("/r/o"),
            repo: if repo_file.is_some() { REST } else { SFTP },
            repo_file,
            password_file: Path::new("/r/password"),
            ssh_key,
            snapshot: "1a2b3c4d",
            install_id: Some(INSTALL_ID),
        }
    }

    /// The commands that need no api feature.
    fn plain_commands() -> [HoltCmd<'static>; 5] {
        // autorewritten
        let out = Path::new("/r/o");
        [
            HoltCmd::Version,
            HoltCmd::Stick,
            HoltCmd::StickCopy {
                install_id: INSTALL_ID,
                out,
            },
            HoltCmd::RecoveryWords { out },
            HoltCmd::ReportBug {
                out,
                no_redact: false,
                strip: Some(out),
                attach: &[],
            },
        ]
    }

    #[test]
    fn a_dry_run_has_both_locks() {
        // autorewritten
        // Lock 1, though every load here asks for --commit.
        let never_commits = |cmd: &HoltCmd| {
            let args = argv(cmd, true);
            let commits = |arg: &OsString| arg.to_string_lossy().contains("--commit");
            assert!(!args.iter().any(commits), "{args:?}");
        };
        let key = Some(Path::new("/r/ssh-key"));
        plain_commands().iter().for_each(never_commits);
        never_commits(&luks_headers(None, key));
        never_commits(&snapshot_layout(None, key));
        for (stage, words) in stages() {
            let load = Load { stage, ..full() };
            never_commits(&HoltCmd::Load(&load));
            // All else is the same, --erase too (J6).
            check_load(&load, true, &FULL_DRY.replace("--through close", words));
        }
        // Lock 2, by the name bko-holt reads.
        assert_eq!(NO_COMMIT, "BKO_HOLT_NO_COMMIT");
        assert_eq!(env(true), [(NO_COMMIT.to_string(), "1".to_string())]);
        assert!(env(false).is_empty());
    }

    #[test]
    fn commit_and_the_secrets_to_wipe_go_only_when_asked() {
        let mut load = full();
        let commits =
            format!("{FULL_DRY} --wipe-secret /r/password --wipe-secret /r/ssh-key --commit");
        check_load(&load, false, &commits);
        load.commit = false;
        check_load(&load, false, FULL_DRY);
    }

    #[test]
    fn a_new_load_has_only_its_layout_and_stage() {
        // autorewritten
        for (stage, words) in stages() {
            let load = Load::new(Path::new("/r/layout.json"), stage);
            check_load(&load, false, &format!("load /r/layout.json --json {words}"));
        }
        // Nor does it hold what argv leaves out without --commit or a repo.
        let load = Load {
            commit: true,
            repo: Some("/srv/r".into()),
            ..plan()
        };
        check_load(
            &load,
            false,
            "load /r/layout.json --json --through plan --repo /srv/r --commit",
        );
    }

    /// A login's address: its file, in `--repo`'s place, and nothing
    /// without the address.  The password and the key go even then.
    #[test]
    fn a_loads_repository() {
        // autorewritten
        let mut load = Load {
            repo_file: Some("/r/repo-url".into()),
            ..plan()
        };
        check_load(&load, false, "load /r/layout.json --json --through plan");
        load.password_file = Some("/r/password".into());
        load.ssh_key = Some("/r/ssh-key".into());
        check_load(
            &load,
            false,
            "load /r/layout.json --json --through plan --password-file /r/password --ssh-key /r/ssh-key",
        );
        load.repo = Some(REST.into());
        check_load(
            &load,
            false,
            "load /r/layout.json --json --through plan --repo-file /r/repo-url --password-file /r/password --ssh-key /r/ssh-key",
        );
    }

    /// bko-holt judges the values, not this file: an empty one and one
    /// given twice go through.
    #[test]
    fn values_go_through_as_they_are() {
        let load = Load {
            erase: vec!["sda".into(), String::new(), "sda".into()],
            ..plan()
        };
        assert_eq!(
            argv(&HoltCmd::Load(&load), false)[5..],
            ["--erase", "sda", "--erase", "", "--erase", "sda"]
        );
    }

    #[test]
    fn a_path_that_isnt_utf8_keeps_its_bytes() {
        // autorewritten
        let raw = |bytes: &'static [u8]| Path::new(OsStr::from_bytes(bytes));
        let path = raw(b"/r/\xff");
        let load = Load {
            layout: path.into(),
            repo: Some(REST.into()),
            repo_file: Some(path.into()),
            password_file: Some(path.into()),
            ssh_key: Some(path.into()),
            key_files: vec![("root".into(), path.into())],
            wipe_secrets: vec![path.into()],
            luks_header_dir: Some(path.into()),
            commit: true,
            ..plan()
        };
        let times =
            |cmd: &HoltCmd, path: &Path| argv(cmd, false).iter().filter(|arg| *arg == path).count();
        assert_eq!(times(&HoltCmd::Load(&load), path), 6);
        assert_eq!(times(&HoltCmd::Load(&load), raw(b"root=/r/\xff")), 1);
        let headers = HoltCmd::LuksHeaders {
            layout: path,
            dir: path,
            repo: REST,
            repo_file: Some(path),
            password_file: path,
            ssh_key: Some(path),
            snapshot: None,
        };
        assert_eq!(times(&headers, path), 5);
        let layout = HoltCmd::SnapshotLayout {
            out: path,
            repo: REST,
            repo_file: Some(path),
            password_file: path,
            ssh_key: Some(path),
            snapshot: "1a2b3c4d",
            install_id: None,
        };
        assert_eq!(times(&layout, path), 4);
        let copy = HoltCmd::StickCopy {
            install_id: INSTALL_ID,
            out: path,
        };
        assert_eq!(times(&copy, path), 1);
        assert_eq!(times(&HoltCmd::RecoveryWords { out: path }, path), 1);
        let attach = [path.to_path_buf()];
        let report = HoltCmd::ReportBug {
            out: path,
            no_redact: false,
            strip: Some(path),
            attach: &attach,
        };
        assert_eq!(times(&report, path), 3);
    }

    #[test]
    fn a_fits_words() {
        // autorewritten
        for (fit, word) in [
            (Fit::Pct(0), "0"),
            (Fit::Pct(u64::MAX), "18446744073709551615"),
            (Fit::Fill, "fill"),
            (Fit::FillLv, "fill-lv"),
        ] {
            assert_eq!(fit.to_string(), word);
            // Always the bare word, even where a width is asked.
            assert_eq!(format!("{fit:>30.1}"), word);
        }
    }

    /// Review's plan and the run made of it: the same list, its stage
    /// swapped, the hash and `--commit` added.
    #[test]
    fn restores_run_is_reviews_with_its_stage_commit_and_hash() {
        // autorewritten
        let review = Load {
            map: vec![("sda".into(), "/dev/disk/by-id/nvme-X".into())],
            fit: vec![("sda".into(), Fit::Pct(39))],
            ..plan()
        };
        let run = review.run_of(Stage::Through("close".into()), "cdcd");
        let dry = "load /r/layout.json --json --through close --map sda=/dev/disk/by-id/nvme-X --expect-plan cdcd --fit sda=39";
        check_load(&run, true, dry);
        check_load(&run, false, &format!("{dry} --commit"));
        // Review's own stays a plan.
        check_load(
            &review,
            false,
            "load /r/layout.json --json --through plan --map sda=/dev/disk/by-id/nvme-X --fit sda=39",
        );

        // Every other field stays, and a hash already there gives way.
        let before = Load {
            commit: false,
            ..full()
        };
        let after = Load {
            stage: Stage::Only("boot".into()),
            expect_plan: Some("cdcd".into()),
            ..full()
        };
        let run = before.run_of(Stage::Only("boot".into()), "cdcd");
        assert_eq!(format!("{run:?}"), format!("{after:?}"));
    }

    /// The old disks the user agreed to leave out (`disk_not_in_backup`,
    /// audit 2026-12-14 A6): `--leave-out-disk` for each, on the plan and
    /// on every run made from it (bko-holt needs it on each stage).
    #[test]
    fn a_disk_left_out_is_named_on_every_load() {
        // autorewritten
        let review = Load {
            leave_out_disk: vec!["vdb".into(), "mmcblk0".into()],
            ..plan()
        };
        let left_out = "--leave-out-disk vdb --leave-out-disk mmcblk0";
        check_load(
            &review,
            false,
            &format!("load /r/layout.json --json --through plan {left_out}"),
        );
        for (stage, words) in stages() {
            check_load(
                &review.run_of(stage, "cdcd"),
                false,
                &format!(
                    "load /r/layout.json --json {words} --expect-plan cdcd {left_out} --commit"
                ),
            );
        }
    }

    /// The same for a volume group left out (`--leave-out-vg`).
    #[test]
    fn a_volume_group_left_out_is_named_on_every_load() {
        let review = Load {
            leave_out_vg: vec!["vg0".into(), "Hc7n2m-aaaa".into()],
            ..plan()
        };
        let left_out = "--leave-out-vg vg0 --leave-out-vg Hc7n2m-aaaa";
        check_load(
            &review,
            false,
            &format!("load /r/layout.json --json --through plan {left_out}"),
        );
        for (stage, words) in stages() {
            check_load(
                &review.run_of(stage, "cdcd"),
                false,
                &format!(
                    "load /r/layout.json --json {words} --expect-plan cdcd {left_out} --commit"
                ),
            );
        }
    }

    #[test]
    fn the_sticks_commands() {
        // autorewritten
        let out = Path::new("/r/o");
        check(&HoltCmd::Version, false, "--version --json");
        check(&HoltCmd::Stick, false, "stick --json");
        check(
            &HoltCmd::StickCopy {
                install_id: INSTALL_ID,
                out,
            },
            false,
            "stick --copy 0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90 /r/o --json",
        );
        check(
            &HoltCmd::RecoveryWords { out },
            false,
            "recovery-words /r/o --json",
        );
    }

    #[test]
    fn the_backups_commands() {
        // autorewritten
        let file = Some(Path::new("/r/repo-url"));
        let key = Some(Path::new("/r/ssh-key"));
        check(
            &luks_headers(None, key),
            false,
            "luks-headers /r/layout.json /r/h --repo sftp://nas.local/backotter/lovelace --password-file /r/password --ssh-key /r/ssh-key --snapshot 1a2b3c4d --json",
        );
        check(
            &snapshot_layout(None, key),
            false,
            "snapshot-layout /r/o --repo sftp://nas.local/backotter/lovelace --password-file /r/password --ssh-key /r/ssh-key --snapshot 1a2b3c4d --install-id 0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90 --json",
        );
        // A login's address: its file, in --repo's place.
        check(
            &luks_headers(file, None),
            false,
            "luks-headers /r/layout.json /r/h --repo-file /r/repo-url --password-file /r/password --snapshot 1a2b3c4d --json",
        );
        check(
            &snapshot_layout(file, None),
            false,
            "snapshot-layout /r/o --repo-file /r/repo-url --password-file /r/password --snapshot 1a2b3c4d --install-id 0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90 --json",
        );
        // The least each takes.
        let (layout, dir, out) = (
            Path::new("/r/layout.json"),
            Path::new("/r/h"),
            Path::new("/r/o"),
        );
        let password_file = Path::new("/r/password");
        check(
            &HoltCmd::LuksHeaders {
                layout,
                dir,
                repo: "/srv/r",
                repo_file: None,
                password_file,
                ssh_key: None,
                snapshot: None,
            },
            false,
            "luks-headers /r/layout.json /r/h --repo /srv/r --password-file /r/password --json",
        );
        check(
            &HoltCmd::SnapshotLayout {
                out,
                repo: "/srv/r",
                repo_file: None,
                password_file,
                ssh_key: None,
                snapshot: "1a2b3c4d",
                install_id: None,
            },
            false,
            "snapshot-layout /r/o --repo /srv/r --password-file /r/password --snapshot 1a2b3c4d --json",
        );
    }

    #[test]
    fn a_bug_report() {
        // autorewritten
        let attach = ["/r/a".into(), "/r/b".into()];
        let report = |no_redact, strip, attach| HoltCmd::ReportBug {
            out: Path::new("/r/o"),
            no_redact,
            strip,
            attach,
        };
        let strip = Some(Path::new("/r/s"));
        check(&report(false, None, &[]), false, "report-bug --output /r/o");
        check(
            &report(false, strip, &attach),
            false,
            "report-bug --output /r/o --strip-file /r/s --attach /r/a --attach /r/b",
        );
        // --strip-file means nothing with --no-redact.
        check(
            &report(true, strip, &attach),
            false,
            "report-bug --output /r/o --no-redact --attach /r/a --attach /r/b",
        );
        check(
            &report(true, None, &[]),
            false,
            "report-bug --output /r/o --no-redact",
        );
    }

    /// Each flag an older bko-holt refuses is named by the feature that
    /// says a bko-holt takes it, and only when passed (open question 50).
    /// The user is told the first one missing, so the order counts.
    #[test]
    fn a_load_needs_a_feature_for_each_later_flag() {
        // autorewritten
        #[track_caller]
        fn check_needs(load: &Load, want: &[&str]) {
            assert_eq!(needs(&HoltCmd::Load(load), false), want);
        }
        let all = Load {
            repo: Some(REST.into()),
            repo_file: Some("/r/repo-url".into()),
            ..full()
        };
        let but_the_last = [
            "ssh_key",
            "repo_file",
            "only_disk",
            "fit_per_disk",
            "fit_fill_lv",
        ];
        check_needs(&all, &[&but_the_last[..], &["wipe_secret"]].concat());
        assert_eq!(
            needs(&HoltCmd::Load(&all), true),
            but_the_last,
            "a dry run passes no --wipe-secret"
        );
        let uncommitted = Load {
            commit: false,
            ..all
        };
        check_needs(&uncommitted, &but_the_last);

        // Each alone.
        let key = plan_with(|l| l.ssh_key = Some("/r/ssh-key".into()));
        check_needs(&key, &["ssh_key"]);
        let mut file = plan_with(|l| l.repo_file = Some("/r/repo-url".into()));
        check_needs(&file, &[]); // Not passed without the address.
        file.repo = Some(REST.into());
        check_needs(&file, &["repo_file"]);
        let only_disk = plan_with(|l| l.only_disk = vec!["sda".into()]);
        check_needs(&only_disk, &["only_disk"]);
        let mut fit = plan_with(|l| l.fit = vec![("sda".into(), Fit::Fill)]);
        check_needs(&fit, &["fit_per_disk"]);
        // fill-lv is a --fit too, and named once however many there are.
        fit.fit = vec![("sda".into(), Fit::FillLv), ("sdb".into(), Fit::FillLv)];
        check_needs(&fit, &["fit_per_disk", "fit_fill_lv"]);
        let mut wipe = plan_with(|l| l.wipe_secrets = vec!["/r/password".into()]);
        check_needs(&wipe, &[]); // Not passed without --commit.
        wipe.commit = true;
        check_needs(&wipe, &["wipe_secret"]);

        // None for the flags that every bko-holt takes or that `needs`
        // leaves out.
        check_needs(&plan(), &[]);
        let mut early = full();
        early.ssh_key = None;
        early.only_disk.clear();
        early.fit.clear();
        early.wipe_secrets.clear();
        check_needs(&early, &[]);
    }

    #[test]
    fn what_the_other_commands_need() {
        // autorewritten
        let file = Some(Path::new("/r/repo-url"));
        let key = Some(Path::new("/r/ssh-key"));
        for command in [luks_headers, snapshot_layout] {
            assert!(needs(&command(None, None), false).is_empty());
            assert_eq!(needs(&command(None, key), false), ["ssh_key"]);
            assert_eq!(needs(&command(file, None), false), ["repo_file"]);
            // Never both for one repository; if so, the file's alone.
            assert_eq!(needs(&command(file, key), false), ["repo_file"]);
        }
        for command in plain_commands() {
            assert!(needs(&command, false).is_empty());
        }
    }
}
