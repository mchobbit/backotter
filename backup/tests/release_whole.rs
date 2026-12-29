//! `verify-release` whole (src/release/), on releases signed by the real
//! minisign with throwaway keys (tests/data/release/make.sh).  Needs no
//! root: each test has its own folders, keys and program version.

use bko_backup::exit::{Exit, Stop};
use bko_backup::release::{Ask, Here, answer, check_file, checked, keys, verify};
use bko_holt::testutil::TempDir;
use std::fmt::Write as _;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};

const DEB: &str = "backotter_0.3.0_amd64.deb";
const IMAGE: &str = "backotter-live-linux-0.3.0-amd64.img";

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

fn mode(p: &Path, m: u32) {
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
}

fn put(p: &Path, bytes: &[u8]) {
    std::fs::write(p, bytes).unwrap();
    mode(p, 0o644);
}

/// A computer whose program is of `version` and has the test keys.
struct Case {
    _tmp: TempDir,
    top: PathBuf,
    /// Root's own copies, the list as `latest.json`.
    dir: PathBuf,
    keys: String,
    version: &'static str,
}

impl Case {
    fn new() -> Self {
        let tmp = TempDir::new("bkob-release");
        // (The real path: the temporary folder may lie behind a link.)
        let top = std::fs::canonicalize(tmp.path()).unwrap();
        let dir = top.join("copies");
        std::fs::create_dir(&dir).unwrap();
        mode(&dir, 0o755);
        let case = Case {
            _tmp: tmp,
            top,
            dir,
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

    /// The released file NAME: its name and a newline.
    fn file(&self, name: &str) -> PathBuf {
        let p = self.dir.join(name);
        put(&p, format!("{name}\n").as_bytes());
        p
    }

    fn seen_file(&self) -> PathBuf {
        self.top.join("state/release-seen")
    }

    fn seen(&self) -> Option<String> {
        std::fs::read_to_string(self.seen_file()).ok()
    }

    /// The number NUMBER kept, as this program does.
    fn keep(&self, number: &str) {
        let dir = self.top.join("state");
        let _ = std::fs::create_dir(&dir);
        mode(&dir, 0o700);
        std::fs::write(self.seen_file(), number).unwrap();
        mode(&self.seen_file(), 0o600);
    }

    fn ask(&self, ask: &Ask) -> Result<String, Stop> {
        let (state, lock) = (self.top.join("state"), self.top.join("lock"));
        verify(
            ask,
            &Here {
                state: &state,
                lock: &lock,
                keys: &self.keys,
                version: self.version,
            },
        )
    }

    fn go(&self, files: &[PathBuf]) -> Result<String, Stop> {
        self.ask(&Ask {
            manifest: self.list(),
            files: files.to_vec(),
            older: false,
            list: false,
        })
    }

    fn older(&self) -> Result<String, Stop> {
        self.ask(&Ask {
            manifest: self.list(),
            files: Vec::new(),
            older: true,
            list: false,
        })
    }

    /// The check fails with EXIT and CODE, its text holding WHY.
    #[track_caller]
    fn fails(&self, files: &[PathBuf], exit: Exit, code: &str, why: &str) {
        let e = self.go(files).unwrap_err();
        assert_eq!((e.exit, e.code), (exit, code), "{e:?}");
        assert!(e.text.contains(why), "{e:?}");
    }
}

#[test]
fn what_it_prints() {
    let c = Case::new();
    let files = [c.file(DEB), c.file(IMAGE)];
    let line =
        "BackOtter release 8, version 0.3.0, of 2027-01-15T10:00:00Z: signed with the main key.";
    let first = " No earlier release was checked on this computer.";
    let good = format!("{DEB}: as released.\n{IMAGE}: as released.\n");
    assert_eq!(c.go(&files).unwrap(), format!("{line}{first}\n{good}"));
    assert_eq!(c.go(&files).unwrap(), format!("{line}\n{good}"));
    let list = |files: &[PathBuf]| {
        c.ask(&Ask {
            manifest: c.list(),
            files: files.to_vec(),
            older: false,
            list: true,
        })
    };
    let site = "https://kotter.dev/release/0.3.0";
    let sum = |n: &str| bko_holt::bytes::sha256_hex(format!("{n}\n").as_bytes());
    let mut want = "release 8 0.3.0 2027-01-15T10:00:00Z\n".to_string();
    for (kind, arch, name) in [
        ("tar", "amd64", "backotter-backup-0.3.0-linux-amd64.tar"),
        ("tar", "arm64", "backotter-backup-0.3.0-linux-arm64.tar"),
        ("deb", "amd64", DEB),
        ("deb", "arm64", "backotter_0.3.0_arm64.deb"),
        ("rpm", "amd64", "backotter-0.3.0-1.x86_64.rpm"),
        ("rpm", "arm64", "backotter-0.3.0-1.aarch64.rpm"),
        ("image", "amd64", IMAGE),
    ] {
        let at = if kind == "image" {
            "https://github.com/mchobbit/backotter/releases/download/v0.3.0"
        } else {
            site
        };
        let _ = writeln!(
            want,
            "file {kind} linux {arch} 0.3.0 {} {} {name} {at}/{name}",
            name.len() + 1,
            sum(name)
        );
    }
    want += "no-image arm64\n";
    assert_eq!(list(&files).unwrap(), want);
    // A bad file: nothing to print.
    put(&files[1], b"x\n");
    assert_eq!(list(&files).unwrap_err().code, "bad_file");
}

#[test]
fn whose_signature() {
    let mut c = Case::new();
    c.offer("r8.json", "r8.spare.minisig");
    assert!(c.go(&[]).unwrap().contains("signed with the spare key."));
    let bad = |c: &Case| c.fails(&[], Exit::Failed, "bad_signature", "isn't signed with");
    for s in [
        "r8.stranger.minisig",
        "r8.legacy.minisig",
        "r7.json.minisig",
        "r8.json",
    ] {
        c.offer("r8.json", s);
        bad(&c);
    }
    // Other keys in the program: the same signature isn't theirs.
    c.offer("r8.json", "r8.json.minisig");
    c.go(&[]).unwrap();
    let spare = c.keys.lines().nth(1).unwrap().to_string();
    c.keys = format!(
        "main {}\nspare RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3\n",
        spare.trim_start_matches("spare ")
    );
    bad(&c);
}

/// One byte changed anywhere that counts.
#[test]
fn an_altered_list_or_signature() {
    let c = Case::new();
    let bad = || c.fails(&[], Exit::Failed, "bad_signature", "isn't signed with");
    let list = std::fs::read(c.list()).unwrap();
    for i in (0..list.len()).step_by(97).chain([list.len() - 1]) {
        let mut b = list.clone();
        b[i] ^= 1;
        put(&c.list(), &b);
        bad();
    }
    put(&c.list(), &[&list[..], b"\n"].concat());
    bad();
    put(&c.list(), &list[..list.len() - 1]);
    bad();
    put(&c.list(), b"");
    bad();
    put(&c.list(), &list);
    let signature = std::fs::read_to_string(c.signature()).unwrap();
    let lines: Vec<&str> = signature.lines().collect();
    let change = |line: usize, from: usize| {
        let mut l: Vec<String> = lines.iter().map(ToString::to_string).collect();
        let old = l[line].as_bytes()[from];
        let new = if old == b'A' { "B" } else { "A" };
        l[line].replace_range(from..=from, new);
        put(&c.signature(), (l.join("\n") + "\n").as_bytes());
    };
    // The key's number, the signature, the trusted comment, its signature.
    for (line, from) in [(1, 5), (1, 40), (2, 20), (3, 40)] {
        change(line, from);
        bad();
    }
    put(&c.signature(), b"\xff\xfe");
    bad();
    put(&c.signature(), b"");
    bad();
    assert_eq!(c.seen(), None);
    // The first line is no part of what is signed.
    change(0, 0);
    c.go(&[]).unwrap();
}

#[test]
fn a_list_signed_for_another_purpose() {
    let c = Case::new();
    c.offer("other.json", "other.json.minisig");
    c.fails(&[], Exit::Failed, "bad_manifest", "\"format\"");
    assert_eq!(c.seen(), None);
}

/// What this program is really built with takes no release of the tests,
/// before and after it has its keys.
#[test]
fn the_shipped_keys_take_no_test_release() {
    let mut c = Case::new();
    c.keys = keys::SHIPPED.to_string();
    let e = c.go(&[]).unwrap_err();
    assert!(
        ["no_release_keys", "bad_signature"].contains(&e.code),
        "{e:?}"
    );
    // A build without keys, or with a mistake in them: nothing is opened.
    let one = test_keys().lines().next().unwrap().to_string();
    for none in ["", "# none yet\n", &one] {
        c.keys = none.to_string();
        std::fs::remove_dir_all(c.top.join("lock")).unwrap_or_default();
        let e = c
            .ask(&Ask {
                manifest: "/nonexistent/latest.json".into(),
                files: Vec::new(),
                older: true,
                list: false,
            })
            .unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Refused, "no_release_keys"));
        assert!(!c.top.join("lock").exists());
    }
}

/// No environment variable gives the program another key, now or when it is
/// built: the code of the check reads none.  (Run without root the program
/// stops before it uses a key, so running it would prove nothing.)
#[test]
fn no_key_from_the_environment() {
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

/// An answer that can't be written whole is an error: a full disk under a
/// script's list.
#[test]
fn an_answer_that_can_t_be_written() {
    let mut out = Vec::new();
    answer(&mut out, "release 8\n").unwrap();
    assert_eq!(out, b"release 8\n");
    if cfg!(target_os = "linux") {
        let mut full = std::fs::File::create("/dev/full").unwrap();
        let e = answer(&mut full, "release 8\n").unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Failed, "stdout"), "{e:?}");
    }
}

/// What a caller that needs one kind of file goes by: the list's word, not
/// the file's name.
#[test]
fn what_a_checked_file_is() {
    let c = Case::new();
    let (state, lock) = (c.top.join("state"), c.top.join("lock"));
    let here = Here {
        state: &state,
        lock: &lock,
        keys: &c.keys,
        version: c.version,
    };
    let release = checked(&c.list(), false, &here).unwrap();
    for (name, kind) in [(DEB, "deb"), (IMAGE, "image")] {
        let e = check_file(&release, &c.file(name)).unwrap();
        assert_eq!([&e.kind, &e.platform, &e.arch], [kind, "linux", "amd64"]);
        assert_eq!(e.name, name);
    }
}

#[test]
fn an_older_release() {
    let mut c = Case::new();
    c.go(&[]).unwrap();
    assert_eq!(c.seen().as_deref(), Some("8\n"));
    c.offer("r7.json", "r7.json.minisig");
    c.fails(
        &[],
        Exit::Refused,
        "older_release",
        "this is release 7 (0.2.0), and release 8 was already seen on this computer",
    );
    let said = c.older().unwrap();
    assert_eq!(
        said,
        "BackOtter release 7, version 0.2.0, of 2027-01-01T10:00:00Z: signed with the main key.\n\
         It is older than release 8 or than this BackOtter (0.2.0), and taken because of --older.\n"
    );
    assert_eq!(c.seen().as_deref(), Some("8\n"));
    c.offer("r8.json", "r8.json.minisig");
    assert!(!c.older().unwrap().contains("--older"));
    c.go(&[]).unwrap();
    // Older than the program itself, with and without a number kept.
    c.version = "0.3.1";
    c.fails(
        &[],
        Exit::Refused,
        "older_release",
        "this is release 8 (0.3.0), and this BackOtter is 0.3.1",
    );
    std::fs::remove_file(c.seen_file()).unwrap();
    c.fails(
        &[],
        Exit::Refused,
        "older_release",
        "this BackOtter is 0.3.1",
    );
    assert_eq!(c.seen(), None);
    let said = c.older().unwrap();
    assert!(
        said.contains("\nIt is older than this BackOtter (0.3.1), and taken because of --older.\n"),
        "{said}"
    );
    // A higher number is kept with --older too.
    assert_eq!(c.seen().as_deref(), Some("8\n"));
    // A program whose own version can't be compared takes nothing as new.
    c.version = "0.3.0-dev";
    c.fails(&[], Exit::Refused, "older_release", "0.3.0-dev");
}

#[test]
fn the_number_kept() {
    let c = Case::new();
    let state = c.top.join("state");
    c.go(&[]).unwrap();
    assert_eq!(std::fs::metadata(&state).unwrap().mode() & 0o7777, 0o700);
    assert_eq!(
        std::fs::metadata(c.seen_file()).unwrap().mode() & 0o7777,
        0o600
    );
    c.keep("3\n");
    c.go(&[]).unwrap();
    assert_eq!(c.seen().as_deref(), Some("8\n"));
    c.keep("9\n");
    c.fails(
        &[],
        Exit::Refused,
        "older_release",
        "release 9 was already seen",
    );
    let wrong = |why: &str| c.fails(&[], Exit::Usage, "bad_state", why);
    for not_one in [
        "x\n",
        "",
        "8 9\n",
        "-1\n",
        "99999999999999999999\n",
        &"1".repeat(65),
    ] {
        c.keep(not_one);
        wrong("release-seen");
        wrong("remove it: the next release checked then counts as the first");
        assert_eq!(c.seen().as_deref(), Some(not_one));
    }
    // Refused also when only an old one is asked for: it can't be kept.
    assert_eq!(c.older().unwrap_err().code, "bad_state");
    c.keep("7\n");
    mode(&c.seen_file(), 0o644);
    wrong("open to other users");
    mode(&c.seen_file(), 0o600);
    mode(&state, 0o755);
    wrong("open to other users");
    mode(&state, 0o700);
    std::fs::rename(c.seen_file(), c.top.join("elsewhere")).unwrap();
    symlink(c.top.join("elsewhere"), c.seen_file()).unwrap();
    wrong("isn't a plain file");
    // A bad signature leaves it as it was.
    std::fs::remove_file(c.seen_file()).unwrap();
    c.keep("7\n");
    c.offer("r8.json", "r8.stranger.minisig");
    c.fails(&[], Exit::Failed, "bad_signature", "");
    assert_eq!(c.seen().as_deref(), Some("7\n"));
    // A good list counts as seen, whatever its files are.
    c.offer("r8.json", "r8.json.minisig");
    c.fails(
        &[c.dir.join("other")],
        Exit::Failed,
        "bad_file",
        "isn't in this release",
    );
    assert_eq!(c.seen().as_deref(), Some("8\n"));
}

/// A number that can't be kept: the release isn't taken.
#[test]
fn a_number_that_can_t_be_kept() {
    let c = Case::new();
    c.keep("7\n");
    std::fs::create_dir(c.top.join("state/release-seen.new")).unwrap();
    c.fails(&[], Exit::Failed, "state", "can't write");
    assert_eq!(c.seen().as_deref(), Some("7\n"));
}

#[test]
fn one_at_a_time() {
    let c = Case::new();
    let held = bko_backup::lock::take(&c.top.join("lock"), "release.lock").unwrap();
    assert!(held.is_some());
    c.fails(&[], Exit::Deferred, "busy", "another verify-release");
    drop(held);
    c.go(&[]).unwrap();
    mode(&c.top.join("lock"), 0o777);
    c.fails(&[], Exit::Failed, "lock", "only it can write");
}

fn fifo(p: &Path) {
    unsafe extern "C" {
        fn mkfifo(path: *const std::ffi::c_char, mode: u32) -> std::ffi::c_int;
    }
    let path = std::ffi::CString::new(p.to_str().unwrap()).unwrap();
    // SAFETY: PATH is a C string that lives through the call.
    assert_eq!(unsafe { mkfifo(path.as_ptr(), 0o644) }, 0);
}

/// The list, its signature or a file that another user could change between
/// the check and the use.
#[test]
fn what_others_can_change() {
    let c = Case::new();
    let deb = c.file(DEB);
    let files = [deb.clone()];
    c.go(&files).unwrap();
    let refused = |why: &str| {
        c.fails(&files, Exit::Refused, "not_closed", why);
        c.fails(
            &files,
            Exit::Refused,
            "not_closed",
            "copy the files as root",
        );
    };
    for p in [c.list(), c.signature(), deb.clone()] {
        for m in [0o664, 0o646] {
            mode(&p, m);
            refused("can be written by other users");
        }
        mode(&p, 0o644);
        // A link, to root's own file even.
        let kept = c.top.join("kept");
        std::fs::rename(&p, &kept).unwrap();
        symlink(&kept, &p).unwrap();
        refused(p.to_str().unwrap());
        // A FIFO nobody writes to: no wait for it.
        std::fs::remove_file(&p).unwrap();
        fifo(&p);
        refused("isn't a plain file");
        std::fs::remove_file(&p).unwrap();
        std::fs::create_dir(&p).unwrap();
        refused("isn't a plain file");
        std::fs::remove_dir(&p).unwrap();
        std::fs::rename(&kept, &p).unwrap();
        c.go(&files).unwrap();
    }
    for dir in [&c.dir, &c.top] {
        mode(dir, 0o777);
        refused("can be written by other users");
        mode(dir, 0o755);
    }
    c.go(&files).unwrap();
    // FILE alone in an open folder.
    let open = c.top.join("open");
    std::fs::create_dir(&open).unwrap();
    let there = open.join(DEB);
    put(&there, format!("{DEB}\n").as_bytes());
    mode(&open, 0o775);
    c.fails(&[there], Exit::Refused, "not_closed", "can be written");
}

/// A folder that is closed, but reached through a link that its owner could
/// turn elsewhere, or through "..".
#[test]
fn a_folder_by_another_name() {
    let c = Case::new();
    let deb = c.file(DEB);
    let link = c.top.join("link");
    symlink(&c.dir, &link).unwrap();
    let real = format!("name the real folder, {}", c.dir.display());
    for by in [link, c.dir.join("../copies")] {
        let e = c
            .ask(&Ask {
                manifest: by.join("latest.json"),
                files: Vec::new(),
                older: false,
                list: false,
            })
            .unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Refused, "not_closed"));
        assert!(e.text.contains(&real), "{e:?}");
        c.fails(&[by.join(DEB)], Exit::Refused, "not_closed", &real);
    }
    // Other spellings of the real path are fine.
    c.go(&[c.dir.join(".").join(DEB), deb]).unwrap();
}

/// Names by the current folder, as the download script gives them, after a
/// `cd` through a link too.  (The one test here that changes the folder; the
/// others name everything in full.)
#[test]
fn names_in_the_current_folder() {
    let c = Case::new();
    c.file(DEB);
    let link = c.top.join("link");
    symlink(&c.dir, &link).unwrap();
    std::env::set_current_dir(&link).unwrap();
    for (list, file) in [
        ("latest.json", DEB.to_string()),
        ("./latest.json", format!("./{DEB}")),
    ] {
        c.ask(&Ask {
            manifest: list.into(),
            files: vec![file.into()],
            older: false,
            list: false,
        })
        .unwrap();
    }
    std::env::set_current_dir("/").unwrap();
}

#[test]
fn what_is_not_there() {
    let c = Case::new();
    std::fs::remove_file(c.signature()).unwrap();
    c.fails(&[], Exit::Failed, "bad_manifest", "latest.json.minisig");
    std::fs::remove_file(c.list()).unwrap();
    c.fails(&[], Exit::Failed, "bad_manifest", "latest.json");
    for none in ["", "/", "..", "/nonexistent/latest.json"] {
        let e = c
            .ask(&Ask {
                manifest: none.into(),
                files: Vec::new(),
                older: false,
                list: false,
            })
            .unwrap_err();
        assert_eq!((e.exit, e.code), (Exit::Failed, "bad_manifest"), "{none:?}");
    }
    c.offer("r8.json", "r8.json.minisig");
    c.fails(&[c.dir.join(DEB)], Exit::Failed, "bad_file", DEB);
}

/// P as N bytes that take no room.
fn sparse(p: &Path, n: u64) {
    std::fs::File::create(p).unwrap().set_len(n).unwrap();
    mode(p, 0o644);
}

#[test]
fn cut_or_huge() {
    let c = Case::new();
    sparse(&c.list(), (1 << 20) + 1);
    c.fails(&[], Exit::Failed, "bad_manifest", "over 1048576 bytes");
    // At the limit it is read, and isn't signed.
    sparse(&c.list(), 1 << 20);
    c.fails(&[], Exit::Failed, "bad_signature", "");
    c.offer("r8.json", "r8.json.minisig");
    sparse(&c.signature(), (64 << 10) + 1);
    c.fails(&[], Exit::Failed, "bad_manifest", "over 65536 bytes");
    c.offer("r8.json", "r8.json.minisig");
    let deb = c.file(DEB);
    let whole = std::fs::read(&deb).unwrap();
    let files = [deb.clone()];
    put(&deb, &whole[1..]);
    c.fails(
        &files,
        Exit::Failed,
        "bad_file",
        "is 25 bytes, the release says 26: cut short",
    );
    put(&deb, &[&whole[..], b"\n"].concat());
    c.fails(
        &files,
        Exit::Failed,
        "bad_file",
        "is 27 bytes, the release says 26",
    );
    // (At once: a TiB isn't read.)
    sparse(&deb, 1 << 40);
    c.fails(&files, Exit::Failed, "bad_file", "is 1099511627776 bytes");
}

#[test]
fn an_altered_or_renamed_file() {
    let c = Case::new();
    let deb = c.file(DEB);
    let mut b = std::fs::read(&deb).unwrap();
    b[3] ^= 1;
    put(&deb, &b);
    c.fails(
        &[deb],
        Exit::Failed,
        "bad_file",
        "isn't the released file (SHA-256 ",
    );
    let strange = c.dir.join("backotter_0.3.1_amd64.deb");
    put(&strange, b"x");
    c.fails(
        &[strange],
        Exit::Failed,
        "bad_file",
        "isn't in this release",
    );
    // One released file under the name of another, as long.
    let other = c.dir.join("backotter_0.3.0_arm64.deb");
    put(&other, format!("{DEB}\n").as_bytes());
    c.fails(
        &[c.file(IMAGE), other],
        Exit::Failed,
        "bad_file",
        "isn't the released file",
    );
}
