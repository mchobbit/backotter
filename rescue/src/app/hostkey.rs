//! An sftp server's host key (rescue-screens.md, "A server seen for the
//! first time"; approved 2026-12-09 by the user).
//!
//! rustic-bko's ssh checks host keys strictly (repo.rs, `sftp_env`): it
//! never asks, and never adds one.  So before the password, bko-rescue
//! fetches the server's keys with `ssh-keyscan` (bounded by a timeout),
//! looks them up in root's `~/.ssh/known_hosts` and the system's
//! `/etc/ssh/ssh_known_hosts` with `ssh-keygen -F`, and when neither
//! knows the server shows the best key's fingerprint (`ssh-keygen -lf`).
//! The key the user accepts is appended to root's known_hosts on the live
//! system (in RAM), and taken out again when the session ends: only the
//! bytes bko-rescue added, the file's other lines, mode and modification
//! time as they were; a file (or `~/.ssh`) it made is removed.  (A newline
//! it had to put before its line stays if another line now follows.)  A record
//! of each addition is a file in the session's directory, so a later
//! bko-rescue that wipes a session a detached restore kept also takes
//! its keys out (`undo_all`).
//!
//! ssh's UpdateHostKeys (on by default with the default known_hosts) lets
//! rustic-bko's ssh learn the server's other host keys once it logs in:
//! it rewrites the file with them (a new file renamed over it) and keeps
//! the one before as `known_hosts.old`.  So the record also names the
//! server's other keys and the lines that held any of them before: at the
//! end every line with one of the server's keys that wasn't there before
//! is taken out too, and a `known_hosts.old` that wasn't there before and
//! holds the accepted key is removed (one that was is cleaned the same
//! way as the file).

use std::ffi::OsString;
use std::fs::{self, FileTimes, OpenOptions};
use std::io::{self, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::sys::Cmd;

pub const KEYSCAN: &str = "ssh-keyscan";
pub const KEYGEN: &str = "ssh-keygen";
/// The system's known hosts, which ssh reads too.
pub const GLOBAL: &str = "/etc/ssh/ssh_known_hosts";
/// ssh-keyscan's own wait for a server (`-T`), in seconds.
pub const SCAN_WAIT_S: u64 = 10;
/// How long ssh-keyscan may run at all; ssh-keygen's runs the same.
pub const RUN_MS: u64 = 20_000;
/// The most read of the output that lists keys (`scan_cmd`, `find_cmd`).
pub const OUT_MAX: usize = 256 * 1024;
/// A key's base64, at most (an RSA key of 16384 bits is ~2.8 KB).
pub const KEY_MAX: usize = 16 * 1024;
/// The records' names in the session's directory: this, then a number.
pub const RECORD: &str = "known-hosts-";

/// The key types offered, best first: the screen shows the first the
/// server has.
pub const KINDS: &[&str] = &[
    "ssh-ed25519",
    "ecdsa-sha2-nistp256",
    "ecdsa-sha2-nistp384",
    "ecdsa-sha2-nistp521",
    "ssh-rsa",
];

/// One host key: its type and its base64.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Key {
    pub kind: String,
    pub key: String,
}

impl Key {
    /// The server's own file, which `ssh-keygen -lf` on the server reads
    /// to show the same fingerprint.
    pub fn server_file(&self) -> &'static str {
        match self.kind.as_str() {
            "ssh-ed25519" => "/etc/ssh/ssh_host_ed25519_key.pub",
            "ssh-rsa" => "/etc/ssh/ssh_host_rsa_key.pub",
            _ => "/etc/ssh/ssh_host_ecdsa_key.pub",
        }
    }

    /// Its known_hosts line for PATTERN (`pattern`).
    pub fn line(&self, pattern: &str) -> String {
        format!("{pattern} {} {}", self.kind, self.key)
    }
}

/// The host as known_hosts names it: the name, or `[name]:port` off
/// port 22.
pub fn pattern(host: &str, port: u16) -> String {
    if port == 22 {
        host.to_string()
    } else {
        format!("[{host}]:{port}")
    }
}

/// PROG with ARGS, stopped after RUN_MS.
fn timed(prog: &Path, args: Vec<OsString>) -> Cmd {
    let mut c = Cmd::new(prog, args);
    c.timeout_ms = RUN_MS;
    c
}

/// `ssh-keyscan -T 10 -p PORT HOST`: the server's keys on standard
/// output.  The host is a checked name (repo.rs's `place`: never starts
/// with `-`).
pub fn scan_cmd(prog: &Path, host: &str, port: u16) -> Cmd {
    // autorewritten
    let wait = SCAN_WAIT_S.to_string();
    let port = port.to_string();
    let args = vec![
        "-T".into(),
        wait.into(),
        "-p".into(),
        port.into(),
        host.into(),
    ];
    let mut c = timed(prog, args);
    c.stdout_max = OUT_MAX;
    c
}

/// `ssh-keygen -F PATTERN -f FILE`: the lines FILE has for the host,
/// hashed names included (exit 1 when none).
pub fn find_cmd(prog: &Path, pattern: &str, file: &Path) -> Cmd {
    let args = vec!["-F".into(), pattern.into(), "-f".into(), file.into()];
    let mut c = timed(prog, args);
    c.stdout_max = OUT_MAX;
    c
}

/// `ssh-keygen -l -E sha256 -f FILE`: FILE's key's fingerprint.
pub fn fingerprint_cmd(prog: &Path, file: &Path) -> Cmd {
    let args = vec![
        "-l".into(),
        "-E".into(),
        "sha256".into(),
        "-f".into(),
        file.into(),
    ];
    timed(prog, args)
}

/// `ssh-keygen -y -P "" -f FILE`: it reads the private key FILE with no
/// passphrase (exit 0), or can't (one is needed, or it isn't a key).
/// The empty passphrase is the only one ever passed.
pub fn loads_cmd(prog: &Path, file: &Path) -> Cmd {
    let args = vec![
        "-y".into(),
        "-P".into(),
        "".into(),
        "-f".into(),
        file.into(),
    ];
    timed(prog, args)
}

fn base64(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= KEY_MAX
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
}

/// The keys in known_hosts-shaped lines (ssh-keyscan's output, `ssh-keygen
/// -F`'s): `NAMES TYPE BASE64 [comment]`.  Comments, marked lines
/// (`@revoked`, `@cert-authority`) and types not in KINDS are left out.
pub fn keys(stdout: &[u8]) -> Vec<Key> {
    // autoreviewed: original kept
    let text = String::from_utf8_lossy(stdout);
    let mut out: Vec<Key> = Vec::new();
    for l in text.lines() {
        let l = l.trim();
        if l.is_empty() || l.starts_with('#') || l.starts_with('@') {
            continue;
        }
        let f: Vec<&str> = l.split_whitespace().collect();
        let (Some(kind), Some(key)) = (f.get(1), f.get(2)) else {
            continue;
        };
        if KINDS.contains(kind) && base64(key) {
            let k = Key {
                kind: (*kind).to_string(),
                key: (*key).to_string(),
            };
            if !out.contains(&k) {
                out.push(k);
            }
        }
    }
    out
}

/// The best of KEYS, in KINDS' order.
pub fn best(keys: &[Key]) -> Option<&Key> {
    KINDS
        .iter()
        .find_map(|k| keys.iter().find(|x| x.kind == *k))
}

/// `SHA256:...` from `ssh-keygen -l`'s `BITS SHA256:... NAME (TYPE)`.
pub fn fingerprint(stdout: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(stdout);
    let fp = text.split_whitespace().find(|w| w.starts_with("SHA256:"))?;
    let b = &fp["SHA256:".len()..];
    (b.len() >= 20
        && b.len() <= 64
        && b.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/' | b'=')))
    .then(|| fp.to_string())
}

/// What one addition changed, kept in a record file.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Added {
    path: PathBuf,
    /// bko-rescue made the file, or `~/.ssh`.
    new_file: bool,
    new_dir: bool,
    /// A newline went before the line: the file didn't end in one.
    lead: bool,
    line: String,
    /// The file's modification time before (an old file's), in
    /// nanoseconds since 1970.
    mtime: Option<u128>,
    /// The server's other keys (`TYPE BASE64`), which ssh's
    /// UpdateHostKeys may add once rustic-bko's ssh logs in.
    also: Vec<String>,
    /// The file's lines that held one of the server's keys before (the
    /// server under another name): they stay.
    had: Vec<String>,
    /// `PATH.old` (ssh's copy when it rewrites the file) was there before.
    old: bool,
}

impl Added {
    /// What was appended to the file.
    fn bytes(&self) -> Vec<u8> {
        let lead = if self.lead { "\n" } else { "" };
        format!("{lead}{}\n", self.line).into_bytes()
    }

    /// The record file's text, which `parse` reads.
    fn text(&self) -> String {
        // autorewritten
        let mut text = format!(
            "file={}\ndir={}\nlead={}\nold={}\nmtime={}\npath={}\nline={}\n",
            u8::from(self.new_file),
            u8::from(self.new_dir),
            u8::from(self.lead),
            u8::from(self.old),
            self.mtime.map(|t| t.to_string()).unwrap_or_default(),
            self.path.display(),
            self.line,
        );
        for key in &self.also {
            text.push_str(&format!("also={key}\n"));
        }
        for line in &self.had {
            text.push_str(&format!("had={line}\n"));
        }
        text
    }

    /// The server's keys: the one accepted and the others.
    fn blobs(&self) -> Vec<String> {
        let accepted = blob(&self.line);
        accepted
            .into_iter()
            .chain(self.also.iter().cloned())
            .collect()
    }

    /// The record in TEXT, if it is one.
    fn parse(text: &str) -> Option<Added> {
        // autorewritten
        let all = |name: &'static str| text.lines().filter_map(move |l| l.strip_prefix(name));
        let first = |name| all(name).next();

        let path = PathBuf::from(first("path=")?);
        let line = first("line=")?.to_string();
        if !path.is_absolute() || line.is_empty() {
            return None;
        }
        Some(Added {
            path,
            new_file: first("file=")? == "1",
            new_dir: first("dir=")? == "1",
            lead: first("lead=")? == "1",
            line,
            mtime: first("mtime=").and_then(|t| t.parse().ok()),
            also: all("also=").map(str::to_string).collect(),
            had: all("had=").map(str::to_string).collect(),
            // A record from before it was kept: ssh's copy is left alone.
            old: first("old=") != Some("0"),
        })
    }
}

/// A known_hosts line's key, `TYPE BASE64` (after a `@marker`, if any).
fn blob(line: &str) -> Option<String> {
    let mut words = line.split_whitespace().skip_while(|w| w.starts_with('@'));
    let (_names, kind, key) = (words.next()?, words.next()?, words.next()?);
    Some(format!("{kind} {key}"))
}

/// ssh's copy of the known_hosts file PATH when it rewrites it.
fn backup(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".old");
    PathBuf::from(name)
}

/// LINE appended to the known_hosts file PATH, recorded first in a new
/// 0600 file `known-hosts-N` in DIR (the session's), with the server's
/// other keys OFFERED (ssh-keyscan's).  A `~/.ssh` that isn't there is
/// made 0700; a file that isn't there is made 0600.  A link or anything
/// but a plain file at PATH is refused, untouched.  Err after the record
/// was made: the record stays (the session's next is N + 1).
pub fn add(dir: &Path, n: usize, path: &Path, line: &str, offered: &[Key]) -> io::Result<()> {
    // autorewritten
    let bad_line = || io::Error::other("not a line for known_hosts");
    // The record keeps the path and the line as a line of text each.
    if line.is_empty() || line.contains('\n') || path.to_str().is_none_or(|p| p.contains('\n')) {
        return Err(bad_line());
    }
    let parent = path.parent().ok_or_else(|| io::Error::other("no folder"))?;
    let new_dir = match lstat(parent)? {
        None => true,
        Some(m) if m.is_dir() => false,
        Some(_) => {
            let why = format!("{} isn't a folder", parent.display());
            return Err(io::Error::other(why));
        }
    };

    let accepted = blob(line).ok_or_else(bad_line)?;
    let also: Vec<String> = offered
        .iter()
        .map(|k| format!("{} {}", k.kind, k.key))
        .filter(|key| *key != accepted)
        .collect();

    let there = lstat(path)?;
    let before = match &there {
        None => Vec::new(),
        Some(m) if m.is_file() => fs::read(path)?,
        Some(_) => {
            let why = format!("{} isn't a plain file", path.display());
            return Err(io::Error::other(why));
        }
    };
    let had = String::from_utf8_lossy(&before)
        .lines()
        .filter(|l| blob(l).is_some_and(|key| key == accepted || also.contains(&key)))
        .map(str::to_string)
        .collect();
    let new_file = there.is_none();
    let added = Added {
        path: path.to_path_buf(),
        new_file,
        new_dir,
        lead: before.last().is_some_and(|b| *b != b'\n'),
        line: line.to_string(),
        mtime: there.and_then(|m| nanos(m.modified().ok()?)),
        also,
        had,
        old: fs::symlink_metadata(backup(path)).is_ok(),
    };

    create(&dir.join(format!("{RECORD}{n}")))?.write_all(added.text().as_bytes())?;
    if new_dir {
        fs::DirBuilder::new().mode(0o700).create(parent)?;
    }
    let mut file = if new_file {
        create(path)?
    } else {
        OpenOptions::new().append(true).open(path)?
    };
    file.write_all(&added.bytes())
}

/// What is at PATH, a link not followed; None when nothing is.
fn lstat(path: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(m) => Ok(Some(m)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// Nanoseconds since 1970; None before it.
fn nanos(t: SystemTime) -> Option<u128> {
    t.duration_since(UNIX_EPOCH).ok().map(|d| d.as_nanos())
}

/// A new 0600 file at PATH, where nothing may be yet.
fn create(path: &Path) -> io::Result<fs::File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

/// Every addition recorded in DIR taken out, newest first, and its record
/// removed.  What can't be found (the line taken out by hand) is left as
/// it is.
pub fn undo_all(dir: &Path) {
    // autorewritten
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut records: Vec<(usize, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let n = e.file_name().to_str()?.strip_prefix(RECORD)?.parse().ok()?;
            Some((n, e.path()))
        })
        .collect();
    records.sort();
    for (_, record) in records.iter().rev() {
        let text = fs::read_to_string(record).unwrap_or_default();
        if let Some(added) = Added::parse(&text) {
            undo(&added);
        }
        // Done once, a record that can't be read too: a second wipe finds
        // nothing to undo.
        let _ = fs::remove_file(record);
    }
}

fn undo(a: &Added) {
    undo_file(a);
    undo_backup(a);
    if a.new_dir {
        if let Some(parent) = a.path.parent() {
            // Only when empty: anything else put there stays.
            let _ = fs::remove_dir(parent);
        }
    }
}

/// The line taken out of the file, and the server's keys ssh added to it
/// since (UpdateHostKeys).
fn undo_file(a: &Added) {
    // autorewritten
    let Some(file) = plain_file(&a.path) else {
        return;
    };
    let rest = without_added(a, &file);
    if rest == file {
        return;
    }
    if a.new_file && rest.is_empty() {
        let _ = fs::remove_file(&a.path);
        return;
    }
    let Ok(written) = overwrite(&a.path, &rest) else {
        return;
    };
    if let Some(t) = a.mtime.and_then(time) {
        let _ = written.set_times(FileTimes::new().set_modified(t));
    }
}

/// FILE without the line added and the server's keys ssh added since, whole
/// lines only.  The newline put before the line goes too, unless another
/// line now follows it.
fn without_added(a: &Added, file: &[u8]) -> Vec<u8> {
    // This takes the line itself too, if ssh rewrote it.
    let strip = |part: &[u8]| strip(part, &a.blobs(), &a.had);

    let line = format!("{}\n", a.line);
    let Some(at) = last_line(file, line.as_bytes()) else {
        return strip(file);
    };
    let before = &file[..at];
    let after = &file[at + line.len()..];
    let mut rest = strip(&[before, after].concat());
    let nothing_follows = rest == strip(before);
    if a.lead && nothing_follows {
        rest.pop();
    }
    rest
}

/// ssh's copy from a rewrite this session caused: gone if it wasn't there
/// before and holds the accepted key; one that was is cleaned as the file
/// was.
fn undo_backup(a: &Added) {
    // autorewritten
    let path = backup(&a.path);
    let Some(file) = plain_file(&path) else {
        return;
    };
    if a.old {
        let rest = strip(&file, &a.blobs(), &a.had);
        if rest != file {
            let _ = overwrite(&path, &rest);
        }
    } else if let Some(accepted) = blob(&a.line) {
        if strip(&file, &[accepted], &[]) != file {
            let _ = fs::remove_file(&path);
        }
    }
}

/// What the plain file PATH holds; None for a link or anything else.
fn plain_file(path: &Path) -> Option<Vec<u8>> {
    let there = fs::symlink_metadata(path).ok()?;
    if !there.is_file() {
        return None;
    }
    fs::read(path).ok()
}

/// Where the last of FILE's lines that is LINE (its newline included)
/// starts; None if none is.
fn last_line(file: &[u8], line: &[u8]) -> Option<usize> {
    let mut at = file.len();
    for l in file.split_inclusive(|b| *b == b'\n').rev() {
        at -= l.len();
        if l == line {
            return Some(at);
        }
    }
    None
}

/// FILE without each line holding one of BLOBS that HAD doesn't list (each
/// of HAD's keeps one line).
fn strip(file: &[u8], blobs: &[String], had: &[String]) -> Vec<u8> {
    // autorewritten
    let mut had: Vec<&str> = had.iter().map(String::as_str).collect();
    let mut rest = Vec::with_capacity(file.len());
    for bytes in file.split_inclusive(|b| *b == b'\n') {
        let text = String::from_utf8_lossy(bytes);
        let line = text.trim_end_matches('\n');
        if blob(line).is_some_and(|key| blobs.contains(&key)) {
            let Some(i) = had.iter().position(|h| *h == line) else {
                continue;
            };
            had.remove(i);
        }
        rest.extend_from_slice(bytes);
    }
    rest
}

/// BYTES written over PATH in place: the same file, its mode and owner as
/// they are.
fn overwrite(path: &Path, bytes: &[u8]) -> io::Result<fs::File> {
    let mut file = OpenOptions::new().write(true).open(path)?;
    file.write_all(bytes)?;
    file.set_len(bytes.len() as u64)?;
    Ok(file)
}

/// The time NANOS after 1970 (`nanos` the other way); None if its seconds
/// are over a u64.
fn time(nanos: u128) -> Option<SystemTime> {
    let secs = u64::try_from(nanos / 1_000_000_000).ok()?;
    Some(UNIX_EPOCH + Duration::new(secs, (nanos % 1_000_000_000) as u32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, FileTimes};
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _, symlink};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    /// The line most tests add.
    const LINE: &str = "nas.local ssh-ed25519 AAAA3";

    /// A home and a session's directory of a test's own, gone at its end.
    struct Home {
        dir: PathBuf,
        ssh: PathBuf,
        /// `.ssh/known_hosts` in it.
        kh: PathBuf,
        sess: PathBuf,
    }

    impl Home {
        /// With no `.ssh` yet.
        fn bare(name: &str) -> Home {
            // autorewritten
            let dir =
                std::env::temp_dir().join(format!("bko-hostkey-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            let ssh = dir.join("home/.ssh");
            let sess = dir.join("s");
            fs::create_dir_all(dir.join("home")).unwrap();
            fs::create_dir(&sess).unwrap();
            Home {
                kh: ssh.join("known_hosts"),
                dir,
                ssh,
                sess,
            }
        }

        /// With KNOWN in its known_hosts.
        fn knowing(name: &str, known: impl AsRef<[u8]>) -> Home {
            let h = Home::bare(name);
            fs::create_dir(&h.ssh).unwrap();
            fs::write(&h.kh, known).unwrap();
            h
        }

        fn add(&self, n: usize, line: &str, offered: &[Key]) {
            add(&self.sess, n, &self.kh, line, offered).unwrap();
        }

        /// The error of adding LINE to PATH.
        fn refusal(&self, n: usize, path: &Path, line: &str) -> io::Error {
            add(&self.sess, n, path, line, &[]).unwrap_err()
        }

        fn undo(&self) {
            undo_all(&self.sess);
        }

        fn record(&self, n: usize) -> PathBuf {
            self.sess.join(format!("known-hosts-{n}"))
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn text(path: &Path) -> String {
        fs::read_to_string(path).unwrap()
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    fn modified(path: &Path) -> SystemTime {
        fs::metadata(path).unwrap().modified().unwrap()
    }

    /// PATH's time set to one long past, which it returns.
    fn age(path: &Path) -> SystemTime {
        let t = UNIX_EPOCH + Duration::new(1_700_000_000, 123_456_789);
        let f = fs::File::options().write(true).open(path).unwrap();
        f.set_times(FileTimes::new().set_modified(t)).unwrap();
        t
    }

    fn append(path: &Path, more: &str) {
        let mut f = fs::File::options().append(true).open(path).unwrap();
        f.write_all(more.as_bytes()).unwrap();
    }

    /// The server's keys as ssh-keyscan gives them, LINE's the first.
    fn offered() -> Vec<Key> {
        keys(b"nas.local ssh-ed25519 AAAA3\nnas.local ssh-rsa RRRR1\nnas.local ecdsa-sha2-nistp256 EEEE1\n")
    }

    /// ssh's UpdateHostKeys as rustic-bko's ssh logs in: the file before
    /// kept as `known_hosts.old` (a link), the server's other keys added
    /// (hashed) in a new file renamed over it.
    fn ssh_learns(kh: &Path, extra: &str) {
        let bak = backup(kh);
        let _ = fs::remove_file(&bak);
        fs::hard_link(kh, &bak).unwrap();
        let tmp = kh.with_extension("tmp");
        fs::write(&tmp, text(kh) + extra).unwrap();
        fs::rename(&tmp, kh).unwrap();
    }

    #[test]
    fn the_commands() {
        // autorewritten
        let kh = Path::new("/root/.ssh/known_hosts");
        let scan = scan_cmd(Path::new("/usr/bin/ssh-keyscan"), "nas.local", 2222);
        let find = find_cmd(Path::new("/k"), "[nas]:2222", kh);
        let print = fingerprint_cmd(Path::new("/k"), Path::new("/s/host-key"));
        let loads = loads_cmd(Path::new("/k"), Path::new("/s/id"));
        assert_eq!(scan.line(), "/usr/bin/ssh-keyscan -T 10 -p 2222 nas.local");
        assert_eq!(find.line(), "/k -F [nas]:2222 -f /root/.ssh/known_hosts");
        assert_eq!(print.line(), "/k -l -E sha256 -f /s/host-key");
        // The passphrase is an argument of its own, and empty.
        assert_eq!(loads.args, ["-y", "-P", "", "-f", "/s/id"]);
        assert!(scan.timeout_ms > SCAN_WAIT_S * 1000);
        for c in [&scan, &find, &print, &loads] {
            assert_eq!(c.timeout_ms, RUN_MS, "{}", c.line());
        }
        assert_eq!((scan.stdout_max, find.stdout_max), (OUT_MAX, OUT_MAX));
    }

    const SCAN: &[u8] = b"# 127.0.0.1:22 SSH-2.0-OpenSSH_10.0p2 Debian-7+deb13u4\n\
127.0.0.1 ssh-rsa AAAAB3NzaC1yc2EAAAADAQABAAABgQC5\n\
# 127.0.0.1:22 SSH-2.0-OpenSSH_10.0p2 Debian-7+deb13u4\n\
127.0.0.1 ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNT\n\
127.0.0.1 ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIE7/zRGVYVVYlP\n\
127.0.0.1 ssh-dss AAAAB3NzaC1kc3MAAACBA\n\
127.0.0.1 ssh-ed25519 not;base64\n";

    #[test]
    fn what_keyscan_says() {
        // autorewritten
        let k = keys(SCAN);
        let kinds: Vec<&str> = k.iter().map(|x| x.kind.as_str()).collect();
        assert_eq!(kinds, ["ssh-rsa", "ecdsa-sha2-nistp256", "ssh-ed25519"]);
        // The best, then the best of the rest, down to the RSA key.
        let b = best(&k).unwrap();
        assert_eq!(b.kind, "ssh-ed25519");
        assert_eq!(b.server_file(), "/etc/ssh/ssh_host_ed25519_key.pub");
        let file = |k: &[Key]| best(k).unwrap().server_file();
        assert_eq!(file(&k[..2]), "/etc/ssh/ssh_host_ecdsa_key.pub");
        assert_eq!(file(&k[..1]), "/etc/ssh/ssh_host_rsa_key.pub");
        assert_eq!(best(&[]), None);
        assert_eq!(
            b.line(&pattern("nas.local", 22)),
            "nas.local ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIE7/zRGVYVVYlP"
        );
        assert_eq!(pattern("fd00::5", 2222), "[fd00::5]:2222");
        assert_eq!(pattern("fd00::5", 22), "fd00::5");
        // ssh-keygen -F's lines, a hashed name and a marked line among them.
        let found = b"# Host nas.local found: line 2 \n|1|CJhHhFvy=|cdJZ= ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIE7/zRGVYVVYlP\n@revoked nas.local ssh-rsa AAAAB3\n";
        let found = keys(found);
        assert_eq!((found.len(), found.first()), (1, Some(b)));
    }

    #[test]
    fn which_lines_hold_a_key() {
        // autorewritten
        let found = |text: &str| -> Vec<String> {
            keys(text.as_bytes()).into_iter().map(|k| k.key).collect()
        };
        assert!(found("").is_empty());
        // A comment or a marked line, even one shaped like a key's.
        assert!(found("#h ssh-rsa AAAA\n # ssh-rsa AAAA\n").is_empty());
        assert!(found("@revoked ssh-rsa AAAA\n").is_empty());
        // No key, a type in capitals; the good line after them counts.
        assert_eq!(
            found("\nh ssh-rsa\nh SSH-RSA AAAA\n\th  ssh-rsa A+/= me@h\r\n"),
            ["A+/="]
        );
        // Each key once, where it came first; a key is its type too.
        assert_eq!(
            found("h ssh-rsa B\nh ssh-rsa A\ni ssh-rsa B\nh ssh-ed25519 B\n"),
            ["B", "A", "B"]
        );
        let long = "A".repeat(KEY_MAX);
        assert_eq!(found(&format!("h ssh-rsa {long}")), [long.as_str()]);
        assert!(found(&format!("h ssh-rsa {long}A")).is_empty());
    }

    #[test]
    fn which_fingerprints_are_good() {
        // autorewritten
        let real = "SHA256:lljsvGtqB16HVkdZOfrTDgKT/cGVeJ0B+FAuPGRkwrA";
        let of = |fp: &str| fingerprint(format!("256 {fp} 127.0.0.1 (ED25519)\n").as_bytes());
        assert_eq!(of(real).as_deref(), Some(real));
        assert_eq!(of("SHA256:x;y"), None);
        assert_eq!(of("SHA256:lljsvGtqB16HVkdZOfrTDgKT;cGVeJ0B"), None);
        assert_eq!(fingerprint(b""), None);
        for (len, good) in [(19, false), (20, true), (64, true), (65, false)] {
            let fp = format!("SHA256:{}", "a".repeat(len));
            assert_eq!(of(&fp), good.then_some(fp), "{len} characters");
        }
        // The first one is the answer, a bad one too.
        assert_eq!(of(&format!("SHA256:bad {real}")), None);
    }

    #[test]
    fn an_old_file_comes_back_as_it_was() {
        // autorewritten
        // No newline at its end, a line that isn't text, an odd mode, an
        // old time.
        let before = b"old.example ssh-ed25519 AAAA1\n\xff\xfe\nother ssh-rsa AAAA2";
        let h = Home::knowing("old", before);
        fs::set_permissions(&h.ssh, fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(&h.kh, fs::Permissions::from_mode(0o640)).unwrap();
        let old = age(&h.kh);
        let inode = fs::metadata(&h.kh).unwrap().ino();
        h.add(0, LINE, &[]);
        h.add(1, "[nas.local]:2222 ssh-ed25519 AAAA4", &[]);
        let ours: &[u8] = b"\nnas.local ssh-ed25519 AAAA3\n[nas.local]:2222 ssh-ed25519 AAAA4\n";
        assert_eq!(fs::read(&h.kh).unwrap(), [before, ours].concat());
        assert_eq!(mode(&h.record(0)), 0o600);
        h.undo();
        assert_eq!(fs::read(&h.kh).unwrap(), before);
        assert_eq!(mode(&h.kh), 0o640);
        assert_eq!(modified(&h.kh), old);
        assert_eq!(fs::metadata(&h.kh).unwrap().ino(), inode, "the same file");
        assert_eq!(mode(&h.ssh), 0o755);
        assert!(!h.record(0).exists() && !h.record(1).exists(), "done once");
        h.undo();
        assert_eq!(
            fs::read(&h.kh).unwrap(),
            before,
            "a second wipe changes nothing"
        );
        // An old file that was empty is still there, empty.
        fs::write(&h.kh, "").unwrap();
        h.add(0, LINE, &[]);
        assert_eq!(text(&h.kh), format!("{LINE}\n"));
        h.undo();
        assert_eq!(text(&h.kh), "");
    }

    #[test]
    fn a_new_file_and_folder_go_again() {
        // autorewritten
        let h = Home::bare("new");
        h.add(0, LINE, &[]);
        assert_eq!((mode(&h.ssh), mode(&h.kh)), (0o700, 0o600));
        h.undo();
        assert!(!h.kh.exists() && !h.ssh.exists());
        // Another line added since stays, and the file with it.
        h.add(0, LINE, &[]);
        append(&h.kh, "theirs ssh-rsa AAAA9\n");
        h.undo();
        assert_eq!(text(&h.kh), "theirs ssh-rsa AAAA9\n");
        // So does another file in the folder.
        fs::remove_dir_all(&h.ssh).unwrap();
        h.add(0, LINE, &[]);
        fs::write(h.ssh.join("config"), "").unwrap();
        h.undo();
        assert!(!h.kh.exists() && h.ssh.join("config").exists());
        // And a folder that was there, though it is empty again.
        fs::remove_file(h.ssh.join("config")).unwrap();
        h.add(0, LINE, &[]);
        h.undo();
        assert!(!h.kh.exists() && h.ssh.exists());
    }

    #[test]
    fn the_newest_goes_first() {
        // By number: 10 is newer than 9.  The other way round, 10's line
        // would keep the file and the folder that 9 made.
        let h = Home::bare("newest");
        h.add(9, LINE, &[]);
        h.add(10, "other ssh-rsa AAAA2", &[]);
        h.undo();
        assert!(!h.ssh.exists());
    }

    #[test]
    fn keys_ssh_learned_since_go_too() {
        // autorewritten
        // The server's RSA key known before under its address: it stays.
        let before = "old.example ssh-ed25519 AAAA1\n192.0.2.5 ssh-rsa RRRR1\n";
        let h = Home::knowing("learned", before);
        h.add(0, LINE, &offered());
        ssh_learns(
            &h.kh,
            "|1|c2FsdA==|aGFzaA== ssh-rsa RRRR1\n|1|c2FsdA==|aGFzaA== ecdsa-sha2-nistp256 EEEE1\n",
        );
        // Something of the user's since, another server's: it stays.
        append(&h.kh, "theirs ssh-rsa AAAA9\n");
        h.undo();
        let after = format!("{before}theirs ssh-rsa AAAA9\n");
        assert_eq!(text(&h.kh), after);
        assert!(
            !backup(&h.kh).exists(),
            "ssh's copy, made this session, holding the key: gone"
        );
        // A copy there before is cleaned, not removed.
        fs::write(backup(&h.kh), "older ssh-rsa AAAA8\n").unwrap();
        h.add(0, LINE, &offered());
        ssh_learns(&h.kh, "nas.local ssh-rsa RRRR1\n");
        h.undo();
        assert_eq!(text(&h.kh), after);
        assert_eq!(text(&backup(&h.kh)), after);
    }

    #[test]
    fn a_new_file_ssh_rewrote_goes_with_its_folder() {
        let h = Home::bare("rewrote");
        h.add(0, LINE, &offered());
        ssh_learns(
            &h.kh,
            "nas.local ssh-rsa RRRR1\nnas.local ecdsa-sha2-nistp256 EEEE1\n",
        );
        h.undo();
        assert!(!h.kh.exists() && !backup(&h.kh).exists() && !h.ssh.exists());
    }

    #[test]
    fn lines_the_server_had_before_stay() {
        // autorewritten
        // The accepted key under another name, the very line that is
        // added, and another of the server's keys, revoked.
        let before = format!(
            "192.0.2.5 ssh-ed25519 AAAA3\n{LINE}\n@revoked x ssh-rsa RRRR1\nother ssh-rsa AAAA2\n"
        );
        let h = Home::knowing("before", &before);
        h.add(0, LINE, &offered());
        fs::write(backup(&h.kh), &before).unwrap();
        h.undo();
        assert_eq!(text(&h.kh), before);
        assert!(!backup(&h.kh).exists(), "ssh's copy goes all the same");
        // Each stays once, where it is first: a copy made since goes.
        h.add(0, LINE, &offered());
        append(&h.kh, "192.0.2.5 ssh-ed25519 AAAA3\n");
        h.undo();
        assert_eq!(text(&h.kh), before);
        // The file didn't end in a newline, and the one put before our
        // line has gone in an edit, with the line above: ours is still
        // taken out.
        fs::write(&h.kh, LINE).unwrap();
        h.add(0, LINE, &[]);
        fs::write(&h.kh, format!("{LINE}\n")).unwrap();
        h.undo();
        assert_eq!(text(&h.kh), "");
    }

    #[test]
    fn undo_never_joins_two_lines() {
        // The file didn't end in a newline, so one went before our line.
        let before = "old.example ssh-ed25519 AAAA1\nother ssh-rsa AAAA2";
        let learned = "nas.local ssh-rsa RRRR1\n";
        let theirs = "theirs ssh-rsa AAAA9\n";
        for (since, after) in [
            (String::new(), before.to_string()),
            (theirs.to_string(), format!("{before}\n{theirs}")),
            ("no newline".to_string(), format!("{before}\nno newline")),
            ("\n".to_string(), format!("{before}\n\n")),
            // What ssh learned goes, and then nothing needs the newline.
            (learned.to_string(), before.to_string()),
            (format!("{learned}{theirs}"), format!("{before}\n{theirs}")),
        ] {
            let h = Home::knowing("joins", before);
            h.add(0, LINE, &offered());
            append(&h.kh, &since);
            h.undo();
            assert_eq!(text(&h.kh), after, "since: {since:?}");
        }
        // Two additions, and a line between them.
        let h = Home::knowing("joins", before);
        h.add(0, LINE, &[]);
        append(&h.kh, theirs);
        h.add(1, "[nas.local]:2222 ssh-ed25519 AAAA4", &[]);
        h.undo();
        assert_eq!(text(&h.kh), format!("{before}\n{theirs}"));
        // A record from before old= and the server's other keys were kept.
        let h = Home::knowing("joins", format!("{before}\n{LINE}\n{theirs}"));
        let path = h.kh.display();
        let early = format!("file=0\ndir=0\nlead=1\nmtime=\npath={path}\nline={LINE}\n");
        fs::write(h.record(0), early).unwrap();
        h.undo();
        assert_eq!(text(&h.kh), format!("{before}\n{theirs}"));
    }

    #[test]
    fn undo_takes_only_whole_lines() {
        // Our line is also the end of one the file had before, and of a
        // comment written since.
        let before = format!("backup.{LINE}\n");
        let h = Home::knowing("whole", &before);
        h.add(0, LINE, &[]);
        append(&h.kh, &format!("# {LINE}\n"));
        h.undo();
        assert_eq!(text(&h.kh), format!("{before}# {LINE}\n"));
        // Ours taken out by hand: the other one stays whole.
        fs::write(&h.kh, &before).unwrap();
        h.add(0, LINE, &[]);
        fs::write(&h.kh, &before).unwrap();
        h.undo();
        assert_eq!(text(&h.kh), before);
    }

    #[test]
    fn what_undo_leaves_alone() {
        // autorewritten
        let h = Home::knowing("alone", "other ssh-rsa AAAA2\n");
        let bak = backup(&h.kh);
        // Our line taken out by hand: not even the time changes.
        fs::write(&bak, "older ssh-rsa AAAA8\n").unwrap();
        h.add(0, LINE, &offered());
        fs::write(&h.kh, "other ssh-rsa AAAA2\nmine ssh-rsa AAAA7\n").unwrap();
        let old = age(&h.kh);
        age(&bak);
        h.undo();
        assert_eq!(text(&h.kh), "other ssh-rsa AAAA2\nmine ssh-rsa AAAA7\n");
        assert_eq!((modified(&h.kh), modified(&bak)), (old, old));
        assert_eq!(text(&bak), "older ssh-rsa AAAA8\n");
        // A copy made since, but without the accepted key: not ssh's.
        fs::remove_file(&bak).unwrap();
        h.add(0, LINE, &offered());
        fs::write(&bak, "x ssh-rsa RRRR1\n").unwrap();
        h.undo();
        assert_eq!(text(&bak), "x ssh-rsa RRRR1\n");
        // Links in the files' places, and what they lead to.
        fs::remove_file(&bak).unwrap();
        h.add(0, LINE, &[]);
        let elsewhere = h.dir.join("elsewhere");
        fs::rename(&h.kh, &elsewhere).unwrap();
        symlink(&elsewhere, &h.kh).unwrap();
        symlink(&elsewhere, &bak).unwrap();
        h.undo();
        assert!(h.kh.is_symlink() && bak.is_symlink());
        assert!(text(&elsewhere).contains(LINE));
        // A directory that isn't there, and files that aren't records.
        undo_all(&h.dir.join("nowhere"));
        fs::write(h.sess.join("known-hosts-x"), "").unwrap();
        fs::write(h.record(3), "no record").unwrap();
        h.undo();
        assert!(h.sess.join("known-hosts-x").exists());
        assert!(!h.record(3).exists(), "a bad record goes all the same");
    }

    #[test]
    fn what_add_refuses() {
        // autorewritten
        let h = Home::knowing("refuses", "other ssh-rsa AAAA2\n");
        let says = |path: &Path, line: &str| h.refusal(0, path, line).to_string();
        let not_a_line = "not a line for known_hosts";
        for line in ["two\nlines", "", "nas.local ssh-ed25519", "nas.local a b\n"] {
            assert_eq!(says(&h.kh, line), not_a_line, "{line:?}");
        }
        assert_eq!(says(&h.ssh.join("two\nlines"), LINE), not_a_line);
        assert_eq!(says(Path::new("/"), LINE), "no folder");
        assert_eq!(says(Path::new("/"), ""), not_a_line, "the line first");
        // Links are refused, and nothing is made where they lead.
        let (elsewhere, link) = (h.dir.join("elsewhere"), h.ssh.join("link"));
        symlink(&elsewhere, &link).unwrap();
        assert_eq!(
            says(&link, LINE),
            format!("{} isn't a plain file", link.display())
        );
        assert!(!elsewhere.exists());
        let folder = h.dir.join("folder");
        symlink(&h.ssh, &folder).unwrap();
        assert_eq!(
            says(&folder.join("known_hosts"), LINE),
            format!("{} isn't a folder", folder.display())
        );
        assert_eq!(
            fs::read_dir(&h.sess).unwrap().count(),
            0,
            "refused before any record"
        );
        // A number that is taken: its record and the file stay as they are.
        fs::write(h.record(0), "taken").unwrap();
        let e = h.refusal(0, &h.kh, LINE);
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(text(&h.record(0)), "taken");
        assert_eq!(text(&h.kh), "other ssh-rsa AAAA2\n");
        // Only the last folder is made; the record is there by then.
        let deep = h.dir.join("a/b/known_hosts");
        assert_eq!(h.refusal(1, &deep, LINE).kind(), io::ErrorKind::NotFound);
        assert!(h.record(1).exists() && !h.dir.join("a").exists());
    }

    #[test]
    fn the_record() {
        // autorewritten
        let h = Home::knowing("record", "@revoked x ssh-rsa RRRR1\nother ssh-rsa AAAA2");
        age(&h.kh);
        h.add(0, LINE, &offered());
        assert_eq!(
            text(&h.record(0)),
            format!(
                "file=0\ndir=0\nlead=1\nold=0\nmtime=1700000000123456789\npath={}\nline={LINE}\nalso=ssh-rsa RRRR1\nalso=ecdsa-sha2-nistp256 EEEE1\nhad=@revoked x ssh-rsa RRRR1\n",
                h.kh.display()
            )
        );
        // ssh's copy counts as there, even a link that leads nowhere.
        let h = Home::bare("record-new");
        fs::create_dir(&h.ssh).unwrap();
        symlink("nowhere", backup(&h.kh)).unwrap();
        h.add(0, LINE, &[]);
        assert_eq!(
            text(&h.record(0)),
            format!(
                "file=1\ndir=0\nlead=0\nold=1\nmtime=\npath={}\nline={LINE}\n",
                h.kh.display()
            )
        );
        // A record from before these were kept (no old=): ssh's copy stays.
        let early =
            "file=0\ndir=0\nlead=0\nmtime=\npath=/x/known_hosts\nline=h ssh-ed25519 AAAA3\n";
        let a = Added::parse(early).unwrap();
        assert!(a.old && a.also.is_empty() && a.had.is_empty());
        // Nothing is undone by a record that lacks a part or names no
        // full path.
        assert!(Added::parse("").is_none());
        for (part, bad) in [
            ("file=0\n", ""),
            ("dir=0\n", ""),
            ("lead=0\n", ""),
            ("path=/x/known_hosts", "path=x/known_hosts"),
            ("line=h ssh-ed25519 AAAA3", "line="),
        ] {
            assert!(Added::parse(&early.replace(part, bad)).is_none(), "{part}");
        }
    }
}
