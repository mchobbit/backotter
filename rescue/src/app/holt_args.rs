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
    /// (`disk_not_in_backup`) the user agreed to leave out: no target,
    /// nothing erased or written for them, on every plan and run after the
    /// yes (bko-holt needs it on each stage).
    pub leave_out_disk: Vec<String>,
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
/// `--accept-luks-defaults`, `--leave-out-disk` and `--only open` are left
/// out: they are passed only for bko-holt's own `lv_unread`, `luks_unread`
/// and `disk_not_in_backup` problems (`--accept-empty`'s others too) and
/// status's `resume.stages`, which a bko-holt without them never writes.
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

    fn every(load: &Load) -> Vec<HoltCmd<'_>> {
        let p = Path::new("/run/bko-rescue/s-1-0/x");
        vec![
            HoltCmd::Version,
            HoltCmd::Stick,
            HoltCmd::StickCopy {
                install_id: "0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90",
                out: p,
            },
            HoltCmd::LuksHeaders {
                layout: p,
                dir: p,
                repo: "sftp://nas.local/backotter/lovelace",
                repo_file: None,
                password_file: p,
                ssh_key: Some(p),
                snapshot: Some("1a2b3c4d"),
            },
            HoltCmd::SnapshotLayout {
                out: p,
                repo: "sftp://nas.local/backotter/lovelace",
                repo_file: None,
                password_file: p,
                ssh_key: Some(p),
                snapshot: "1a2b3c4d",
                install_id: Some("0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90"),
            },
            HoltCmd::RecoveryWords { out: p },
            HoltCmd::ReportBug {
                out: p,
                no_redact: false,
                strip: Some(p),
                attach: &[],
            },
            HoltCmd::ReportBug {
                out: p,
                no_redact: true,
                strip: None,
                attach: &[],
            },
            HoltCmd::Load(load),
        ]
    }

    fn loads() -> Vec<Load> {
        let mut v = Vec::new();
        // Every stage a run is made with: Start again's close and
        // partition too.
        for stage in [
            Stage::Plan,
            Stage::Status,
            Stage::Through("close".into()),
            Stage::Only("boot".into()),
            Stage::Only("partition".into()),
            Stage::Only("close".into()),
        ] {
            let mut l = Load::new(Path::new("/run/bko-rescue/layout.json"), stage);
            l.repo = Some("sftp://nas.local/backotter/lovelace".into());
            l.password_file = Some("/run/bko-rescue/s-1-0/password".into());
            l.ssh_key = Some("/run/bko-rescue/s-1-0/ssh-key".into());
            l.key_files
                .push(("cryptroot".into(), "/run/bko-rescue/s-1-0/k0".into()));
            l.map.push(("sda".into(), "nvme0n1".into()));
            l.erase.push("nvme0n1".into());
            l.only_disk.push("nvme0n1".into());
            l.snapshot = Some("1a2b3c4d".into());
            l.luks_header_dir = Some("/run/bko-rescue/s-1-0/h".into());
            l.expect_plan = Some("ab".repeat(32));
            l.fit.push(("sda".into(), Fit::Pct(5)));
            l.fit.push(("sdb".into(), Fit::Fill));
            l.reformat.push(("/srv".into(), "xfs".into()));
            l.accept_empty.push("pve/vm-101-disk-0".into());
            l.accept_luks_defaults.push("sda3".into());
            l.removable = true;
            // Every screen asks for --commit: the dry run still never
            // passes it.
            l.commit = true;
            v.push(l);
        }
        v
    }

    #[test]
    fn a_dry_run_never_adds_commit() {
        for l in loads() {
            for c in every(&l) {
                let a = argv(&c, true);
                assert!(
                    !a.iter().any(|x| x.to_string_lossy().contains("--commit")),
                    "{a:?}"
                );
            }
            // It may add --erase (J6).
            assert!(argv(&HoltCmd::Load(&l), true).contains(&os("--erase")));
        }
        assert_eq!(env(true), vec![(NO_COMMIT.to_string(), "1".to_string())]);
    }

    #[test]
    fn restores_run_is_reviews_with_its_stage_commit_and_hash() {
        let mut review = Load::new(Path::new("/run/bko-rescue/s-1-0/layout.json"), Stage::Plan);
        review
            .map
            .push(("sda".into(), "/dev/disk/by-id/nvme-X".into()));
        review.erase.push("/dev/disk/by-id/nvme-X".into());
        review.only_disk.push("/dev/disk/by-id/nvme-X".into());
        review.fit.push(("sda".into(), Fit::Pct(39)));
        let words = |l: &Load, dry: bool| {
            argv(&HoltCmd::Load(l), dry)
                .iter()
                .map(|x| x.to_string_lossy().to_string())
                .collect::<Vec<_>>()
        };
        let r = words(&review, false);
        assert_eq!(&r[3..5], &["--through".to_string(), "plan".to_string()]);
        let run = review.run_of(Stage::Through("close".into()), &"cd".repeat(32));
        let w = words(&run, false);
        // The same list, its stage swapped, the hash and --commit added.
        let mut want = r.clone();
        want[4] = "close".into();
        let at = want.iter().position(|x| x == "--fit").unwrap();
        want.splice(at..at, ["--expect-plan".to_string(), "cd".repeat(32)]);
        want.push("--commit".into());
        assert_eq!(w, want);
        // A dry run: the same, without --commit.
        let d = words(&run, true);
        assert_eq!(d, want[..want.len() - 1].to_vec());
    }

    #[test]
    fn a_restore_passes_commit_only_when_asked() {
        let mut l = loads().remove(2);
        let a = argv(&HoltCmd::Load(&l), false);
        assert_eq!(a.last(), Some(&os("--commit")));
        assert_eq!(a.iter().filter(|x| *x == "--commit").count(), 1);
        l.commit = false;
        assert!(!argv(&HoltCmd::Load(&l), false).contains(&os("--commit")));
        assert!(env(false).is_empty());
        let words: Vec<String> = argv(&HoltCmd::Load(&l), false)
            .iter()
            .map(|x| x.to_string_lossy().to_string())
            .collect();
        assert_eq!(
            words.join(" "),
            format!(
                "load /run/bko-rescue/layout.json --json --through close --repo sftp://nas.local/backotter/lovelace \
                 --password-file /run/bko-rescue/s-1-0/password --ssh-key /run/bko-rescue/s-1-0/ssh-key --key-file cryptroot=/run/bko-rescue/s-1-0/k0 \
                 --map sda=nvme0n1 --erase nvme0n1 --only-disk nvme0n1 --snapshot 1a2b3c4d --luks-header-dir /run/bko-rescue/s-1-0/h \
                 --expect-plan {} --fit sda=5 --fit sdb=fill --reformat /srv=xfs --accept-empty pve/vm-101-disk-0 --accept-luks-defaults sda3 --removable --no-nvram",
                "ab".repeat(32)
            )
        );
    }

    /// Each flag an older bko-holt refuses is named by the feature that
    /// says a bko-holt takes it, and only when passed (open question 50).
    #[test]
    fn needs_names_each_later_flag() {
        let all = loads();
        // Every stage's full load: --ssh-key, --only-disk, --fit, and
        // --wipe-secret only where it is passed (committing, not dry).
        let mut l = all[2].clone();
        l.wipe_secrets.push("/run/bko-rescue/s-1-0/password".into());
        assert_eq!(
            needs(&HoltCmd::Load(&l), false),
            ["ssh_key", "only_disk", "fit_per_disk", "wipe_secret"]
        );
        assert_eq!(
            needs(&HoltCmd::Load(&l), true),
            ["ssh_key", "only_disk", "fit_per_disk"],
            "a dry run passes no --wipe-secret"
        );
        for dry in [false, true] {
            let words = argv(&HoltCmd::Load(&l), dry)
                .iter()
                .map(|x| x.to_string_lossy().to_string())
                .collect::<Vec<_>>();
            assert_eq!(
                words.contains(&"--wipe-secret".to_string()),
                needs(&HoltCmd::Load(&l), dry).contains(&"wipe_secret")
            );
        }
        l.fit.push(("sdc".into(), Fit::FillLv));
        assert!(needs(&HoltCmd::Load(&l), true).contains(&"fit_fill_lv"));
        // Disks' plans: none of them.
        let mut d = Load::new(Path::new("/r/layout.json"), Stage::Plan);
        d.repo = Some("/srv/r".into());
        d.map.push(("sda".into(), "nvme0n1".into()));
        assert!(needs(&HoltCmd::Load(&d), false).is_empty());
        let p = Path::new("/r/o");
        for (key, want) in [(Some(p), vec!["ssh_key"]), (None, vec![])] {
            assert_eq!(
                needs(
                    &HoltCmd::LuksHeaders {
                        layout: p,
                        dir: p,
                        repo: "sftp://nas/bko",
                        repo_file: None,
                        password_file: p,
                        ssh_key: key,
                        snapshot: None
                    },
                    false
                ),
                want
            );
            assert_eq!(
                needs(
                    &HoltCmd::SnapshotLayout {
                        out: p,
                        repo: "sftp://nas/bko",
                        repo_file: None,
                        password_file: p,
                        ssh_key: key,
                        snapshot: "1a2b3c4d",
                        install_id: None
                    },
                    false
                ),
                want
            );
        }
        assert!(
            needs(&HoltCmd::Version, false).is_empty() && needs(&HoltCmd::Stick, false).is_empty()
        );
    }

    /// The old disks the user agreed to leave out (`disk_not_in_backup`,
    /// audit 2026-12-14 A6): `--leave-out-disk` for each, on the plan and
    /// on every run made from it (bko-holt needs it on each stage).
    #[test]
    fn a_disk_left_out_is_named_on_every_load() {
        let mut review = Load::new(Path::new("/run/bko-rescue/s-1-0/layout.json"), Stage::Plan);
        review
            .map
            .push(("vda".into(), "/dev/disk/by-id/nvme-X".into()));
        review.leave_out_disk = vec!["vdb".into(), "mmcblk0".into()];
        let words = |l: &Load| {
            argv(&HoltCmd::Load(l), false)
                .iter()
                .map(|x| x.to_string_lossy().to_string())
                .collect::<Vec<_>>()
                .join(" ")
        };
        assert_eq!(
            words(&review),
            "load /run/bko-rescue/s-1-0/layout.json --json --through plan --map vda=/dev/disk/by-id/nvme-X --leave-out-disk vdb --leave-out-disk mmcblk0"
        );
        for stage in [
            Stage::Through("close".into()),
            Stage::Only("partition".into()),
            Stage::Status,
        ] {
            let run = review.run_of(stage, &"cd".repeat(32));
            assert!(
                words(&run).contains(" --leave-out-disk vdb --leave-out-disk mmcblk0"),
                "{}",
                words(&run)
            );
        }
        // None agreed: never passed.
        review.leave_out_disk.clear();
        assert!(!words(&review).contains("--leave-out-disk"));
    }

    #[test]
    fn the_other_commands() {
        let p = Path::new("/r/o");
        let s = |c: HoltCmd| {
            argv(&c, false)
                .iter()
                .map(|x| x.to_string_lossy().to_string())
                .collect::<Vec<_>>()
                .join(" ")
        };
        assert_eq!(s(HoltCmd::Version), "--version --json");
        assert_eq!(s(HoltCmd::Stick), "stick --json");
        assert_eq!(
            s(HoltCmd::StickCopy {
                install_id: "0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90",
                out: p
            }),
            "stick --copy 0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90 /r/o --json"
        );
        assert_eq!(
            s(HoltCmd::RecoveryWords { out: p }),
            "recovery-words /r/o --json"
        );
        let (l, h, pw) = (
            Path::new("/r/layout.json"),
            Path::new("/r/h"),
            Path::new("/r/password"),
        );
        assert_eq!(
            s(HoltCmd::LuksHeaders {
                layout: l,
                dir: h,
                repo: "sftp://nas/bko",
                repo_file: None,
                password_file: pw,
                ssh_key: Some(Path::new("/r/ssh-key")),
                snapshot: Some("1a2b3c4d")
            }),
            "luks-headers /r/layout.json /r/h --repo sftp://nas/bko --password-file /r/password --ssh-key /r/ssh-key --snapshot 1a2b3c4d --json"
        );
        // A login's address: its file, in --repo's place.
        let url = "rest:https://m@nas/bko";
        let f = Some(Path::new("/r/repo-url"));
        let lh = || HoltCmd::LuksHeaders {
            layout: l,
            dir: h,
            repo: url,
            repo_file: f,
            password_file: pw,
            ssh_key: None,
            snapshot: None,
        };
        let sl = || HoltCmd::SnapshotLayout {
            out: l,
            repo: url,
            repo_file: f,
            password_file: pw,
            ssh_key: None,
            snapshot: "1a2b3c4d",
            install_id: None,
        };
        assert_eq!(
            s(lh()),
            "luks-headers /r/layout.json /r/h --repo-file /r/repo-url --password-file /r/password --json"
        );
        assert_eq!(
            s(sl()),
            "snapshot-layout /r/layout.json --repo-file /r/repo-url --password-file /r/password --snapshot 1a2b3c4d --json"
        );
        let mut ld = Load::new(l, Stage::Plan);
        ld.repo = Some(url.into());
        ld.repo_file = f.map(Path::to_path_buf);
        assert_eq!(
            s(HoltCmd::Load(&ld)),
            "load /r/layout.json --json --through plan --repo-file /r/repo-url"
        );
        for c in [lh(), sl(), HoltCmd::Load(&ld)] {
            assert_eq!(needs(&c, false), ["repo_file"]);
        }
        assert_eq!(
            s(HoltCmd::LuksHeaders {
                layout: l,
                dir: h,
                repo: "/srv/r",
                repo_file: None,
                password_file: pw,
                ssh_key: None,
                snapshot: None
            }),
            "luks-headers /r/layout.json /r/h --repo /srv/r --password-file /r/password --json"
        );
        assert_eq!(
            s(HoltCmd::SnapshotLayout {
                out: l,
                repo: "sftp://nas/bko",
                repo_file: None,
                password_file: pw,
                ssh_key: Some(Path::new("/r/ssh-key")),
                snapshot: "1a2b3c4d",
                install_id: Some("0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90")
            }),
            "snapshot-layout /r/layout.json --repo sftp://nas/bko --password-file /r/password --ssh-key /r/ssh-key --snapshot 1a2b3c4d --install-id 0b7e3c52-8d1f-4a6e-9c3b-2f5d7a1e4b90 --json"
        );
        assert_eq!(
            s(HoltCmd::SnapshotLayout {
                out: l,
                repo: "/srv/r",
                repo_file: None,
                password_file: pw,
                ssh_key: None,
                snapshot: "1a2b3c4d",
                install_id: None
            }),
            "snapshot-layout /r/layout.json --repo /srv/r --password-file /r/password --snapshot 1a2b3c4d --json"
        );
        assert_eq!(
            s(HoltCmd::ReportBug {
                out: p,
                no_redact: false,
                strip: Some(Path::new("/r/s")),
                attach: &[]
            }),
            "report-bug --output /r/o --strip-file /r/s"
        );
        assert_eq!(
            s(HoltCmd::ReportBug {
                out: p,
                no_redact: true,
                strip: Some(Path::new("/r/s")),
                attach: &[]
            }),
            "report-bug --output /r/o --no-redact",
            "--strip-file means nothing there"
        );
    }
}
