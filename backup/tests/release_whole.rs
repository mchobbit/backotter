//! `verify-release` whole (src/release/), on releases signed by the real
//! minisign with throwaway keys (tests/data/release/make.sh).  Needs no
//! root: each test has its own folders, keys and program version.
//!
//! Not tested here, as no such list is signed: one in a newer form.

use bko_backup::exit::{Exit, Stop};
use bko_backup::release::manifest::Entry;
use bko_backup::release::{Ask, Here, LOCK_FILE, answer, check_file, checked, keys, verify};
use bko_backup::{api, lock, state};
use bko_holt::testutil::TempDir;
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const DEB: &str = "backotter_0.3.0_amd64.deb";
const IMAGE: &str = "backotter-live-linux-0.3.0-amd64.img";
/// What is said first of r8.json.
const R8: &str =
    "BackOtter release 8, version 0.3.0, of 2027-01-15T10:00:00Z: signed with the main key.";
const R7: &str =
    "BackOtter release 7, version 0.2.0, of 2027-01-01T10:00:00Z: signed with the main key.";
const FIRST: &str = " No earlier release was checked on this computer.";
const NOT_THERE: &str = "No such file or directory (os error 2)";

// ---- a computer, and what it is offered ----

fn data(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/release")
        .join(name)
}

fn test_keys() -> String {
    ["main", "spare"]
        .map(|k| {
            let text = std::fs::read_to_string(data(&format!("TEST-ONLY-{k}.pub"))).unwrap();
            format!("{k} {}\n", text.lines().nth(1).unwrap())
        })
        .concat()
}

/// The files of r8.json, in its order.  Each holds its name and a newline.
fn released() -> Vec<Entry> {
    // autorewritten
    [
        ("tar", "amd64", "backotter-backup-0.3.0-linux-amd64.tar"),
        ("tar", "arm64", "backotter-backup-0.3.0-linux-arm64.tar"),
        ("deb", "amd64", DEB),
        ("deb", "arm64", "backotter_0.3.0_arm64.deb"),
        ("rpm", "amd64", "backotter-0.3.0-1.x86_64.rpm"),
        ("rpm", "arm64", "backotter-0.3.0-1.aarch64.rpm"),
        ("image", "amd64", IMAGE),
    ]
    .map(|(kind, arch, name)| {
        let site = match kind {
            "image" => "https://github.com/mchobbit/backotter/releases/download/v0.3.0",
            _ => "https://kotter.dev/release/0.3.0",
        };
        Entry {
            kind: kind.into(),
            platform: "linux".into(),
            arch: arch.into(),
            version: "0.3.0".into(),
            name: name.into(),
            size: name.len() as u64 + 1,
            sha256: sum(format!("{name}\n").as_bytes()),
            url: format!("{site}/{name}"),
        }
    })
    .into()
}

fn sum(bytes: &[u8]) -> String {
    bko_holt::bytes::sha256_hex(bytes)
}

fn mode(p: &Path, m: u32) {
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
}

fn put(p: &Path, bytes: &[u8]) {
    std::fs::write(p, bytes).unwrap();
    mode(p, 0o644);
}

/// A new folder P, closed to others whatever the umask is.
fn folder(p: PathBuf) -> PathBuf {
    std::fs::create_dir(&p).unwrap();
    mode(&p, 0o755);
    p
}

/// A computer whose program is of `version` and has the test keys.  It is
/// offered r8.json, and has seen no release yet.
struct Case {
    tmp: TempDir,
    top: PathBuf,
    /// Root's own copies, the list as `latest.json`.
    dir: PathBuf,
    state: PathBuf,
    lock: PathBuf,
    keys: String,
    version: &'static str,
}

impl Case {
    fn new() -> Self {
        // autorewritten
        let tmp = TempDir::new("bkob-release");
        // (The real path: the temporary folder may lie behind a link.)
        let top = std::fs::canonicalize(tmp.path()).unwrap();
        let case = Case {
            tmp,
            dir: folder(top.join("copies")),
            state: top.join("state"),
            lock: top.join("lock"),
            top,
            keys: test_keys(),
            version: "0.2.0",
        };
        case.offer("r8.json", "r8.json.minisig");
        case
    }

    /// LIST and SIGNATURE copied as `latest.json` and its signature.
    fn offer(&self, list: &str, signature: &str) {
        put(&self.list(), &std::fs::read(data(list)).unwrap());
        put(&self.signature(), &std::fs::read(data(signature)).unwrap());
    }

    fn list(&self) -> PathBuf {
        self.dir.join("latest.json")
    }

    fn signature(&self) -> PathBuf {
        self.dir.join("latest.json.minisig")
    }

    /// The released file NAME.
    fn file(&self, name: &str) -> PathBuf {
        let p = self.dir.join(name);
        put(&p, format!("{name}\n").as_bytes());
        p
    }

    fn seen_file(&self) -> PathBuf {
        self.state.join("release-seen")
    }

    /// What is kept, byte for byte.
    fn seen(&self) -> Option<Vec<u8>> {
        std::fs::read(self.seen_file()).ok()
    }

    /// NUMBER kept, as this program does.
    fn keep(&self, number: &[u8]) {
        let _ = std::fs::create_dir(&self.state);
        mode(&self.state, 0o700);
        std::fs::write(self.seen_file(), number).unwrap();
        mode(&self.seen_file(), 0o600);
    }

    fn here(&self) -> Here<'_> {
        Here {
            state: &self.state,
            lock: &self.lock,
            keys: &self.keys,
            version: self.version,
        }
    }

    fn ask(&self, manifest: &Path, files: &[PathBuf], how: &str) -> Result<String, Stop> {
        let ask = Ask {
            manifest: manifest.into(),
            files: files.to_vec(),
            older: how.contains("--older"),
            list: how.contains("--list"),
        };
        verify(&ask, &self.here())
    }

    fn go(&self, files: &[PathBuf]) -> Result<String, Stop> {
        self.ask(&self.list(), files, "")
    }

    /// It stops for WHY alone, and the number kept stays as it is.
    #[track_caller]
    fn stops(&self, files: &[PathBuf], why: Stop) {
        let before = self.seen();
        assert_eq!(self.go(files), Err(why));
        assert_eq!(self.seen(), before);
    }

    fn unsigned(&self) -> Stop {
        let text = format!(
            "{} isn't signed with BackOtter's release keys: don't use it or the files with it. Download both again; if this comes back, tell BackOtter",
            self.list().display()
        );
        Stop::new(Exit::Failed, "bad_signature", text)
    }
}

// ---- why it stops ----

fn no_keys() -> Stop {
    let text = "this bko-backup was built without BackOtter's public release keys, so it can't check a release: install a released BackOtter from https://kotter.dev/";
    Stop::new(Exit::Refused, "no_release_keys", text)
}

/// The number kept can't be used: WHY, then what to do.
fn no_number(why: &str) -> Stop {
    let text = format!(
        "{why}. It keeps the number of the newest release seen. If you know why it is so, remove it: the next release checked then counts as the first"
    );
    Stop::new(Exit::Usage, "bad_state", text)
}

fn bad_list(p: &Path, why: &str) -> Stop {
    let text = format!("{}: {why}", p.display());
    Stop::new(Exit::Failed, "bad_manifest", text)
}

fn bad_file(text: impl Into<String>) -> Stop {
    Stop::new(Exit::Failed, "bad_file", text)
}

fn not_closed(why: &str) -> Stop {
    let text = format!(
        "{why}: copy the files as root (cp, not mv or chown) into a folder that only root can write, and check the copies"
    );
    Stop::new(Exit::Refused, "not_closed", text)
}

fn mode_of(p: &Path) -> u32 {
    std::fs::metadata(p).unwrap().mode() & 0o7777
}

/// Others can write P, a released file or a folder.
fn writable(p: &Path) -> Stop {
    not_closed(&format!(
        "{} can be written by other users (mode {:04o}): one could replace what BackOtter uses as root",
        p.display(),
        mode_of(p)
    ))
}

/// Others can read P, which is of this program's state and must be of mode MUST.
fn readable(p: &Path, must: &str) -> String {
    format!(
        "{} is open to other users (mode {:04o}): it must be {must}",
        p.display(),
        mode_of(p)
    )
}

fn not_plain(p: &Path) -> String {
    format!("{} isn't a plain file", p.display())
}

/// P's error, in the system's words (see `like`).
fn system(p: &Path) -> String {
    format!("{}: \0", p.display())
}

/// GOT is WHY, whose `\0` stands for words that aren't this program's: any,
/// but some.
#[track_caller]
fn like<T: std::fmt::Debug>(got: Result<T, Stop>, why: &Stop) {
    let e = got.unwrap_err();
    assert_eq!((e.exit, e.code), (why.exit, why.code), "{e:?}");
    let (start, end) = why.text.split_once('\0').unwrap();
    let words = e.text.strip_prefix(start);
    let words = words.and_then(|t| t.strip_suffix(end));
    assert!(words.is_some_and(|w| !w.is_empty()), "{e:?}");
}

fn by_another_name(given: &Path, real: &Path) -> Stop {
    let text = format!(
        "{} is reached through a link or \"..\": name the real folder, {}",
        given.display(),
        real.display()
    );
    Stop::new(Exit::Refused, "not_closed", text)
}

fn wrong_size(name: &str, is: u64, says: u64) -> Stop {
    bad_file(format!(
        "{name} is {is} bytes, the release says {says}: cut short, or another file"
    ))
}

fn wrong_sum(name: &str, bytes: &[u8]) -> Stop {
    bad_file(format!(
        "{name} isn't the released file (SHA-256 {}, the release says {})",
        sum(bytes),
        sum(format!("{name}\n").as_bytes())
    ))
}

// ---- the order of the checks ----

/// Everything is wrong at once, then one thing after another is mended:
/// each time the first check that fails is the one told.
#[test]
fn which_check_comes_first() {
    // autorewritten
    let mut c = Case::new();
    let (list, signature) = (c.list(), c.signature());
    let new = c.top.join("state/release-seen.new");
    let none = c.top.join("none");
    let more = folder(c.top.join("more"));
    let deb = more.join(DEB);
    // (The second file is wrong all along, and told last.)
    let files = |p: &Path| [p.to_path_buf(), none.join("other")];

    c.keep(b"x\n");
    std::fs::create_dir(&new).unwrap();
    mode(&c.seen_file(), 0o644);
    mode(&c.state, 0o755);
    drop(lock::take(&c.lock, LOCK_FILE).unwrap());
    mode(&c.lock, 0o777);
    mode(&c.dir, 0o777);
    std::fs::remove_file(&list).unwrap();
    std::fs::remove_file(&signature).unwrap();
    c.version = "9.0.0";
    let keys = std::mem::take(&mut c.keys);
    let wrong = files(&none.join("strange"));
    c.stops(&wrong, no_keys());
    c.keys = keys;

    let why = lock::take(&c.lock, LOCK_FILE).unwrap_err();
    c.stops(&wrong, Stop::new(Exit::Failed, "lock", why));
    mode(&c.lock, 0o700);
    let held = lock::take(&c.lock, "release.lock").unwrap();
    assert!(held.is_some());
    let busy = "another verify-release is at work: try again once it has ended";
    c.stops(&wrong, Stop::new(Exit::Deferred, "busy", busy));
    drop(held);

    let why = readable(&c.state, "0700");
    c.stops(&wrong, Stop::new(Exit::Usage, "bad_state", why));
    mode(&c.state, 0o700);
    let why = readable(&c.seen_file(), "0600");
    c.stops(&wrong, no_number(&why));
    mode(&c.seen_file(), 0o600);
    let why = format!("{} isn't a whole number", c.seen_file().display());
    c.stops(&wrong, no_number(&why));
    c.keep(b"9\n");

    c.stops(&wrong, writable(&c.dir));
    mode(&c.dir, 0o755);
    c.stops(&wrong, bad_list(&list, NOT_THERE));
    put(&list, &vec![0; (1 << 20) + 1]);
    mode(&list, 0o666);
    c.stops(&wrong, writable(&list));
    mode(&list, 0o644);
    let over = "over 1048576 bytes: not a release's";
    c.stops(&wrong, bad_list(&list, over));
    c.offer("other.json", "r8.json.minisig");
    std::fs::remove_file(&signature).unwrap();
    c.stops(&wrong, bad_list(&signature, NOT_THERE));
    c.offer("other.json", "r8.json.minisig");
    mode(&signature, 0o666);
    c.stops(&wrong, writable(&signature));
    mode(&signature, 0o644);
    c.stops(&wrong, c.unsigned());
    // Signed, but for another purpose; and its number is a high one.
    c.offer("other.json", "other.json.minisig");
    c.keep(b"3\n");
    let text = format!(
        "{} isn't a list of a BackOtter release: its \"format\" isn't \"backotter-release\"",
        list.display()
    );
    c.stops(&wrong, Stop::new(Exit::Failed, "bad_manifest", text));

    c.offer("r8.json", "r8.json.minisig");
    let e = c.go(&wrong).unwrap_err();
    assert_eq!((e.exit, e.code), (Exit::Refused, "older_release"));
    c.version = "0.2.0";
    // The number can't be kept: the release isn't taken.
    let why = state::write_file(&c.state, "release-seen", b"8\n").unwrap_err();
    c.stops(&wrong, Stop::new(Exit::Failed, "state", why));
    std::fs::remove_dir(&new).unwrap();

    // A good list counts as seen, whatever its files are.
    let strange = |p: &Path| bad_file(format!("{} isn't in this release", p.display()));
    assert_eq!(c.go(&wrong), Err(strange(&wrong[0])));
    assert_eq!(c.seen().unwrap(), b"8\n");
    let nowhere = none.join(DEB);
    let text = format!("{}: {NOT_THERE}", nowhere.display());
    c.stops(&files(&nowhere), bad_file(text));
    mode(&more, 0o775);
    c.stops(&files(&deb), writable(&more));
    mode(&more, 0o755);
    let text = format!("{}: {NOT_THERE}", deb.display());
    c.stops(&files(&deb), bad_file(text));
    put(&deb, b"x");
    mode(&deb, 0o646);
    c.stops(&files(&deb), writable(&deb));
    mode(&deb, 0o644);
    c.stops(&files(&deb), wrong_size(DEB, 1, 26));
    put(&deb, &[b'x'; 26]);
    c.stops(&files(&deb), wrong_sum(DEB, &[b'x'; 26]));
    put(&deb, format!("{DEB}\n").as_bytes());
    c.stops(&files(&deb), strange(&none.join("other")));
    let good = format!("{R8}\n{DEB}: as released.\n");
    assert_eq!(c.go(&[deb]), Ok(good));
}

// ---- the keys ----

/// A build without keys, or with a mistake in them: nothing is looked at.
#[test]
fn no_keys_no_release() {
    let mut c = Case::new();
    for none in ["# none yet\n", "main x\nspare y\n"] {
        c.keys = none.to_string();
        for list in [c.list(), c.top.join("none/latest.json")] {
            assert_eq!(c.ask(&list, &[], "--older"), Err(no_keys()), "{none:?}");
        }
        assert!(!c.lock.exists() && !c.state.exists());
    }
}

/// What this program is really built with, before and after it has its keys.
#[test]
fn the_shipped_keys() {
    // autorewritten
    let mut c = Case::new();
    c.keys = keys::SHIPPED.to_string();
    let none = !matches!(keys::parse(keys::SHIPPED), Ok(Some(_)));
    let why = if none { no_keys() } else { c.unsigned() };
    c.stops(&[], why);

    let refused = |code, text| Some(Stop::new(Exit::Refused, code, text));
    let why = if none {
        Some(no_keys())
    } else if !cfg!(target_os = "linux") {
        refused("not_linux", "a release is checked on Linux only")
    } else if bko_holt::sys::euid() != 0 {
        refused("not_root", "run it as root")
    } else {
        None
    };
    match Here::this_machine() {
        Err(e) => assert_eq!(Some(e), why),
        Ok(here) => {
            assert_eq!(why, None);
            assert_eq!(here.state, Path::new("/var/lib/backotter"));
            assert_eq!(here.lock, Path::new("/run/backotter"));
            assert_eq!([here.keys, here.version], [keys::SHIPPED, api::VERSION]);
        }
    }
}

/// No environment variable gives the program another key, now or when it is
/// built: the code of the check reads none.  (Run without root the program
/// stops before it uses a key, so running it would prove nothing.)
#[test]
fn no_key_from_the_environment() {
    // autoreviewed: original kept
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/release");
    let mut read = 0;
    for f in std::fs::read_dir(dir).unwrap() {
        let p = f.unwrap().path();
        let text = std::fs::read_to_string(&p).unwrap();
        let mut words = text.split(|c: char| !c.is_alphanumeric() && c != '_');
        assert!(!words.any(|w| w == "env" || w == "option_env"), "{p:?}");
        read += 1;
    }
    assert!(read >= 3, "{read} files");
}

#[test]
fn whose_signature() {
    // autorewritten
    let c = Case::new();
    c.offer("r8.json", "r8.spare.minisig");
    let spare = R8.replace("main", "spare");
    assert_eq!(c.go(&[]), Ok(format!("{spare}{FIRST}\n")));
    for s in [
        "r8.stranger.minisig",
        "r8.legacy.minisig",
        "r7.json.minisig",
        "r8.json",
    ] {
        c.offer("r8.json", s);
        c.stops(&[], c.unsigned());
    }
}

/// One byte changed anywhere that counts.
#[test]
fn an_altered_list_or_signature() {
    // autorewritten
    let c = Case::new();
    let list = std::fs::read(c.list()).unwrap();
    for i in (0..list.len()).step_by(97).chain([list.len() - 1]) {
        let mut b = list.clone();
        b[i] ^= 1;
        put(&c.list(), &b);
        c.stops(&[], c.unsigned());
    }
    for other in [&[&list[..], b"\n"].concat(), &list[..list.len() - 1], b""] {
        put(&c.list(), other);
        c.stops(&[], c.unsigned());
    }
    put(&c.list(), &list);
    let signature = std::fs::read_to_string(c.signature()).unwrap();
    let change = |line: usize, from: usize| {
        let mut lines: Vec<String> = signature.lines().map(Into::into).collect();
        let old = lines[line].as_bytes()[from];
        let new = if old == b'A' { "B" } else { "A" };
        lines[line].replace_range(from..=from, new);
        put(&c.signature(), (lines.join("\n") + "\n").as_bytes());
    };
    // The key's number, the signature, the trusted comment, its signature.
    for (line, from) in [(1, 5), (1, 40), (2, 20), (3, 40)] {
        change(line, from);
        c.stops(&[], c.unsigned());
    }
    // One that would be good, but for a first line that isn't text; none.
    for other in [&[b"\xff", signature.as_bytes()].concat()[..], b""] {
        put(&c.signature(), other);
        c.stops(&[], c.unsigned());
    }
    // The first line is no part of what is signed.
    change(0, 0);
    c.go(&[]).unwrap();
}

// ---- its age, and the number kept ----

#[test]
fn an_older_release() {
    // autorewritten
    let mut c = Case::new();
    let own = |v: &str| Some(format!("this BackOtter is {v}"));
    let seen = |n: &str| Some(format!("release {n} was already seen on this computer"));
    let max = "18446744073709551615";
    // The number kept, the release offered and the program's version; why it
    // is refused; what --older says it is older than; the number kept once
    // it is taken.  ("8" without a newline shows that it isn't written again.)
    for (kept, offered, version, refused, than, after) in [
        ("", 8, "0.2.0", None, "", "8\n"),
        ("", 8, "0.3.0", None, "", "8\n"),
        ("", 7, "0.2.0", None, "", "7\n"),
        ("0\n", 8, "0.3.0", None, "", "8\n"),
        ("7\n", 8, "0.2.0", None, "", "8\n"),
        ("8", 8, "0.2.0", None, "", "8"),
        ("", 8, "0.3.1", own("0.3.1"), "P", "8\n"),
        // By number, not by letter.
        ("", 8, "0.10.0", own("0.10.0"), "P", "8\n"),
        // A program whose own version can't be compared takes nothing as new.
        ("", 8, "0.2.0-dev", own("0.2.0-dev"), "P", "8\n"),
        ("3", 8, "0.4.0", own("0.4.0"), "release 3 or than P", "8\n"),
        ("8", 8, "0.4.0", own("0.4.0"), "release 8 or than P", "8"),
        ("8", 7, "0.2.0", seen("8"), "release 8 or than P", "8"),
        ("9", 8, "0.2.0", seen("9"), "release 9 or than P", "9"),
        ("9", 8, "0.4.0", seen("9"), "release 9 or than P", "9"),
        (max, 8, "0.2.0", seen(max), "release MAX or than P", max),
    ] {
        let case = format!("{kept:?} {offered} {version}");
        c.version = version;
        c.offer(
            &format!("r{offered}.json"),
            &format!("r{offered}.json.minisig"),
        );
        let start = || {
            let _ = std::fs::remove_file(c.seen_file());
            if !kept.is_empty() {
                c.keep(kept.as_bytes());
            }
        };
        let (line, release) = if offered == 8 {
            (R8, "release 8 (0.3.0)")
        } else {
            (R7, "release 7 (0.2.0)")
        };
        let mut good = line.to_string();
        if kept.is_empty() {
            good += FIRST;
        }
        good += "\n";
        if !than.is_empty() {
            let than = than
                .replace("MAX", max)
                .replace('P', &format!("this BackOtter ({version})"));
            let _ = writeln!(
                good,
                "It is older than {than}, and taken because of --older."
            );
        }
        start();
        if let Some(why) = refused {
            let text = format!(
                "this is {release}, and {why}: an old release was offered as the newest. Nothing was accepted. If you asked for an old one, add --older"
            );
            c.stops(&[], Stop::new(Exit::Refused, "older_release", text));
        } else {
            assert_eq!(c.go(&[]).as_ref(), Ok(&good), "{case}");
            assert_eq!(c.seen().unwrap(), after.as_bytes(), "{case}");
            start();
        }
        assert_eq!(c.ask(&c.list(), &[], "--older"), Ok(good), "{case}");
        assert_eq!(c.seen().unwrap(), after.as_bytes(), "{case} --older");
    }
}

#[test]
fn the_number_kept() {
    // autorewritten
    let c = Case::new();
    c.go(&[]).unwrap();
    assert_eq!(mode_of(&c.state), 0o700);
    assert_eq!(mode_of(&c.seen_file()), 0o600);
    // White space after it doesn't count, up to 64 bytes in all.
    for good in ["7 \t\r\n".to_string(), format!("{:<64}", 7)] {
        c.keep(good.as_bytes());
        c.go(&[]).unwrap();
        assert_eq!(c.seen().unwrap(), b"8\n");
    }
    let broken = format!("{} isn't a whole number", c.seen_file().display());
    for wrong in [
        "x\n",
        "",
        "\n",
        " 8\n",
        "8 9\n",
        "-1\n",
        "8.0\n",
        "18446744073709551616\n",
    ] {
        c.keep(wrong.as_bytes());
        c.stops(&[], no_number(&broken));
        // Also when an old one is asked for: its number couldn't be kept.
        let older = c.ask(&c.list(), &[], "--older");
        assert_eq!(older, Err(no_number(&broken)), "{wrong:?}");
    }
    // Too long, no text, a link to a good one.
    c.keep(format!("7{:64}", "\n").as_bytes());
    let long = format!("{} is over 64 bytes", c.seen_file().display());
    c.stops(&[], no_number(&long));
    c.keep(b"\xff");
    like(c.go(&[]), &no_number(&system(&c.seen_file())));
    assert_eq!(c.seen().unwrap(), b"\xff");
    c.keep(b"7\n");
    let elsewhere = c.top.join("elsewhere");
    std::fs::rename(c.seen_file(), &elsewhere).unwrap();
    symlink(&elsewhere, c.seen_file()).unwrap();
    c.stops(&[], no_number(&not_plain(&c.seen_file())));
}

// ---- one at a time ----

#[test]
fn the_lock_is_let_go() {
    let c = Case::new();
    let free = || lock::take(&c.lock, "release.lock").unwrap().is_some();
    let release = checked(&c.list(), false, &c.here()).unwrap();
    assert!(free(), "before the files are checked");
    check_file(&release, &c.file(DEB)).unwrap();
    c.offer("r8.json", "r8.stranger.minisig");
    c.stops(&[], c.unsigned());
    assert!(free());
}

/// Until TIME is over, WORK is done again and again, and MEANWHILE in
/// another thread.
fn at_once(time: Duration, mut work: impl FnMut(), mut meanwhile: impl FnMut() + Send) {
    // autorewritten
    let begun = Instant::now();
    std::thread::scope(|s| {
        s.spawn(|| {
            while begun.elapsed() < time {
                meanwhile();
            }
        });
        while begun.elapsed() < time {
            work();
        }
    });
}

/// Who gets the lock never finds a number half kept.  (A slow machine only
/// makes this see less; it can't make it fail.)
#[test]
fn the_lock_is_held_while_a_number_is_kept() {
    // autorewritten
    let c = Case::new();
    let new = c.state.join("release-seen.new");
    let (mut odd, mut open) = (None, false);
    at_once(
        Duration::from_millis(150),
        || {
            let _ = std::fs::remove_file(c.seen_file());
            if let Err(e) = c.go(&[])
                && e.code != "busy"
            {
                odd = Some(e);
            }
        },
        || {
            let held = lock::take(&c.lock, "release.lock");
            open |= matches!(held, Ok(Some(_))) && new.exists();
        },
    );
    assert_eq!(odd, None);
    assert!(!open, "the lock was free while a number was written");
}

// ---- what others could change ----

fn fifo(p: &Path) {
    unsafe extern "C" {
        fn mkfifo(path: *const std::ffi::c_char, mode: u32) -> std::ffi::c_int;
    }
    let path = std::ffi::CString::new(p.as_os_str().as_bytes()).unwrap();
    // SAFETY: PATH is a C string that lives through the call.
    assert_eq!(unsafe { mkfifo(path.as_ptr(), 0o644) }, 0);
}

/// The list, its signature or a file that another user could change between
/// the check and the use.
#[test]
fn what_others_can_change() {
    // autorewritten
    let c = Case::new();
    let files = [c.file(DEB)];
    let kept = c.top.join("kept");
    for p in [&c.list(), &c.signature(), &files[0]] {
        let stop = not_closed(&not_plain(p));
        for m in [0o664, 0o646] {
            mode(p, m);
            assert_eq!(c.go(&files), Err(writable(p)));
        }
        mode(p, 0o644);
        // A link, to root's own file even, or to nothing.
        std::fs::rename(p, &kept).unwrap();
        for to in [&kept, &c.top.join("none")] {
            symlink(to, p).unwrap();
            like(c.go(&files), &not_closed(&system(p)));
            std::fs::remove_file(p).unwrap();
        }
        // A FIFO: no wait for its writer.  (Code that would wait gets one, and doesn't hang.)
        fifo(p);
        let writer = p.clone();
        std::thread::spawn(|| std::fs::File::options().write(true).open(writer));
        assert_eq!(c.go(&files).as_ref(), Err(&stop));
        std::fs::remove_file(p).unwrap();
        std::fs::create_dir(p).unwrap();
        assert_eq!(c.go(&files), Err(stop));
        std::fs::remove_dir(p).unwrap();
        std::fs::rename(&kept, p).unwrap();
        c.go(&files).unwrap();
    }
    // The folder, or one above it.
    for dir in [&c.dir, &c.top] {
        mode(dir, 0o777);
        c.stops(&files, writable(dir));
        mode(dir, 0o755);
    }
    // A file where a folder should be.
    let under = files[0].join("latest.json");
    let why = not_closed(&format!("{} isn't a directory", files[0].display()));
    assert_eq!(c.ask(&under, &[], ""), Err(why));
}

/// A folder that is closed, but reached through a link that its owner could
/// turn elsewhere, or through "..".
#[test]
fn a_folder_by_another_name() {
    // autorewritten
    let c = Case::new();
    let deb = c.file(DEB);
    let (link, above) = (c.top.join("link"), c.top.join("above"));
    symlink(&c.dir, &link).unwrap();
    symlink(&c.top, &above).unwrap();
    for by in [link, above.join("copies"), c.dir.join("../copies")] {
        let stop = by_another_name(&by, &c.dir);
        assert_eq!(c.ask(&by.join("latest.json"), &[], ""), Err(stop.clone()));
        assert_eq!(c.go(&[by.join(DEB)]), Err(stop));
    }
    // A link to nothing is no folder.
    let gone = c.top.join("gone");
    symlink(c.top.join("none"), &gone).unwrap();
    let got = c.ask(&gone.join("latest.json"), &[], "");
    assert_eq!(got, Err(bad_list(&gone.join("latest.json"), NOT_THERE)));
    // Other spellings of the real path are fine.
    for by in ["./", "/", "././/"] {
        let spelt = |name: &str| {
            let mut p = c.dir.clone().into_os_string();
            p.push(format!("/{by}{name}"));
            PathBuf::from(p)
        };
        let got = c.ask(&spelt("latest.json"), &[spelt(DEB), deb.join("")], "");
        assert!(got.is_ok(), "{by}: {got:?}");
    }
}

/// Names by the current folder, as the download script gives them, after a
/// `cd` through a link too.  (The one test here that changes the folder; the
/// others name everything in full.)
#[test]
fn names_in_the_current_folder() {
    // autorewritten
    let c = Case::new();
    c.file(DEB);
    // (Where TMPDIR is relative, the other tests' folders would move away.)
    if c.tmp.path().is_relative() {
        return;
    }
    let link = c.top.join("link");
    symlink(&c.dir, &link).unwrap();
    std::env::set_current_dir(&link).unwrap();
    let ask = |list: &str, file: &str| c.ask(list.as_ref(), &[file.into()], "");
    let good = format!("{R8}{FIRST}\n{DEB}: as released.\n");
    assert_eq!(ask("latest.json", DEB), Ok(good.clone()));
    let good = good.replace(FIRST, "");
    assert_eq!(ask("./latest.json", &format!("./{DEB}")), Ok(good));
    let gone = bad_list(&c.dir.join("gone.json"), NOT_THERE);
    assert_eq!(ask("gone.json", DEB), Err(gone));
    let gone = bad_list("gone/latest.json".as_ref(), NOT_THERE);
    assert_eq!(ask("gone/latest.json", DEB), Err(gone));
    let up = by_another_name("../copies".as_ref(), &c.dir);
    assert_eq!(ask("../copies/latest.json", DEB), Err(up));
    std::env::set_current_dir("/").unwrap();
}

#[test]
fn odd_names() {
    // autorewritten
    let c = Case::new();
    let odd = |bytes: &[u8]| PathBuf::from(OsStr::from_bytes(bytes));
    for name in [
        &b""[..],
        b"/",
        b".",
        b"..",
        b"/none/..",
        b"/none/l\xff.json",
    ] {
        let p = odd(name);
        let got = c.ask(&p, &[], "");
        assert_eq!(got, Err(bad_list(&p, "not a file's name")));
        let text = format!("{} isn't in this release", p.display());
        assert_eq!(c.go(&[p]), Err(bad_file(text)));
    }
    // The list may have another name than `latest.json`: its signature's follows.
    let other = c.dir.join("r8.json");
    std::fs::rename(c.list(), &other).unwrap();
    std::fs::rename(c.signature(), c.dir.join("r8.json.minisig")).unwrap();
    c.ask(&other, &[], "").unwrap();
    c.offer("r8.json", "r8.json.minisig");
    // A folder may have any name.  (macOS makes none that isn't UTF-8.)
    if cfg!(target_os = "linux") {
        let dir = folder(c.top.join(odd(b"f\xff")));
        for name in ["latest.json", "latest.json.minisig"] {
            std::fs::copy(c.dir.join(name), dir.join(name)).unwrap();
        }
        c.ask(&dir.join("latest.json"), &[], "").unwrap();
        let gone = dir.join("gone.json");
        assert_eq!(c.ask(&gone, &[], ""), Err(bad_list(&gone, NOT_THERE)));
    }
}

// ---- sizes and contents ----

/// At the limit a list and its signature are read, one byte over they aren't.
#[test]
fn a_huge_list_or_signature() {
    // autorewritten
    let c = Case::new();
    let over = |max: u64| format!("over {max} bytes: not a release's");
    put(&c.list(), &vec![0; (1 << 20) + 1]);
    c.stops(&[], bad_list(&c.list(), &over(1 << 20)));
    put(&c.list(), &vec![0; 1 << 20]);
    c.stops(&[], c.unsigned());
    c.offer("r8.json", "r8.json.minisig");
    // (Its first line may say anything.)
    let signature = std::fs::read_to_string(c.signature()).unwrap();
    let long = |n: usize| {
        let more = "x".repeat(n - signature.len());
        put(
            &c.signature(),
            signature.replacen('\n', &(more + "\n"), 1).as_bytes(),
        );
    };
    long((64 << 10) + 1);
    c.stops(&[], bad_list(&c.signature(), &over(64 << 10)));
    long(64 << 10);
    c.go(&[]).unwrap();
}

#[test]
fn another_file() {
    // autorewritten
    let c = Case::new();
    let deb = c.file(DEB);
    let whole = std::fs::read(&deb).unwrap();
    let files = [deb.clone()];
    c.go(&files).unwrap();
    put(&deb, &whole[1..]);
    c.stops(&files, wrong_size(DEB, 25, 26));
    put(&deb, &[&whole[..], b"\n"].concat());
    c.stops(&files, wrong_size(DEB, 27, 26));
    put(&deb, b"");
    c.stops(&files, wrong_size(DEB, 0, 26));
    // (Told before it is read: the reading stops sooner than that.)
    put(&deb, &vec![0; 3 << 20]);
    c.stops(&files, wrong_size(DEB, 3 << 20, 26));
    for i in [0, 25] {
        let mut b = whole.clone();
        b[i] ^= 1;
        put(&deb, &b);
        c.stops(&files, wrong_sum(DEB, &b));
    }
    // One released file under the name of another, as long; after a good one.
    let arm = "backotter_0.3.0_arm64.deb";
    let other = c.dir.join(arm);
    put(&other, &whole);
    c.stops(&[c.file(IMAGE), other], wrong_sum(arm, &whole));
}

/// A file that grows and shrinks while it is checked: it is found good, or
/// its size is told.  (A slow machine only makes this see less.)
#[test]
fn a_file_that_changes_meanwhile() {
    // autorewritten
    let c = Case::new();
    let deb = c.file(DEB);
    let release = checked(&c.list(), false, &c.here()).unwrap();
    let file = std::fs::File::options().write(true).open(&deb).unwrap();
    let (mut odd, longer) = (None, wrong_size(DEB, 27, 26));
    at_once(
        Duration::from_millis(150),
        || {
            if let Err(e) = check_file(&release, &deb)
                && e != longer
            {
                odd = Some(e);
            }
        },
        || {
            let _ = file.set_len(27).and_then(|()| file.set_len(26));
        },
    );
    assert_eq!(odd, None);
}

// ---- the answer ----

#[test]
fn what_it_prints() {
    // autorewritten
    let c = Case::new();
    // (In the order asked, not the list's.)
    let files = [c.file(IMAGE), c.file(IMAGE), c.file(DEB)];
    let good = format!("{IMAGE}: as released.\n{IMAGE}: as released.\n{DEB}: as released.\n");
    assert_eq!(c.go(&files), Ok(format!("{R8}{FIRST}\n{good}")));
    assert_eq!(c.go(&files), Ok(format!("{R8}\n{good}")));

    let mut list = "release 8 0.3.0 2027-01-15T10:00:00Z\n".to_string();
    for f in released() {
        let _ = writeln!(
            list,
            "file {} linux {} 0.3.0 {} {} {} {}",
            f.kind, f.arch, f.size, f.sha256, f.name, f.url
        );
    }
    list += "no-image arm64\n";
    // The same whatever is asked and seen, but for a bad file.
    assert_eq!(c.ask(&c.list(), &files, "--list"), Ok(list.clone()));
    std::fs::remove_file(c.seen_file()).unwrap();
    assert_eq!(c.ask(&c.list(), &[], "--list"), Ok(list.clone()));
    c.keep(b"9\n");
    assert_eq!(c.ask(&c.list(), &[], "--list --older"), Ok(list));
    let e = c.ask(&c.list(), &[], "--list").unwrap_err();
    assert_eq!(e.code, "older_release");
    c.keep(b"8\n");
    put(&files[2], b"x\n");
    let bad = c.ask(&c.list(), &files, "--list");
    assert_eq!(bad, Err(wrong_size(DEB, 2, 26)));
}

/// What a caller that needs one kind of file goes by: the list's word, not
/// the file's name.
#[test]
fn what_a_checked_file_is() {
    let c = Case::new();
    let release = checked(&c.list(), false, &c.here()).unwrap();
    for f in released() {
        assert_eq!(check_file(&release, &c.file(&f.name)), Ok(&f));
    }
}

/// An answer that can't be written whole is an error: a full disk under a
/// script's list.
#[test]
fn an_answer_that_can_t_be_written() {
    // autorewritten
    let mut out = Vec::new();
    answer(&mut out, "release 8\n").unwrap();
    assert_eq!(out, b"release 8\n");
    let (mut room, mut late) = ([0; 9], [0; 9]);
    let full = answer(&mut &mut room[..], "release 8\n");
    // One that shows it only when it is flushed.
    let full_late = answer(&mut std::io::BufWriter::new(&mut late[..]), "release 8\n");
    for got in [full, full_late] {
        let why = Stop::new(Exit::Failed, "stdout", "can't write the answer: \0");
        like(got, &why);
    }
}
