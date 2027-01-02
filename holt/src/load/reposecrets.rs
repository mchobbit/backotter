//! The repository's secrets, for the archiver's steps after boot
//! (docs/design/live-first.md, 3.5): the password, the sftp key, and
//! --repo-file's address with its login.  Boot wipes their files before
//! anything of the restored system runs.
//!
//! - In: exec reads the files just before that wipe (`RepoSecrets::read`),
//!   and only if a later step of the run runs the archiver.
//! - Out: each such step gets them as it starts (`Given::to`): the password
//!   and the key as a file in RAM of that step's own, by its path in /proc,
//!   the address in its environment.  The plan, the log and the events have
//!   the names of the files that were wiped.
//! - Gone: a step's files are zeroed when it has ended, the rest after the
//!   last such step; both also when load returns early or panics (`Drop`).
//!   The archiver may read the key again for each connection, so not before.

use super::Options;
use super::commands::Cmd;
use crate::memfile;
use crate::repofile::{self, Address};
use crate::sys::Sys;
use std::fs::File;
use std::io::Read;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::process::Command;
use std::rc::Rc;

/// More than any password or key file has.
const MAX: u64 = 1 << 20;

/// BYTES zeroed, all that this file zeroes itself.  (The tests watch it.)
fn zero(bytes: &mut [u8]) {
    crate::recovery::zeroize_bytes(bytes);
    #[cfg(test)]
    tests::saw_zeroed(bytes);
}

/// What the file FILE held.
struct Secret {
    file: String,
    bytes: Vec<u8>,
}

impl Drop for Secret {
    fn drop(&mut self) {
        zero(&mut self.bytes);
    }
}

impl Secret {
    /// FILE, read once, at its full size from the start: no regrowth leaves a
    /// copy behind.
    fn read(sys: &Sys, file: &str) -> Result<Self, String> {
        let failed = |e: std::io::Error| format!("{file}: {e}");
        // (Text mode takes one relative to where load runs.)
        let real = if file.starts_with('/') {
            sys.p(file)
        } else {
            PathBuf::from(file)
        };
        // Asked before it is opened: a FIFO would hold the open for good.
        let meta = std::fs::metadata(&real).map_err(failed)?;
        if !meta.is_file() || meta.len() > MAX {
            return Err(format!("{file}: not a regular file of at most 1 MiB"));
        }
        let mut secret = Self {
            file: file.to_string(),
            bytes: vec![0; usize::try_from(meta.len()).unwrap_or(0)],
        };
        File::open(&real)
            .and_then(|mut f| f.read_exact(&mut secret.bytes))
            .map_err(failed)?;
        Ok(secret)
    }
}

/// The secrets of a run's repository, those that it has.
pub(crate) struct RepoSecrets {
    password: Option<Secret>,
    key: Option<Secret>,
    /// (Shared with the step that has it.)
    address: Option<Rc<Address>>,
}

impl RepoSecrets {
    /// Those that OPTS names files of, or why one can't be read.
    // DECISION(repo-secrets-stay-in-memory): load keeps the repository's password, sftp key and
    // login in memory while boot runs, for the snapshots made after it. Alternative: wipe them
    // with their files, and ask for them again. User, 2026-12-25.
    pub(crate) fn read(opts: &Options, sys: &Sys) -> Result<Self, String> {
        let secret = |file: Option<&str>| file.map(|f| Secret::read(sys, f)).transpose();
        let address = opts
            .repo_file
            .as_deref()
            .map(|f| repofile::read(&sys.p(f)).map_err(|why| format!("{f}: it {why}")));
        Ok(Self {
            password: secret(opts.password_file.as_deref())?,
            key: secret(opts.ssh_key.as_deref())?,
            address: address.transpose()?.map(Rc::new),
        })
    }
}

/// A secret as one step has it: a file in RAM, mode 0600 (ssh refuses a key
/// that others may read).
struct Handed {
    f: File,
    len: usize,
    path: String,
    /// The wiped file's name, for what the step says of this one.
    file: String,
}

impl Handed {
    fn new(s: &Secret) -> Result<Self, String> {
        let failed = |e| {
            format!(
                "{}: kept in memory, but the archiver can't be given it: {e}",
                s.file
            )
        };
        let f = memfile::anonymous(c"bko-repo-secret")
            .and_then(memfile::shown_in_proc)
            .map_err(failed)?;
        // (First its owner, so that half of it is zeroed too.)
        let handed = Self {
            path: memfile::path(&f),
            f,
            len: s.bytes.len(),
            file: s.file.clone(),
        };
        handed.f.write_all_at(&s.bytes, 0).map_err(failed)?;
        Ok(handed)
    }

    fn blank(&self) {
        let _ = self.f.write_all_at(&vec![0; self.len], 0);
    }
}

impl Drop for Handed {
    fn drop(&mut self) {
        self.blank();
        let _ = self.f.set_len(0);
    }
}

/// What one step is given of the repository's secrets, while it runs.
#[derive(Default)]
pub(crate) struct Given {
    address: Option<Rc<Address>>,
    password: Option<Handed>,
    key: Option<Handed>,
}

impl Given {
    /// What the step C is to have: from KEPT, once the files are wiped.
    /// Before that C names them itself, and only --repo-file's is read now.
    pub(crate) fn to(c: &Cmd, kept: Option<&RepoSecrets>) -> Result<Self, String> {
        let Some(kept) = kept else {
            let address = repofile::for_env(&c.env)?.map(Rc::new);
            return Ok(Self {
                address,
                ..Self::default()
            });
        };
        let names = |var: &str| c.env.iter().any(|(name, _)| name == var);
        let handed =
            |s: Option<&Secret>, wanted: bool| s.filter(|_| wanted).map(Handed::new).transpose();
        Ok(Self {
            address: kept.address.clone().filter(|_| names(repofile::ENV)),
            password: handed(kept.password.as_ref(), c.password_at.is_some())?,
            key: handed(kept.key.as_ref(), names(crate::sftp::KEY_VAR))?,
        })
    }

    /// C's arguments, after its program, as it is to have them.
    pub(crate) fn args<'a>(&'a self, c: &'a Cmd) -> Vec<&'a str> {
        let mut argv: Vec<&str> = c.argv.iter().map(String::as_str).collect();
        if let (Some(at), Some(password)) = (c.password_at, &self.password) {
            argv[at] = &password.path;
        }
        argv.split_off(1)
    }

    /// CMD's variables for them, over the step's own.
    pub(crate) fn set(&self, cmd: &mut Command) {
        if let Some(address) = &self.address {
            address.set(cmd);
        }
        if let Some(key) = &self.key {
            cmd.env(crate::sftp::KEY_VAR, &key.path);
        }
    }

    /// TEXT, what the step wrote, without the login's password, and with the
    /// wiped files' names for those in /proc.
    pub(crate) fn scrub(&self, text: Vec<u8>) -> Vec<u8> {
        let text = match &self.address {
            Some(address) => address.scrub(&text),
            None => text,
        };
        // The longer path first: the other may be how it begins (fd/1, fd/14).
        let mut files: Vec<&Handed> = [&self.password, &self.key].into_iter().flatten().collect();
        files.sort_by_key(|h| std::cmp::Reverse(h.path.len()));
        files.into_iter().fold(text, |text, h| {
            let known = format!("{} (kept in memory)", h.file);
            let text = String::from_utf8_lossy(&text);
            text.replace(&h.path, &known).into_bytes()
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::testutil::Tree;
    use std::cell::RefCell;

    thread_local! {
        /// How long each thing was that this thread zeroed.
        static ZEROED: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn saw_zeroed(bytes: &[u8]) {
        assert!(bytes.iter().all(|b| *b == 0));
        ZEROED.with_borrow_mut(|z| z.push(bytes.len()));
    }

    /// Their lengths since the last call, in order of length.
    pub(crate) fn zeroed() -> Vec<usize> {
        let mut all = ZEROED.take();
        all.sort_unstable();
        all
    }

    fn opts(password: Option<&str>, key: Option<&str>) -> Options {
        let mut o = Options::new("l.json");
        o.password_file = password.map(str::to_string);
        o.ssh_key = key.map(str::to_string);
        o
    }

    /// A file that can't be kept is named, with why, and never waited for.
    #[test]
    fn a_file_that_cannot_be_read_is_named() {
        let t = Tree::new("reposecrets-read");
        let s = Sys::new(t.root(), Box::new(crate::sys::FakeRunner::default()), true);
        t.dir("/k/dir")
            .file("/k/pw", "pw")
            .file("/k/big", vec![b'x'; (1 << 20) + 1]);
        let why = |p: Option<&str>, k: Option<&str>| RepoSecrets::read(&opts(p, k), &s).err();
        assert_eq!(why(Some("/k/pw"), None), None);
        assert_eq!(why(None, None), None);
        for f in ["/k/dir", "/k/big"] {
            let what = format!("{f}: not a regular file of at most 1 MiB");
            assert_eq!(why(Some("/k/pw"), Some(f)), Some(what));
        }
        assert!(
            why(Some("/k/gone"), None)
                .unwrap()
                .starts_with("/k/gone: No such file")
        );
        let mut o = opts(None, None);
        o.repo_file = Some("/k/pw".into());
        t.file("/k/url", "x");
        std::fs::remove_file(t.p("/k/pw")).unwrap();
        assert_eq!(
            RepoSecrets::read(&o, &s).err().unwrap(),
            "/k/pw: it isn't there"
        );
        // What was read by then is zeroed all the same.
        t.file("/k/pw", "pw");
        zeroed();
        assert!(why(Some("/k/pw"), Some("/k/gone")).is_some());
        assert_eq!(zeroed(), [2]);
    }

    /// A step's files are private and not inherited, and hold nothing once it has
    /// ended: another descriptor of the same file sees zeros, then nothing.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_steps_files_are_private_and_zeroed() {
        use std::os::fd::AsRawFd;
        use std::os::unix::fs::PermissionsExt;
        let secret = Secret {
            file: "/k/pw".into(),
            bytes: b"triforce\n".to_vec(),
        };
        let handed = Handed::new(&secret).unwrap();
        let mut other = File::open(&handed.path).unwrap();
        let mut held = String::new();
        other.read_to_string(&mut held).unwrap();
        assert_eq!(held, "triforce\n");
        let mode = handed.f.metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o7777, 0o600);
        let info = format!("/proc/self/fdinfo/{}", handed.f.as_raw_fd());
        let info = std::fs::read_to_string(info).unwrap();
        let flags = info.lines().find_map(|l| l.strip_prefix("flags:")).unwrap();
        let flags = u32::from_str_radix(flags.trim(), 8).unwrap();
        assert_ne!(flags & 0o2_000_000, 0, "{info}");

        handed.blank();
        let mut now = [1; 9];
        other.read_exact_at(&mut now, 0).unwrap();
        assert_eq!(now, [0; 9]);
        drop(handed);
        assert_eq!(other.metadata().unwrap().len(), 0);
    }

    /// What a step says of its files has their own names, also where one path is
    /// how the other begins.
    #[cfg(target_os = "linux")]
    #[test]
    fn what_a_step_says_names_the_wiped_files() {
        let at = |path: &str, file: &str| Handed {
            f: memfile::anonymous(c"bko-test").unwrap(),
            len: 0,
            path: path.into(),
            file: file.into(),
        };
        let (short, long) = ("/proc/7/fd/1", "/proc/7/fd/14");
        for (password, key) in [(short, long), (long, short)] {
            let given = Given {
                password: Some(at(password, "/k/pw")),
                key: Some(at(key, "/k/key")),
                address: None,
            };
            let said = given.scrub(format!("{password}, {key}: no").into_bytes());
            assert_eq!(said, b"/k/pw (kept in memory), /k/key (kept in memory): no");
        }
    }

    /// Only a step that names a secret's file is given it, and the address
    /// goes with the last that has it.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_step_is_given_what_it_names() {
        use crate::repofile::tests::{ADDRESS, file};
        let d = crate::testutil::TempDir::new("reposecrets-given");
        let mut o = opts(
            Some(&file(&d, "pw", "pw", 0o600)),
            Some(&file(&d, "key", "key", 0o600)),
        );
        o.repo_file = Some(file(&d, "url", ADDRESS, 0o600));
        let kept = RepoSecrets::read(&o, &Sys::host()).unwrap();
        let has = |c: &Cmd| {
            let g = Given::to(c, Some(&kept)).unwrap();
            (g.password.is_some(), g.key.is_some(), g.address.is_some())
        };
        let mut c = Cmd::new(&["rustic", "--password-file", "/k/pw"]).archiver();
        assert_eq!(has(&c), (false, false, false));
        assert_eq!(
            Given::to(&c, Some(&kept)).unwrap().args(&c),
            ["--password-file", "/k/pw"]
        );
        c.password_at = Some(2);
        assert_eq!(has(&c), (true, false, false));
        c.env.push((crate::sftp::KEY_VAR.into(), "/k/key".into()));
        c.env.push((repofile::ENV.into(), "/k/url".into()));
        assert_eq!(has(&c), (true, true, true));
        let address = Rc::downgrade(kept.address.as_ref().unwrap());
        drop(kept);
        assert!(address.upgrade().is_none());
    }
}
