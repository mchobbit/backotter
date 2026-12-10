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
//! time as they were; a file (or `~/.ssh`) it made is removed.  A record
//! of each addition is a file in the session's directory, so a later
//! bko-rescue that wipes a session a detached restore kept also takes
//! its keys out (`undo_all`).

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
/// The most of their output read.
pub const OUT_MAX: usize = 256 * 1024;
/// A key's base64, at most (an RSA key of 16384 bits is ~2.8 KB).
pub const KEY_MAX: usize = 16 * 1024;
/// The records' names in the session's directory: this, then a number.
pub const RECORD: &str = "known-hosts-";

/// The key types offered, best first: the screen shows the first the
/// server has.
pub const KINDS: &[&str] = &["ssh-ed25519", "ecdsa-sha2-nistp256", "ecdsa-sha2-nistp384", "ecdsa-sha2-nistp521", "ssh-rsa"];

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

/// `ssh-keyscan -T 10 -p PORT HOST`: the server's keys on standard
/// output.  The host is a checked name (repo.rs's `place`: never starts
/// with `-`).
pub fn scan_cmd(prog: &Path, host: &str, port: u16) -> Cmd {
    let a: Vec<OsString> = vec!["-T".into(), SCAN_WAIT_S.to_string().into(), "-p".into(), port.to_string().into(), host.into()];
    let mut c = Cmd::new(prog, a);
    c.stdout_max = OUT_MAX;
    c.timeout_ms = RUN_MS;
    c
}

/// `ssh-keygen -F PATTERN -f FILE`: the lines FILE has for the host,
/// hashed names included (exit 1 when none).
pub fn find_cmd(prog: &Path, pattern: &str, file: &Path) -> Cmd {
    let a: Vec<OsString> = vec!["-F".into(), pattern.into(), "-f".into(), file.as_os_str().to_owned()];
    let mut c = Cmd::new(prog, a);
    c.stdout_max = OUT_MAX;
    c.timeout_ms = RUN_MS;
    c
}

/// `ssh-keygen -l -E sha256 -f FILE`: FILE's key's fingerprint.
pub fn fingerprint_cmd(prog: &Path, file: &Path) -> Cmd {
    let a: Vec<OsString> = vec!["-l".into(), "-E".into(), "sha256".into(), "-f".into(), file.as_os_str().to_owned()];
    let mut c = Cmd::new(prog, a);
    c.timeout_ms = RUN_MS;
    c
}

/// `ssh-keygen -y -P "" -f FILE`: it reads the private key FILE with no
/// passphrase (exit 0), or can't (one is needed, or it isn't a key).
/// The empty passphrase is the only one ever passed.
pub fn loads_cmd(prog: &Path, file: &Path) -> Cmd {
    let a: Vec<OsString> = vec!["-y".into(), "-P".into(), "".into(), "-f".into(), file.as_os_str().to_owned()];
    let mut c = Cmd::new(prog, a);
    c.timeout_ms = RUN_MS;
    c
}

fn base64(s: &str) -> bool {
    !s.is_empty() && s.len() <= KEY_MAX && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
}

/// The keys in known_hosts-shaped lines (ssh-keyscan's output, `ssh-keygen
/// -F`'s): `NAMES TYPE BASE64 [comment]`.  Comments, marked lines
/// (`@revoked`, `@cert-authority`) and types not in KINDS are left out.
pub fn keys(stdout: &[u8]) -> Vec<Key> {
    let text = String::from_utf8_lossy(stdout);
    let mut out: Vec<Key> = Vec::new();
    for l in text.lines() {
        let l = l.trim();
        if l.is_empty() || l.starts_with('#') || l.starts_with('@') {
            continue;
        }
        let f: Vec<&str> = l.split_whitespace().collect();
        let (Some(kind), Some(key)) = (f.get(1), f.get(2)) else { continue };
        if KINDS.contains(kind) && base64(key) {
            let k = Key { kind: (*kind).to_string(), key: (*key).to_string() };
            if !out.contains(&k) {
                out.push(k);
            }
        }
    }
    out
}

/// The best of KEYS, in KINDS' order.
pub fn best(keys: &[Key]) -> Option<&Key> {
    KINDS.iter().find_map(|k| keys.iter().find(|x| x.kind == *k))
}

/// `SHA256:...` from `ssh-keygen -l`'s `BITS SHA256:... NAME (TYPE)`.
pub fn fingerprint(stdout: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(stdout);
    let fp = text.split_whitespace().find(|w| w.starts_with("SHA256:"))?;
    let b = &fp["SHA256:".len()..];
    (b.len() >= 20 && b.len() <= 64 && b.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/' | b'='))).then(|| fp.to_string())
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
}

impl Added {
    fn bytes(&self) -> Vec<u8> {
        let mut b = Vec::new();
        if self.lead {
            b.push(b'\n');
        }
        b.extend_from_slice(self.line.as_bytes());
        b.push(b'\n');
        b
    }

    fn text(&self) -> String {
        let yes = |b: bool| if b { "1" } else { "0" };
        let mtime = self.mtime.map_or_else(String::new, |t| t.to_string());
        format!("file={}\ndir={}\nlead={}\nmtime={mtime}\npath={}\nline={}\n", yes(self.new_file), yes(self.new_dir), yes(self.lead), self.path.display(), self.line)
    }

    fn parse(t: &str) -> Option<Added> {
        let get = |k: &str| t.lines().find_map(|l| l.strip_prefix(k).and_then(|r| r.strip_prefix('=')));
        let path = PathBuf::from(get("path")?);
        let line = get("line")?.to_string();
        if !path.is_absolute() || line.is_empty() {
            return None;
        }
        Some(Added {
            path,
            new_file: get("file")? == "1",
            new_dir: get("dir")? == "1",
            lead: get("lead")? == "1",
            line,
            mtime: get("mtime").and_then(|m| m.parse().ok()),
        })
    }
}

fn nanos(t: SystemTime) -> Option<u128> {
    t.duration_since(UNIX_EPOCH).ok().map(|d| d.as_nanos())
}

/// LINE appended to the known_hosts file PATH, recorded first in a new
/// 0600 file `known-hosts-N` in DIR (the session's).  A `~/.ssh` that
/// isn't there is made 0700; a file that isn't there is made 0600.  A
/// link or anything but a plain file at PATH is refused, untouched.
pub fn add(dir: &Path, n: usize, path: &Path, line: &str) -> io::Result<()> {
    if line.contains('\n') || line.is_empty() || path.to_str().is_none_or(|p| p.contains('\n')) {
        return Err(io::Error::other("not a line for known_hosts"));
    }
    let parent = path.parent().ok_or_else(|| io::Error::other("no folder"))?;
    let new_dir = match fs::symlink_metadata(parent) {
        Ok(m) if m.is_dir() => false,
        Ok(_) => return Err(io::Error::other(format!("{} isn't a folder", parent.display()))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => true,
        Err(e) => return Err(e),
    };
    let (new_file, lead, mtime) = match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_file() => {
            let b = fs::read(path)?;
            (false, b.last().is_some_and(|c| *c != b'\n'), m.modified().ok().and_then(nanos))
        }
        Ok(_) => return Err(io::Error::other(format!("{} isn't a plain file", path.display()))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (true, false, None),
        Err(e) => return Err(e),
    };
    let a = Added { path: path.to_path_buf(), new_file, new_dir, lead, line: line.to_string(), mtime };
    let rec = dir.join(format!("{RECORD}{n}"));
    let mut r = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&rec)?;
    r.write_all(a.text().as_bytes())?;
    drop(r);
    if new_dir {
        fs::DirBuilder::new().mode(0o700).create(parent)?;
    }
    let mut f = if new_file {
        OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?
    } else {
        OpenOptions::new().append(true).open(path)?
    };
    f.write_all(&a.bytes())
}

/// Every addition recorded in DIR taken out, newest first; the records
/// stay for the directory's wipe.  What can't be found (the line taken
/// out by hand) is left as it is.
pub fn undo_all(dir: &Path) {
    let mut recs: Vec<(usize, PathBuf)> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let n: usize = e.file_name().to_str()?.strip_prefix(RECORD)?.parse().ok()?;
            Some((n, e.path()))
        })
        .collect();
    recs.sort();
    for (_, p) in recs.into_iter().rev() {
        if let Some(a) = fs::read_to_string(&p).ok().as_deref().and_then(Added::parse) {
            undo(&a);
        }
        // Done once: a second wipe finds nothing to undo.
        let _ = fs::remove_file(&p);
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > hay.len() {
        return None;
    }
    (0..=hay.len() - needle.len()).rev().find(|&i| &hay[i..i + needle.len()] == needle)
}

fn undo(a: &Added) {
    undo_file(a);
    if a.new_dir {
        // Only when empty: anything else put there stays.
        if let Some(d) = a.path.parent() {
            let _ = fs::remove_dir(d);
        }
    }
}

fn undo_file(a: &Added) {
    match fs::symlink_metadata(&a.path) {
        Ok(m) if m.file_type().is_file() => {}
        _ => return,
    }
    let Ok(b) = fs::read(&a.path) else { return };
    let mut want = a.bytes();
    if a.new_file && b == want {
        let _ = fs::remove_file(&a.path);
        return;
    }
    let at = match find(&b, &want) {
        Some(i) => i,
        None => {
            // The newline before it may be gone with an edit: the line alone.
            want = format!("{}\n", a.line).into_bytes();
            match find(&b, &want) {
                Some(i) => i,
                None => return,
            }
        }
    };
    let mut rest = b[..at].to_vec();
    rest.extend_from_slice(&b[at + want.len()..]);
    if a.new_file && rest.is_empty() {
        let _ = fs::remove_file(&a.path);
        return;
    }
    // In place: the same file, its mode and owner as they are.
    let Ok(mut f) = OpenOptions::new().write(true).open(&a.path) else { return };
    if f.write_all(&rest).is_err() || f.set_len(rest.len() as u64).is_err() {
        return;
    }
    if let Some(t) = a.mtime.and_then(|t| u64::try_from(t / 1_000_000_000).ok().map(|s| UNIX_EPOCH + Duration::new(s, (t % 1_000_000_000) as u32))) {
        let _ = f.set_times(FileTimes::new().set_modified(t));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("bko-hostkey-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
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
        let k = keys(SCAN);
        assert_eq!(k.iter().map(|x| x.kind.as_str()).collect::<Vec<_>>(), ["ssh-rsa", "ecdsa-sha2-nistp256", "ssh-ed25519"]);
        let b = best(&k).unwrap();
        assert_eq!((b.kind.as_str(), b.server_file()), ("ssh-ed25519", "/etc/ssh/ssh_host_ed25519_key.pub"));
        assert_eq!(b.line(&pattern("nas.local", 22)), "nas.local ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIE7/zRGVYVVYlP");
        assert_eq!(pattern("fd00::5", 2222), "[fd00::5]:2222");
        assert_eq!(best(&k[..2]).unwrap().server_file(), "/etc/ssh/ssh_host_ecdsa_key.pub");
        assert!(keys(b"").is_empty());
        // ssh-keygen -F's lines, a hashed name and a marked line among them.
        let found = b"# Host nas.local found: line 2 \n|1|CJhHhFvy=|cdJZ= ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIE7/zRGVYVVYlP\n@revoked nas.local ssh-rsa AAAAB3\n";
        assert_eq!(keys(found), vec![Key { kind: "ssh-ed25519".into(), key: "AAAAC3NzaC1lZDI1NTE5AAAAIE7/zRGVYVVYlP".into() }]);
        assert_eq!(fingerprint(b"256 SHA256:lljsvGtqB16HVkdZOfrTDgKT/cGVeJ0B+FAuPGRkwrA 127.0.0.1 (ED25519)\n").as_deref(), Some("SHA256:lljsvGtqB16HVkdZOfrTDgKT/cGVeJ0B+FAuPGRkwrA"));
        assert_eq!(fingerprint(b"256 SHA256:x;y 127.0.0.1 (ED25519)\n"), None);
        assert_eq!(fingerprint(b""), None);
        let c = scan_cmd(Path::new("/usr/bin/ssh-keyscan"), "nas.local", 2222);
        assert_eq!(c.line(), "/usr/bin/ssh-keyscan -T 10 -p 2222 nas.local");
        assert!(c.timeout_ms > SCAN_WAIT_S * 1000);
        assert_eq!(find_cmd(Path::new("/k"), "[nas]:2222", Path::new("/root/.ssh/known_hosts")).line(), "/k -F [nas]:2222 -f /root/.ssh/known_hosts");
        assert_eq!(fingerprint_cmd(Path::new("/k"), Path::new("/s/host-key")).line(), "/k -l -E sha256 -f /s/host-key");
    }

    #[test]
    fn an_old_file_comes_back_as_it_was() {
        let d = scratch("old");
        let ssh = d.join("home/.ssh");
        fs::create_dir_all(&ssh).unwrap();
        fs::set_permissions(&ssh, fs::Permissions::from_mode(0o755)).unwrap();
        let kh = ssh.join("known_hosts");
        // No newline at its end, an odd mode, an old time.
        let before = b"old.example ssh-ed25519 AAAA1\nother ssh-rsa AAAA2";
        fs::write(&kh, before).unwrap();
        fs::set_permissions(&kh, fs::Permissions::from_mode(0o640)).unwrap();
        let old = UNIX_EPOCH + Duration::new(1_700_000_000, 123_456_789);
        fs::File::options().write(true).open(&kh).unwrap().set_times(FileTimes::new().set_modified(old)).unwrap();
        let sess = d.join("s");
        fs::create_dir(&sess).unwrap();
        add(&sess, 0, &kh, "nas.local ssh-ed25519 AAAA3").unwrap();
        add(&sess, 1, &kh, "[nas.local]:2222 ssh-ed25519 AAAA4").unwrap();
        assert_eq!(fs::read_to_string(&kh).unwrap(), "old.example ssh-ed25519 AAAA1\nother ssh-rsa AAAA2\nnas.local ssh-ed25519 AAAA3\n[nas.local]:2222 ssh-ed25519 AAAA4\n");
        let rec = sess.join("known-hosts-0");
        assert_eq!(fs::metadata(&rec).unwrap().permissions().mode() & 0o777, 0o600);
        undo_all(&sess);
        assert_eq!(fs::read(&kh).unwrap(), before);
        let m = fs::metadata(&kh).unwrap();
        assert_eq!(m.permissions().mode() & 0o777, 0o640);
        assert_eq!(m.modified().unwrap(), old);
        assert_eq!(fs::metadata(&ssh).unwrap().permissions().mode() & 0o777, 0o755);
        assert!(!rec.exists(), "done once");
        undo_all(&sess);
        assert_eq!(fs::read(&kh).unwrap(), before, "a second wipe changes nothing");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn a_new_file_and_folder_go_again() {
        let d = scratch("new");
        let home = d.join("home");
        fs::create_dir(&home).unwrap();
        let kh = home.join(".ssh/known_hosts");
        let sess = d.join("s");
        fs::create_dir(&sess).unwrap();
        add(&sess, 0, &kh, "nas.local ssh-ed25519 AAAA3").unwrap();
        assert_eq!(fs::metadata(home.join(".ssh")).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(fs::metadata(&kh).unwrap().permissions().mode() & 0o777, 0o600);
        undo_all(&sess);
        assert!(!kh.exists() && !home.join(".ssh").exists());
        // Another line added since stays, and the file with it.
        add(&sess, 0, &kh, "nas.local ssh-ed25519 AAAA3").unwrap();
        fs::OpenOptions::new().append(true).open(&kh).unwrap().write_all(b"theirs ssh-rsa AAAA9\n").unwrap();
        undo_all(&sess);
        assert_eq!(fs::read_to_string(&kh).unwrap(), "theirs ssh-rsa AAAA9\n");
        // A link there is refused, untouched.
        fs::remove_file(&kh).unwrap();
        std::os::unix::fs::symlink(d.join("elsewhere"), &kh).unwrap();
        assert!(add(&sess, 0, &kh, "nas.local ssh-ed25519 AAAA3").is_err());
        assert!(!d.join("elsewhere").exists());
        assert!(add(&sess, 1, &home.join("x"), "two\nlines").is_err());
        let _ = fs::remove_dir_all(&d);
    }
}
