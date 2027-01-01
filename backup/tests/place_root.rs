//! As root: the real bko-backup in its two install folders (run/place.rs),
//! in a mount namespace of the test's own with a tmpfs over each place it
//! reads or writes, so the machine's own are neither used nor changed.  Dry
//! runs alone, which sweep nothing.  Its rustic-bko is a script that says
//! which one ran and puts another in its place at once: each later call
//! still starts the first.
//! No test harness: the parts share one namespace, one after another.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "a test, though without the harness that says so"
)]

#[cfg(not(target_os = "linux"))]
fn main() {}

#[cfg(target_os = "linux")]
fn main() {
    linux::main();
}

#[cfg(target_os = "linux")]
mod linux {
    use bko_backup::lock;
    use bko_backup::run::bundle::{HOLT, RUSTIC, SUMS};
    use bko_backup::run::place::{BIN, LOCAL, PACKAGE, SBIN};
    use bko_backup::setup::install::{BACKUP, GET};
    use bko_backup::state::STATE_DIR;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::Command;

    const CHILD: &str = "BKO_BACKUP_PLACE_ROOT_CHILD";
    const BUILT: &str = env!("CARGO_BIN_EXE_bko-backup");
    /// It without its debug symbols: a debug build is slow to sum them.
    const SMALL: &str = "/run/small";
    const CALLS: &str = "/var/lib/calls";
    const ANSWERS: &str = "/var/lib/answers.json";

    pub(super) fn main() {
        if std::env::var_os(CHILD).is_some() {
            return child();
        }
        if bko_holt::sys::euid() != 0 {
            println!("place_root: not root, nothing tested");
            return;
        }
        for d in ["/usr/libexec", "/usr/local", "/var/lib", "/run"] {
            if !Path::new(d).is_dir() {
                println!("place_root: no {d} here, nothing tested");
                return;
            }
        }
        let st = Command::new("unshare")
            .args(["--mount", "--propagation", "private"])
            .arg(std::env::current_exe().unwrap())
            .env(CHILD, "1")
            .status()
            .unwrap();
        assert!(st.success(), "{st}");
        println!("place_root: ok");
    }

    fn put(p: &Path, bytes: &[u8], mode: u32) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    /// DIR's SHA256SUMS, of what it holds now.
    fn sums(dir: &Path) {
        let mut t = String::new();
        for n in [BACKUP, HOLT, RUSTIC] {
            let h = bko_holt::bytes::sha256_file(&dir.join(n)).unwrap();
            t = format!("{t}{h}  {n}\n");
        }
        put(&dir.join(SUMS), t.as_bytes(), 0o644);
    }

    /// A bundle in DIR whose rustic-bko is WHO, which another replaces when
    /// it first runs.
    fn bundle(dir: &str, who: &str) -> PathBuf {
        let d = Path::new(dir);
        let _ = std::fs::remove_dir_all(d);
        let says = |w: &str| format!("#!/bin/sh\necho \"{w} $*\" >> {CALLS}\n");
        put(&d.join(BACKUP), &std::fs::read(SMALL).unwrap(), 0o755);
        put(&d.join(HOLT), says("holt").as_bytes(), 0o755);
        put(Path::new("/run/next"), says("NEW").as_bytes(), 0o755);
        let cfg = format!(
            r#"{{"version":2,"id":"{}","chunker_polynomial":"3da3358b4dc173"}}"#,
            "ab".repeat(32)
        );
        let script = format!(
            "{}[ -e /run/next ] && cp /run/next {dir}/.new && rm /run/next && mv {dir}/.new {dir}/{RUSTIC}\n\
             case \" $* \" in *' config '*) echo '{cfg}' ;; *' --help '*) echo ' --add-file' ;; *) echo '[]' ;; esac\n",
            says(who)
        );
        put(&d.join(RUSTIC), script.as_bytes(), 0o755);
        sums(d);
        d.join(BACKUP)
    }

    /// EXE's outcome with ARGS: its exit code, what it said, and who the
    /// rustic-bko calls were.
    fn ran(exe: &Path, args: &[&str]) -> (i32, String, Vec<String>) {
        outcome(exe, Command::new(exe).args(args), args)
    }

    /// The same, EXE the only process of a mount namespace, as in a unit
    /// with `PrivateTmp=yes`: that one ends when bko-backup enters its own.
    fn alone(exe: &Path, args: &[&str]) -> (i32, String, Vec<String>) {
        let mut c = Command::new("unshare");
        c.args(["--mount", "--propagation", "private"]);
        outcome(exe, c.arg(exe).args(args), args)
    }

    fn outcome(exe: &Path, c: &mut Command, args: &[&str]) -> (i32, String, Vec<String>) {
        let _ = std::fs::remove_file(CALLS);
        let o = c.output().unwrap();
        let said = String::from_utf8_lossy(&o.stderr).into_owned();
        println!("== {} {args:?}: {}\n{said}", exe.display(), o.status);
        let calls = std::fs::read_to_string(CALLS).unwrap_or_default();
        let who = |l: &str| l.split(' ').next().unwrap().to_string();
        let calls = calls.lines().map(who).collect();
        (o.status.code().unwrap_or(-1), said, calls)
    }

    const DRY: &[&str] = &["run", "--dry-run"];

    /// EXE's dry run starts WHO alone, more than once.
    fn uses(exe: &Path, who: &str) -> String {
        let (_, said, calls) = ran(exe, DRY);
        assert!(calls.len() > 1, "{calls:?}");
        assert!(calls.iter().all(|c| c == who), "{calls:?}, not {who}");
        said
    }

    /// The settings an earlier setup wrote in STATE, and a setup's answers.
    fn settings(state: &Path) {
        let config = format!(
            r#"{{"format": "bko-backup-config", "schema": 1,
                "target": {{"kind": "rest", "url": "rest:http://127.0.0.1:9/m"}},
                "repository_id": "{}", "disks": ["QM00001"], "asked_all": true}}"#,
            "ab".repeat(32)
        );
        put(&state.join("config.json"), config.as_bytes(), 0o600);
        put(&state.join("password"), b"correct horse battery", 0o600);
        let id = b"0f1e2d3c-4b5a-4987-8a1b-2c3d4e5f6a7b\n";
        put(&state.join("install-id"), id, 0o600);
        std::fs::set_permissions(state, std::fs::Permissions::from_mode(0o700)).unwrap();
        let text = r#"{"format": "bko-backup-answers", "schema": 1,
            "target": {"kind": "rest", "url": "rest:http://127.0.0.1:9/m"},
            "password_file": "/var/lib/pw", "keyboard": {"layout": "us"}, "recovery_key": false,
            "disks": {"record": ["QM00001"]}}"#;
        put(Path::new(ANSWERS), text.as_bytes(), 0o644);
        put(Path::new("/var/lib/pw"), b"correct horse battery\n", 0o600);
    }

    /// `bko-backup install`, the real one: LOCAL's and PACKAGE's programs,
    /// and ELSEWHERE, a tarball's.  It leaves a bundle in both folders.
    fn installs(local: &Path, package: &Path, elsewhere: &Path) {
        let top = elsewhere.parent().unwrap();
        for n in [HOLT, RUSTIC, GET] {
            put(&top.join(n), n.as_bytes(), 0o755);
        }
        sums(top);
        let get = bko_holt::bytes::sha256_hex(GET.as_bytes());
        let t = std::fs::read_to_string(top.join(SUMS)).unwrap();
        put(
            &top.join(SUMS),
            format!("{t}{get}  {GET}\n").as_bytes(),
            0o644,
        );
        // Each refusal, with nothing written.
        let was = std::fs::read(Path::new(LOCAL).join(SUMS)).unwrap();
        for (exe, args, code, why) in [
            (package, &["install"][..], 3, "is the package's"),
            (package, &["install", "--switch"], 3, "is the package's"),
            (elsewhere, &["install"], 3, "installed twice"),
        ] {
            let (got, said, _) = ran(exe, args);
            assert_eq!(got, code);
            assert!(said.contains(why));
        }
        let held = lock::take(Path::new(lock::LOCK_DIR), lock::LOCK_FILE).unwrap();
        assert!(held.is_some());
        let (code, said, _) = ran(elsewhere, &["install", "--switch"]);
        assert_eq!(code, 4);
        assert!(said.contains("another bko-backup run holds"));
        drop(held);
        assert_eq!(std::fs::read(Path::new(LOCAL).join(SUMS)).unwrap(), was);
        let (code, _, _) = ran(elsewhere, &["install", "--switch"]);
        assert_eq!(code, 0);
        let (code, _, _) = ran(local, &["install", "--switch"]);
        assert_eq!(code, 0, "from the installed folder");

        // The first one here, by a shell whose files only it can read: the
        // folders made for it are open to all.
        let aside = "/usr/libexec/aside";
        std::fs::rename(PACKAGE, aside).unwrap();
        for d in [LOCAL, SBIN, BIN] {
            std::fs::remove_dir_all(d).unwrap();
        }
        std::fs::remove_dir(Path::new(LOCAL).parent().unwrap()).unwrap();
        let mut c = Command::new("sh");
        c.args(["-c", "umask 077; exec \"$0\" install"])
            .arg(elsewhere);
        let (code, said, _) = outcome(elsewhere, &mut c, &["install"]);
        assert_eq!(code, 0);
        assert!(said.contains("reading the layout"));
        for d in ["/usr/local/lib", LOCAL, SBIN, BIN] {
            let m = std::fs::symlink_metadata(d).unwrap();
            assert_eq!(m.permissions().mode() & 0o7777, 0o755, "{d}");
        }
        for (dir, n) in [(SBIN, BACKUP), (BIN, GET)] {
            let to = std::fs::read_link(Path::new(dir).join(n)).unwrap();
            assert_eq!(to, Path::new(LOCAL).join(n));
        }
        assert!(!Path::new("/etc/cron.d/bko-backup").exists());
        std::fs::rename(aside, PACKAGE).unwrap();
    }

    fn child() {
        for d in ["/usr/libexec", "/usr/local", "/var/lib", "/run"] {
            let st = Command::new("mount")
                .args(["-t", "tmpfs", "-o", "mode=755", "place-root", d])
                .status()
                .unwrap();
            assert!(st.success(), "a tmpfs on {d}");
        }
        let strip = ["-o", SMALL, BUILT];
        let stripped = Command::new("strip").args(strip).status();
        if !stripped.is_ok_and(|s| s.success()) {
            std::fs::copy(BUILT, SMALL).unwrap();
        }
        let state = Path::new(STATE_DIR);
        settings(state);
        let setup = ["setup", "--answers", ANSWERS];
        let elsewhere = PathBuf::from("/usr/local/unpacked/bko-backup");
        put(&elsewhere, &std::fs::read(SMALL).unwrap(), 0o755);

        // None installed.
        let (code, said, _) = ran(&elsewhere, DRY);
        assert_eq!(code, 1);
        assert!(said.contains("install the bundle"));

        // The tarball's: by its path, by setup's link, and from elsewhere.
        let local = bundle(LOCAL, "LOCAL");
        uses(&local, "LOCAL");
        // (Replaced in part since: refused.)
        let (code, said, calls) = ran(&local, DRY);
        assert_eq!((code, calls.len()), (1, 0));
        assert!(said.contains("isn't the one installed"));
        bundle(LOCAL, "LOCAL");
        let link = Path::new(SBIN).join(BACKUP);
        std::fs::create_dir_all(SBIN).unwrap();
        std::os::unix::fs::symlink(&local, &link).unwrap();
        uses(&link, "LOCAL");
        bundle(LOCAL, "LOCAL");
        // (Nothing to say of the same version; of another, that it is.)
        assert!(!uses(&elsewhere, "LOCAL").contains("another version"));
        let other = elsewhere.with_file_name("other");
        let mut bytes = std::fs::read(SMALL).unwrap();
        bytes.push(0);
        put(&other, &bytes, 0o755);
        bundle(LOCAL, "LOCAL");
        let said = uses(&other, "LOCAL");
        let differs = format!("another version than the BackOtter installed in {LOCAL}");
        assert!(said.contains(&differs));

        // Both: each runs its own; setup takes neither.
        bundle(LOCAL, "LOCAL");
        let package = bundle(PACKAGE, "PACKAGE");
        uses(&package, "PACKAGE");
        bundle(PACKAGE, "PACKAGE");
        uses(&local, "LOCAL");
        for (dir, who) in [(LOCAL, "LOCAL"), (PACKAGE, "PACKAGE")] {
            let exe = bundle(dir, who);
            let (_, said, calls) = alone(&exe, DRY);
            assert!(!said.contains("two are"));
            assert!(calls.len() > 1 && calls.iter().all(|c| c == who));
        }
        bundle(LOCAL, "LOCAL");
        bundle(PACKAGE, "PACKAGE");
        let (code, said, calls) = ran(&elsewhere, DRY);
        assert_eq!((code, calls.len()), (3, 0));
        assert!(said.contains("two are"));
        let was = std::fs::read(state.join("config.json")).unwrap();
        for exe in [&local, &package, &elsewhere] {
            let (code, said, calls) = ran(exe, &setup);
            assert_eq!((code, calls.len()), (3, 0));
            assert!(said.contains("installed twice"));
        }

        installs(&local, &package, &elsewhere);

        // The package's alone.
        std::fs::remove_dir_all(LOCAL).unwrap();
        uses(&elsewhere, "PACKAGE");
        bundle(PACKAGE, "PACKAGE");
        // (Its own setup goes on to the answers, whose disk isn't here.)
        let (code, said, _) = alone(&package, &setup);
        assert_eq!(code, 2);
        assert!(!said.contains("package is installed") && said.contains("reading the layout"));
        let (code, said, _) = ran(&elsewhere, &setup);
        assert_eq!(code, 3);
        assert!(said.contains("BackOtter's package is installed"));
        assert!(!Path::new(LOCAL).exists());
        assert_eq!(std::fs::read(state.join("config.json")).unwrap(), was);

        // Replaced whole just after it started: the one that runs is no
        // longer the bundle's.
        let old = std::fs::File::open(&package).unwrap();
        let running = format!("/proc/{}/fd/{}", std::process::id(), old.as_raw_fd());
        let mut new = std::fs::read(SMALL).unwrap();
        new.push(0);
        let beside = package.with_extension("new");
        put(&beside, &new, 0o755);
        std::fs::rename(&beside, &package).unwrap();
        sums(Path::new(PACKAGE));
        let (code, said, calls) = ran(Path::new(&running), DRY);
        assert_eq!((code, calls.len()), (4, 0));
        assert!(said.contains("was replaced just after"));
        uses(&package, "PACKAGE");
    }
}
